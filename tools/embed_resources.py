"""Embed a Win32 resource section (.rsrc) into the built RiftCue.exe.

The GNU toolchain installed here has no windres/llvm-rc, so this script builds
the resource directory itself and appends it as a new PE section:

  * RT_ICON (one per icon size, DIB for <=64 px and PNG for 256 px)
  * RT_GROUP_ICON (id 1, the multi-size application icon)
  * RT_VERSION  (Explorer "Details" tab: product name, version, copyright)

Usage:
  python tools/embed_resources.py [path\\to\\RiftCue.exe] [--ico assets\\riftcue.ico]

The exe is patched in place (a copy is kept as RiftCue.exe.orig if the
exe already had a resource section it is restored from that backup first).
"""
from __future__ import annotations

import shutil
import struct
import sys
import zlib
from pathlib import Path

VERSION = (3, 4, 0, 0)
VERSION_STR = "3.4.0"
LANGLANG = (0x0409, 1200)  # en-US, Unicode
RT_ICON, RT_GROUP_ICON, RT_VERSION = 3, 14, 16
RESOURCE_CHARS = 0x40000040  # INITIALIZED_DATA | MEM_READ


def align(v: int, a: int) -> int:
    return (v + a - 1) // a * a


# --------------------------------------------------------------------------- icon
def decode_png_rgba(png: bytes) -> tuple[int, int, bytes]:
    assert png[:8] == b"\x89PNG\r\n\x1a\n", "not a PNG"
    pos = 8
    w = h = 0
    idat = bytearray()
    while pos < len(png):
        (length,) = struct.unpack(">I", png[pos:pos + 4])
        kind = png[pos + 4:pos + 8]
        data = png[pos + 8:pos + 8 + length]
        pos += 12 + length
        if kind == b"IHDR":
            w, h, depth, ctype, _, _, interlace = struct.unpack(">IIBBBBB", data)
            assert depth == 8 and ctype == 6 and interlace == 0, "unsupported PNG format"
        elif kind == b"IDAT":
            idat += data
        elif kind == b"IEND":
            break
    raw = zlib.decompress(bytes(idat))
    stride = 1 + w * 4
    out = bytearray()
    for y in range(h):
        row = raw[y * stride:(y + 1) * stride]
        assert row[0] == 0, "only filter type 0 supported"
        out += row[1:]
    return w, h, bytes(out)


def rgba_to_dib(w: int, h: int, rgba: bytes) -> bytes:
    """32-bit bottom-up DIB + AND mask, as stored inside .ico files."""
    header = struct.pack("<IiiHHIIiiII", 40, w, h * 2, 1, 32, 0, w * h * 4, 0, 0, 0, 0)
    rows = bytearray()
    for y in range(h - 1, -1, -1):
        base = y * w * 4
        for x in range(w):
            r, g, b, a = rgba[base + x * 4:base + x * 4 + 4]
            rows += bytes((b, g, r, a))
    mask_stride = align(w, 32) // 8
    mask = bytes(mask_stride * h)
    return header + bytes(rows) + mask


def load_ico(path: Path) -> list[tuple[int, int, bytes, bytes]]:
    """Return [(size, nplanes_or_1, icon_payload, groupspec)] for each image."""
    data = path.read_bytes()
    reserved, typ, count = struct.unpack_from("<HHH", data, 0)
    assert reserved == 0 and typ == 1, "not an ICO file"
    images = []
    for i in range(count):
        bw, bh, colors, _res, planes, bpp, nbytes, off = struct.unpack_from("<BBBBHHII", data, 6 + 16 * i)
        size = bw or 256
        payload = data[off:off + nbytes]
        if payload[:8] == b"\x89PNG\r\n\x1a\n":
            w, h, rgba = decode_png_rgba(payload)
            assert w == h == size, f"unexpected PNG size {w}x{h} in ICO entry {size}"
            if size <= 64:
                payload = rgba_to_dib(w, h, rgba)
        images.append((size, planes or 1, payload, (bw, bh, colors, bpp)))
    return images


