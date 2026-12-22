//! Small Win32 helpers: process snapshot, process CPU time, shell launch, message box.
use std::collections::HashSet;
use std::ffi::c_void;
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, MB_ICONERROR, MB_ICONINFORMATION, MB_OK, SW_SHOWNORMAL,
};

pub fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Lower-cased names of all running executables via a Toolhelp32 snapshot.
/// Returns None if the snapshot cannot be taken.
pub fn running_process_names() -> Option<HashSet<String>> {
    processes().map(|v|v.into_iter().map(|(name,_)|name).collect())
}
pub fn game_pids()->Vec<u32>{
    processes().unwrap_or_default().into_iter().filter_map(|(name,pid)| (name=="tslgame.exe").then_some(pid)).collect()
}
fn processes() -> Option<Vec<(String,u32)>> {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut names = Vec::new();
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut entry);
        while ok != 0 {
            let end = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..end]).to_ascii_lowercase();
            if !name.is_empty() {
                names.push((name,entry.th32ProcessID));
            }
            ok = Process32NextW(snap, &mut entry);
        }
        CloseHandle(snap);
        Some(names)
    }
}

fn filetime_to_u64(ft: &FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
}

/// Total CPU time (kernel + user) used by this process so far, in 100 ns units.
pub fn process_cpu_time() -> Option<u64> {
    unsafe {
        let mut creation: FILETIME = std::mem::zeroed();
        let mut exit: FILETIME = std::mem::zeroed();
        let mut kernel: FILETIME = std::mem::zeroed();
        let mut user: FILETIME = std::mem::zeroed();
        let ok = GetProcessTimes(
            GetCurrentProcess(),
            &mut creation,
            &mut exit,
            &mut kernel,
            &mut user,
        );
        if ok == 0 {
            return None;
        }
        Some(filetime_to_u64(&kernel) + filetime_to_u64(&user))
    }
}

fn shell_open(target: &str, params: Option<&str>) -> bool {
    let op = to_wide("open");
    let target_w = to_wide(target);
    let params_w = params.map(to_wide);
    unsafe {
        let r = ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            target_w.as_ptr(),
            params_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
            std::ptr::null(),
            SW_SHOWNORMAL,
        );
        (r as isize) > 32
    }
}

/// Open a URL with the default browser.
pub fn open_url(url: &str) -> bool {
    shell_open(url, None)
}

/// Open a directory in File Explorer.
pub fn open_folder(path: &std::path::Path) -> bool {
    shell_open(&path.to_string_lossy(), None)
}

pub fn message_box(title: &str, text: &str, error: bool) {
    let t = to_wide(title);
    let m = to_wide(text);
    let flags = MB_OK | if error { MB_ICONERROR } else { MB_ICONINFORMATION };
    unsafe {
        MessageBoxW(std::ptr::null_mut(), m.as_ptr(), t.as_ptr(), flags);
    }
}

#[allow(dead_code)]
fn _keep_c_void_import(_p: *mut c_void) {}

// Some Windows mixer versions show a game-owned helper window's title.
pub fn mixer_hint(pid:u32)->String {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    use windows_sys::Win32::Foundation::{HWND,LPARAM,BOOL};
    unsafe extern "system" fn check(hwnd:HWND, arg:LPARAM)->BOOL {
        let mut owner=0;
        GetWindowThreadProcessId(hwnd,&mut owner);
        let pair=&mut *(arg as *mut (u32,bool));
        if owner==pair.0 {
            let mut title=[0u16;128];
            let n=GetWindowTextW(hwnd,title.as_mut_ptr(),128);
            if n>0 && String::from_utf16_lossy(&title[..n as usize])=="D3DProxyWindow" {pair.1=true;}
        }
        1
    }
    let mut pair=(pid,false);
    unsafe{EnumWindows(Some(check),&mut pair as *mut _ as isize);}
    if pair.1 {"PUBG owns the D3DProxyWindow label on this PC. Look for that name in Volume mixer.".into()}
    else {"Look for PUBG or TslGame in Volume mixer.".into()}
}
