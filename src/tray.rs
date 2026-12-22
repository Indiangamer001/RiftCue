//! Native Win32 notification-area (system tray) icon with a small popup menu.
//!
//! The tray keeps processing active while the panel is hidden. Menu:
//!   Open RiftCue  (also on left click)
//!   Open config folder
//!   Quit
//! The icon bitmap is loaded from the embedded multi-size `riftcue.ico`.
use crate::winutil::{open_folder, to_wide};
use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE,
    NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
    GetSystemMetrics, LoadIconW, PostMessageW, PostQuitMessage, RegisterClassExW,
    RegisterWindowMessageW, SetForegroundWindow, SetMenuDefaultItem, TrackPopupMenu,
    TranslateMessage, UnregisterClassW, HMENU, HICON, IDI_APPLICATION,
    LR_DEFAULTCOLOR, MF_SEPARATOR, MF_STRING, MSG, SM_CXSMICON, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_CLOSE, WM_COMMAND, WM_CONTEXTMENU,
    WM_DESTROY, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSEXW,
};

const ICON_BYTES: &[u8] = include_bytes!("../assets/riftcue.ico");
const WM_TRAY: u32 = WM_APP + 1;
const ID_OPEN: u32 = 1;
const ID_CONFIG: u32 = 2;
const ID_QUIT: u32 = 3;
const TRAY_UID: u32 = 1;
const CLASS_NAME: &str = "RiftCueTrayWindow";

static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
static TRAY_ICON: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_CREATED_MSG: AtomicU32 = AtomicU32::new(0);
pub fn existing()->bool{
    unsafe{
        let hwnd=windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW(to_wide(CLASS_NAME).as_ptr(),ptr::null());
        if hwnd.is_null(){
            if windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW(to_wide("StepSoundTrayWindow").as_ptr(),ptr::null()).is_null(){return false}
            crate::winutil::message_box("RiftCue","Quit StepSound from the tray first to avoid two apps adjusting PUBG at once.",false);
            return true
        }
        if !windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW(to_wide("RiftCueNative3").as_ptr(),ptr::null()).is_null(){
            PostMessageW(hwnd,WM_COMMAND,ID_OPEN as usize,0);
        }else{crate::winutil::message_box("RiftCue","Quit the older RiftCue copy from the tray before starting this version.",false);}
        true
    }
}
static CONFIG_DIR: OnceLock<PathBuf> = OnceLock::new();
static TIP_WIDE: OnceLock<Vec<u16>> = OnceLock::new();