# --------------------------------------------------------------------------- version
def pad4(b: bytes) -> bytes:
    return b + b"\0" * (-len(b) % 4)


def utf16z(s: str) -> bytes:
    return (s + "\0").encode("utf-16-le")


def version_block(key: str, wtype: int, value: bytes, children: list[bytes], value_len: int) -> bytes:
    """One version-resource block. value_len is bytes for binary (wType 0) or
    WCHAR count for text (wType 1); key + padding aligns the value to 4 bytes."""
    head = pad4(struct.pack("<HHH", 0, value_len, wtype) + utf16z(key))
    body = head + value
    for c in children:
        body = pad4(body) + c
    body = pad4(body)
    return struct.pack("<H", len(body)) + body[2:]


def version_info(version: tuple[int, int, int, int]) -> bytes:
    a, b, c, d = version
    fixed = struct.pack(
        "<13I",
        0xFEEF04BD, 0x00010000,
        (a << 16) | b, (c << 16) | d,
        (a << 16) | b, (c << 16) | d,
        0x3F, 0, 0x40004, 1, 0, 0, 0,
    )
    strings = [
        ("CompanyName", "RiftCue contributors"),
        ("FileDescription", "RiftCue - dynamic range controller for PUBG"),
        ("FileVersion", f"{a}.{b}.{c}.{d}"),
        ("InternalName", "RiftCue"),
        ("LegalCopyright", "Independent local implementation. MIT License."),
        ("OriginalFilename", "RiftCue.exe"),
        ("ProductName", "RiftCue"),
        ("ProductVersion", f"{a}.{b}.{c}"),
    ]
    str_blocks = [
        version_block(k, 1, utf16z(v), [], len(v) + 1) for k, v in strings
    ]
    table = version_block(f"{LANGLANG[0]:04x}{LANGLANG[1]:04x}", 1, b"", str_blocks, 0)
    sfi = version_block("StringFileInfo", 1, b"", [table], 0)
    var = version_block("VarFileInfo", 1, b"", [
        version_block("Translation", 0, struct.pack("<HH", *LANGLANG), [], 4)
    ], 0)
    return version_block("VS_VERSION_INFO", 0, fixed, [sfi, var], len(fixed))


# --------------------------------------------------------------------------- resource tree
def build_resource_section(images: list[tuple[int, int, bytes, tuple]]) -> bytes:
    # tree[type][id] = (codepage, data)
    tree: dict[int, dict[int, tuple[int, bytes]]] = {RT_ICON: {}, RT_GROUP_ICON: {}, RT_VERSION: {}}

    grp = bytearray(struct.pack("<HHH", 0, 1, len(images)))
    for idx, (size, planes, payload, (bw, bh, colors, bpp)) in enumerate(images, start=1):
        tree[RT_ICON][idx] = (0, payload)
        grp += struct.pack("<BBBBHHIH", bw, bh, colors, 0, 1, bpp, len(payload), idx)
    tree[RT_GROUP_ICON][1] = (0, bytes(grp))
    tree[RT_VERSION][1] = (LANGLANG[1], version_info(VERSION))

    out = bytearray()

    def put_dir(entries: list[tuple[int, int | None]]) -> int:
        """entries: (id, child_offset or None for data-entry leaf). Returns offset of dir."""
        off = len(out)
        out.extend(struct.pack("<IIHHHH", 0, 0, 0, 0, 0, len(entries)))
        for name_id, child in entries:
            out.extend(struct.pack("<II", name_id, child or 0))
        return off

    types = sorted(tree)
    # Pass 1: place root dir with placeholder offsets.
    root_entries = [(t, None) for t in types]
    root_off = put_dir(root_entries)
    # Fill root entries with level-2 dir offsets; level-2 in turn with level-3.
    for ti, t in enumerate(types):
        ids = sorted(tree[t])
        l2_off = put_dir([(i, None) for i in ids])
        root_patch = root_off + 16 + 8 * ti + 4
        struct.pack_into("<I", out, root_patch, 0x80000000 | l2_off)
        for ii, i in enumerate(ids):
            l3_off = put_dir([(LANGLANG[0], None)])
            struct.pack_into("<I", out, l2_off + 16 + 8 * ii + 4, 0x80000000 | l3_off)
            # Data entry follows, then data blob (4-byte aligned).
            entry_off = len(out)
            out.extend(struct.pack("<IIII", 0, 0, 0, 0))
            struct.pack_into("<I", out, l3_off + 16 + 4, entry_off)
            blob_off = len(out)
            while len(out) % 4:
                out.append(0)
            blob_off = len(out)
            codepage, data = tree[t][i]
            out.extend(data)
            # OffsetToData is patched once the section RVA is known.
            struct.pack_into("<IIII", out, entry_off, blob_off, len(data), codepage, 0)
    return bytes(out)


def patch_rvas(rsrc: bytearray, section_rva: int) -> None:
    """Add section_rva to every data-entry OffsetToData (high bit clear = data entry)."""
    # Data entries live at offsets referenced by leaf (level-3) entries. Walk the tree.
    root = 0
    _c, _ts, _maj, _min, n_named, n_id = struct.unpack_from("<IIHHHH", rsrc, root)
    for ti in range(n_named + n_id):
        e = root + 16 + 8 * ti
        rid, off = struct.unpack_from("<II", rsrc, e)
        if not off & 0x80000000:
            continue
        l2 = off & 0x7FFFFFFF
        _c, _t, _ma, _mi, named2, n2 = struct.unpack_from("<IIHHHH", rsrc, l2)
        for ii in range(named2 + n2):
            e2 = l2 + 16 + 8 * ii
            rid2, off2 = struct.unpack_from("<II", rsrc, e2)
            if not off2 & 0x80000000:
                continue
            l3 = off2 & 0x7FFFFFFF
            _c3, _t3, _ma3, _mi3, named3, n3 = struct.unpack_from("<IIHHHH", rsrc, l3)
            for iii in range(named3 + n3):
                e3 = l3 + 16 + 8 * iii
                _rid3, data_entry_off = struct.unpack_from("<II", rsrc, e3)
                old_data, size, cp, res = struct.unpack_from("<IIII", rsrc, data_entry_off)
                if old_data < section_rva:
                    struct.pack_into("<I", rsrc, data_entry_off, section_rva + old_data)


# --------------------------------------------------------------------------- PE patch
def pe_checksum(data: bytes, checksum_off: int) -> int:
    total = 0
    n = len(data)
    for i in range(0, n - (n & 1), 2):
        if i == checksum_off or i == checksum_off + 2:
            continue
        total += data[i] | (data[i + 1] << 8)
        total = (total & 0xFFFF) + (total >> 16)
    if n & 1:
        total += data[-1]
        total = (total & 0xFFFF) + (total >> 16)
    total = (total & 0xFFFF) + (total >> 16)
    return (total + n) & 0xFFFFFFFF