/// Ask a running tray message loop to exit cleanly (thread-safe, signal-safe).
pub fn request_quit() {
    let hwnd = TRAY_HWND.load(Ordering::SeqCst) as HWND;
    if !hwnd.is_null() {
        unsafe {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
    }
}

/// Run the tray message loop on the calling thread until the user quits or
/// `request_quit()` is called. `config_dir` is opened by "Open config folder".
pub fn run(state: std::sync::Arc<crate::app::AppState>, config_dir: PathBuf) -> Result<(), String> {

    let _ = CONFIG_DIR.set(config_dir);
    let tip = to_wide(&format!("RiftCue {}", crate::app::APP_VERSION));
    let _ = TIP_WIDE.set(tip);

    unsafe {
        let hinstance = GetModuleHandleW(ptr::null());
        let class_w = to_wide(CLASS_NAME);
        let title_w = to_wide("RiftCue");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: ptr::null_mut(),
            hCursor: ptr::null_mut(),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: class_w.as_ptr(),
            hIconSm: ptr::null_mut(),
        };
        if RegisterClassExW(&wc) == 0 {
            return Err("RegisterClassExW failed".to_string());
        }
        let hwnd = CreateWindowExW(
            0,
            class_w.as_ptr(),
            title_w.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            hinstance,
            ptr::null(),
        );
        if hwnd.is_null() {
            UnregisterClassW(class_w.as_ptr(), hinstance);
            return Err("CreateWindowExW failed".to_string());
        }
        TRAY_HWND.store(hwnd as isize, Ordering::SeqCst);

        // Load our icon from the embedded .ico; fall back to the stock app icon.
        let want = GetSystemMetrics(SM_CXSMICON).max(16);
        let mut owns_icon = false;
        let mut icon = load_icon_from_ico(ICON_BYTES, want).unwrap_or(ptr::null_mut());
        if !icon.is_null() {
            owns_icon = true;
        } else {
            icon = LoadIconW(ptr::null_mut(), IDI_APPLICATION);
        }
        TRAY_ICON.store(icon as isize, Ordering::SeqCst);

        let taskbar_msg = RegisterWindowMessageW(to_wide("TaskbarCreated").as_ptr());
        TASKBAR_CREATED_MSG.store(taskbar_msg, Ordering::SeqCst);

        if !add_icon(hwnd) {
            TRAY_HWND.store(0, Ordering::SeqCst);
            DestroyWindow(hwnd);
            if owns_icon && !icon.is_null() {
                DestroyIcon(icon);
            }
            UnregisterClassW(class_w.as_ptr(), hinstance);
            return Err("Shell_NotifyIconW(NIM_ADD) failed".to_string());
        }

        crate::panel::create(state,icon)?;
        let mut msg: MSG = std::mem::zeroed();
        loop {
            let r = GetMessageW(&mut msg, ptr::null_mut(), 0, 0);
            if r <= 0 {
                break;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        remove_icon(hwnd);
        TRAY_HWND.store(0, Ordering::SeqCst);
        if owns_icon && !icon.is_null() {
            DestroyIcon(icon);
        }
        TRAY_ICON.store(0, Ordering::SeqCst);
        UnregisterClassW(class_w.as_ptr(), hinstance);
    }
    Ok(())
}

fn make_nid(hwnd: HWND, flags: u32, with_tip: bool) -> NOTIFYICONDATAW {
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_UID;
    nid.uFlags = flags;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = TRAY_ICON.load(Ordering::SeqCst) as HICON;
    if with_tip {
        if let Some(tip) = TIP_WIDE.get() {
            let n = tip.len().min(nid.szTip.len());
            nid.szTip[..n].copy_from_slice(&tip[..n]);
            nid.szTip[n - 1] = 0;
        }
    }
    nid
}

fn add_icon(hwnd: HWND) -> bool {
    let nid = make_nid(
        hwnd,
        NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
        true,
    );
    unsafe { Shell_NotifyIconW(NIM_ADD, &nid) != 0 }
}

fn remove_icon(hwnd: HWND) {
    let nid = make_nid(hwnd, 0, false);
    unsafe {
        Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

fn open_ui() {
    crate::panel::show();
}

fn open_config() {
    if let Some(dir) = CONFIG_DIR.get() {
        if !dir.exists() {
            let _ = std::fs::create_dir_all(dir);
        }
        open_folder(dir);
    }
}

unsafe fn show_menu(hwnd: HWND) {
    let menu: HMENU = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    let s_open = to_wide("Open RiftCue");
    let s_cfg = to_wide("Open config folder");
    let s_quit = to_wide("Quit");
    AppendMenuW(menu, MF_STRING, ID_OPEN as usize, s_open.as_ptr());
    SetMenuDefaultItem(menu, ID_OPEN, 0);
    AppendMenuW(menu, MF_STRING, ID_CONFIG as usize, s_cfg.as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
    AppendMenuW(menu, MF_STRING, ID_QUIT as usize, s_quit.as_ptr());

    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(
        menu,
        TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
        pt.x,
        pt.y,
        0,
        hwnd,
        ptr::null(),
    ) as u32;
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);

    match cmd {
        ID_OPEN => open_ui(),
        ID_CONFIG => open_config(),
        ID_QUIT => crate::panel::quit_from_tray(),
        _ => {}
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let taskbar_msg = TASKBAR_CREATED_MSG.load(Ordering::Relaxed);
    if taskbar_msg != 0 && msg == taskbar_msg {
        // Explorer restarted: re-register the icon.
        add_icon(hwnd);
        return 0;
    }
    match msg {
        WM_TRAY => {
            match lparam as u32 {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => open_ui(),
                WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(hwnd),
                _ => {}
            }
            0
        }
        WM_COMMAND => {
            match (wparam & 0xFFFF) as u32 {
                ID_OPEN => open_ui(),
                ID_CONFIG => open_config(),
                ID_QUIT => crate::panel::quit_from_tray(),
                _ => {}
            }
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            remove_icon(hwnd);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Load an HICON from ICO file bytes (PNG- or DIB-compressed entries), choosing
/// the entry closest to `want` pixels. Returns null if the data is unusable.
pub(crate) fn load_icon_from_ico(bytes: &[u8], want: i32) -> Option<HICON> {
    if bytes.len() < 6 {
        return None;
    }
    let count = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    if bytes.len() < 6 + 16 * count {
        return None;
    }
    let mut best: Option<(i32, usize, usize)> = None; // (distance, size, offset)
    for i in 0..count {
        let e = &bytes[6 + 16 * i..6 + 16 * (i + 1)];
        let dim = if e[0] == 0 { 256 } else { e[0] as i32 };
        let size = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as usize;
        let off = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as usize;
        if size == 0 || off.checked_add(size).map_or(true, |end| end > bytes.len()) {
            continue;
        }
        let dist = (dim - want).abs();
        if best.map_or(true, |(d, _, _)| dist < d) {
            best = Some((dist, size, off));
            if dist == 0 {
                break;
            }
        }
    }
    let (_, size, off) = best?;
    unsafe {
        let h = CreateIconFromResourceEx(
            bytes[off..].as_ptr(),
            size as u32,
            1,
            0x0003_0000,
            0,
            0,
            LR_DEFAULTCOLOR,
        );
        if h.is_null() {
            None
        } else {
            Some(h)
        }
    }
}

#[allow(dead_code)]
fn _keep_import(_: *mut c_void) {}

pub fn notify_output(message:&str){
    use windows_sys::Win32::UI::Shell::{NIF_INFO,NIM_MODIFY,NIIF_INFO};
    let hwnd=TRAY_HWND.load(Ordering::SeqCst) as HWND;
    if hwnd.is_null(){return}
    let mut nid=make_nid(hwnd,NIF_INFO,false);
    nid.dwInfoFlags=NIIF_INFO;
    let title=to_wide("RiftCue · Check playback");
    nid.szInfoTitle[..title.len()].copy_from_slice(&title);
    let text=to_wide(message);
    let n=(nid.szInfo.len()-1).min(text.len());
    nid.szInfo[..n].copy_from_slice(&text[..n]);
    unsafe{Shell_NotifyIconW(NIM_MODIFY,&nid);}
}