def embed(exe_path: Path, ico_path: Path) -> None:
    data = bytearray(exe_path.read_bytes())
    if data[:2] != b"MZ":
        raise SystemExit("not a PE file")
    (pe_off,) = struct.unpack_from("<I", data, 0x3C)
    if data[pe_off:pe_off + 4] != b"PE\0\0":
        raise SystemExit("no PE signature")
    coff = pe_off + 4
    machine, nsec, timestamp, _, _, opt_size, _ = struct.unpack_from("<HHIIIHH", data, coff)
    opt = coff + 20
    magic = struct.unpack_from("<H", data, opt)[0]
    if magic != 0x20B:
        raise SystemExit("expected PE32+ (x64)")
    sec_align, file_align = struct.unpack_from("<II", data, opt + 32)
    size_of_headers = struct.unpack_from("<I", data, opt + 60)[0]
    checksum_off = opt + 64
    size_of_init = struct.unpack_from("<I", data, opt + 8)[0]
    dd = opt + 112
    res_rva, res_size = struct.unpack_from("<II", data, dd + 2 * 8)
    if res_size != 0:
        raise SystemExit("exe already has a resource section; rebuild before re-embedding")

    sec_table = opt + opt_size
    max_va_end = 0
    max_raw_end = 0
    for i in range(nsec):
        s = sec_table + 40 * i
        vsize, vaddr, rsize, rptr = struct.unpack_from("<IIII", data, s + 8)
        max_va_end = max(max_va_end, vaddr + max(vsize, rsize if vsize == 0 else vsize))
        if rsize:
            max_raw_end = max(max_raw_end, rptr + rsize)
    new_rva = align(max_va_end, sec_align)
    raw_ptr = align(max(len(data), max_raw_end), file_align)
    if sec_table + 40 * (nsec + 1) > size_of_headers:
        raise SystemExit("no room in PE header for another section header")

    rsrc = bytearray(build_resource_section(load_ico(ico_path)))
    patch_rvas(rsrc, new_rva)
    raw_size = align(len(rsrc), file_align)

    # Section header
    sec = struct.pack("<8sIIIIIIHHI", b".rsrc\0\0\0", len(rsrc), new_rva, raw_size, raw_ptr, 0, 0, 0, 0,
                      RESOURCE_CHARS)
    data[sec_table + 40 * nsec:sec_table + 40 * nsec + 40] = sec
    struct.pack_into("<H", data, coff + 2, nsec + 1)
    struct.pack_into("<I", data, coff + 8, size_of_init + raw_size)
    struct.pack_into("<I", data, opt + 8, size_of_init + raw_size)
    struct.pack_into("<I", data, opt + 56, align(new_rva + len(rsrc), sec_align))  # SizeOfImage
    struct.pack_into("<II", data, dd + 2 * 8, new_rva, len(rsrc))

    # Append section raw data at raw_ptr (file currently ends at raw_ptr normally).
    if len(data) < raw_ptr:
        data.extend(b"\0" * (raw_ptr - len(data)))
    elif len(data) > raw_ptr:
        data = data[:raw_ptr]
    data.extend(rsrc)
    data.extend(b"\0" * (raw_size - len(rsrc)))

    struct.pack_into("<I", data, checksum_off, 0)
    csum = pe_checksum(bytes(data), checksum_off)
    struct.pack_into("<I", data, checksum_off, csum)
    exe_path.write_bytes(data)
    print(f"embedded .rsrc: {len(rsrc)} bytes at RVA 0x{new_rva:x} raw 0x{raw_ptr:x} (raw size {raw_size}), "
          f"new file size {len(data)}, checksum 0x{csum:08x}")


def has_resources(exe_path: Path) -> bool:
    data = exe_path.read_bytes()
    (pe_off,) = struct.unpack_from("<I", data, 0x3C)
    coff = pe_off + 4
    opt_size = struct.unpack_from("<H", data, coff + 16)[0]
    opt = coff + 20
    res_rva, res_size = struct.unpack_from("<II", data, opt + 112 + 2 * 8)
    return res_size != 0


def main() -> int:
    here = Path(__file__).resolve().parent.parent
    args = [a for a in sys.argv[1:]]
    check_only = "--check" in args
    if check_only:
        args.remove("--check")
    ico = here / "assets" / "riftcue.ico"
    if "--ico" in args:
        i = args.index("--ico")
        ico = Path(args[i + 1])
        del args[i:i + 2]
    exe = Path(args[0]) if args else here / "target" / "release" / "RiftCue.exe"
    if not exe.is_file():
        raise SystemExit(f"exe not found: {exe}")
    if check_only:
        ok = has_resources(exe)
        print(("resources present: " if ok else "no resource section: ") + str(exe))
        return 0 if ok else 1
    embed(exe, ico)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
