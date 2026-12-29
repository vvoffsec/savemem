//! The Windows calls. Reading needs no administrator rights.
use crate::{engine::Sys, journal::Val, report::{Proc, Svc, Totals}};
use std::{ffi::c_void, path::PathBuf, ptr::{null, null_mut}, thread::sleep, time::Duration};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authorization::ConvertStringSidToSidW, GetTokenInformation, LookupAccountSidW, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
    Storage::Packaging::Appx::GetCurrentPackageFullName,
    System::{
        Com::CoTaskMemFree, Console::*, Registry::*, RemoteDesktop::*, Services::*, SystemInformation::*,
        Threading::{GetCurrentProcess, GetExitCodeProcess, INFINITE, OpenProcessToken, WaitForSingleObject}, WindowsProgramming::GetUserNameW,
    },
    UI::Shell::*,
};

pub(crate) fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub(crate) unsafe fn text(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe {
        let n = (0..).take_while(|&i| *p.add(i) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
    }
}

pub fn error(code: u32) -> String {
    match code {
        ERROR_ACCESS_DENIED => "Windows refused (it needs administrator rights, or Windows protects it)".into(),
        c => std::io::Error::from_raw_os_error(c as i32).to_string(),
    }
}

// ---------- memory ----------

#[link(name = "ntdll")]
unsafe extern "system" {
    pub fn NtQuerySystemInformation(class: u32, info: *mut c_void, len: u32, ret: *mut u32) -> i32;
}

/// SYSTEM_PROCESS_INFORMATION, as Task Manager reads it: every process, protected ones too.
#[repr(C)]
struct Spi {
    next: u32,
    threads: u32,
    ws_private: i64,
    faults: u32,
    threads_peak: u32,
    cycles: u64,
    times: [i64; 3],
    name_len: u16,
    name_max: u16,
    name: *const u16,
    priority: i32,
    pid: usize,
    parent: usize,
    handles: u32,
    session: u32,
    key: usize,
    virt_peak: usize,
    virt: usize,
    page_faults: u32,
    ws_peak: usize,
    ws: usize,
}

pub fn processes() -> Result<Vec<Proc>, String> {
    let mut buf = vec![0u64; 1 << 17];
    loop {
        let len = buf.len() * 8;
        let mut need = 0;
        match unsafe { NtQuerySystemInformation(5, buf.as_mut_ptr().cast(), len as u32, &mut need) } {
            st if st as u32 == 0xC000_0004 && len < 1 << 28 => buf.resize(buf.len() * 2, 0),
            st if st < 0 => return Err(format!("Windows did not list the processes (0x{:x})", st as u32)),
            _ => break,
        }
    }
    let mut out = vec![];
    let mut at = 0;
    let base = buf.as_ptr().cast::<u8>();
    loop {
        let p = unsafe { &*base.add(at).cast::<Spi>() };
        if p.pid != 0 {
            let name = if p.name.is_null() { String::new() } else { String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p.name, p.name_len as usize / 2) }) };
            out.push(Proc { pid: p.pid as u32, name, private: p.ws_private.max(0) as u64, working: p.ws as u64 });
        }
        if p.next == 0 {
            break;
        }
        at += p.next as usize;
    }
    Ok(out)
}

pub fn totals() -> Totals {
    unsafe {
        let mut m: MEMORYSTATUSEX = std::mem::zeroed();
        m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        GlobalMemoryStatusEx(&mut m);
        Totals { total: m.ullTotalPhys, available: m.ullAvailPhys }
    }
}

// ---------- services ----------

struct Handle(SC_HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseServiceHandle(self.0) };
    }
}

fn scm(access: u32) -> Result<Handle, String> {
    let h = unsafe { OpenSCManagerW(null(), null(), access) };
    if h.is_null() { Err(error(unsafe { GetLastError() })) } else { Ok(Handle(h)) }
}

fn open(name: &str, access: u32) -> Result<Handle, String> {
    let m = scm(SC_MANAGER_CONNECT)?;
    let h = unsafe { OpenServiceW(m.0, w(name).as_ptr(), access) };
    if h.is_null() { Err(error(unsafe { GetLastError() })) } else { Ok(Handle(h)) }
}

/// Running services with the process each one lives in.
pub fn services() -> Result<Vec<Svc>, String> {
    let m = scm(SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE)?;
    let (mut need, mut n, mut resume) = (0, 0, 0);
    let mut buf = vec![0u64; 1 << 15]; // 256 KB, the most Windows gives at once
    let mut out = vec![];
    loop {
        let ok = unsafe { EnumServicesStatusExW(m.0, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_ACTIVE, buf.as_mut_ptr().cast(), (buf.len() * 8) as u32, &mut need, &mut n, &mut resume, null()) } != 0;
        if !ok && unsafe { GetLastError() } != ERROR_MORE_DATA {
            return Err(error(unsafe { GetLastError() }));
        }
        let list = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(), n as usize) };
        out.extend(list.iter().map(|s| unsafe { Svc { name: text(s.lpServiceName), pid: s.ServiceStatusProcess.dwProcessId } }));
        if ok {
            return Ok(out);
        }
    }
}

/// (start mode, display name). None for a missing service and for drivers.
fn config(name: &str) -> Option<(String, String)> {
    let s = open(name, SERVICE_QUERY_CONFIG).ok()?;
    let mut need = 0;
    let mut buf = vec![0u64; 1024]; // 8 KB, the most Windows returns
    let c = buf.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
    unsafe {
        if QueryServiceConfigW(s.0, c, 8192, &mut need) == 0 {
            return None;
        }
        let start = match (*c).dwStartType {
            SERVICE_AUTO_START => {
                let mut d = SERVICE_DELAYED_AUTO_START_INFO { fDelayedAutostart: 0 };
                let ok = QueryServiceConfig2W(s.0, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, (&raw mut d).cast(), size_of_val(&d) as u32, &mut need) != 0;
                if ok && d.fDelayedAutostart != 0 { "delayed-auto" } else { "auto" }
            }
            SERVICE_DEMAND_START => "demand",
            SERVICE_DISABLED => "disabled",
            _ => return None,
        };
        Some((start.into(), text((*c).lpDisplayName)))
    }
}


fn state(name: &str) -> Option<SERVICE_STATUS_PROCESS> {
    let s = open(name, SERVICE_QUERY_STATUS).ok()?;
    let mut st: SERVICE_STATUS_PROCESS = unsafe { std::mem::zeroed() };
    let mut need = 0;
    let ok = unsafe { QueryServiceStatusEx(s.0, SC_STATUS_PROCESS_INFO, (&raw mut st).cast(), size_of_val(&st) as u32, &mut need) } != 0;
    ok.then_some(st)
}

pub fn service_pid(name: &str) -> u32 {
    state(name).map_or(0, |s| s.dwProcessId)
}

// ---------- registry ----------

fn split(path: &str) -> (HKEY, Vec<u16>) {
    match path.split_once('\\') {
        Some(("HKCU", s)) => (HKEY_CURRENT_USER, w(s)),
        Some(("HKLM", s)) => (HKEY_LOCAL_MACHINE, w(s)),
        Some(("HKU", s)) => (HKEY_USERS, w(s)),
        _ => unreachable!("catalog paths start with HKCU, HKLM or HKU"),
    }
}

fn key_exists(root: HKEY, sub: &[u16]) -> bool {
    unsafe {
        let mut k = null_mut();
        let rc = RegOpenKeyExW(root, sub.as_ptr(), 0, KEY_READ, &mut k);
        if rc == 0 {
            RegCloseKey(k);
        }
        rc != ERROR_FILE_NOT_FOUND && rc != ERROR_PATH_NOT_FOUND
    }
}

/// Whether the user still has an account. Deleting one can leave its profile behind.
pub(crate) fn has_account(sid: &str) -> bool {
    let known = unsafe {
        let mut p = null_mut();
        if ConvertStringSidToSidW(w(sid).as_ptr(), &mut p) == 0 {
            return false;
        }
        let (mut name, mut domain, mut n, mut d, mut kind) = ([0u16; 257], [0u16; 257], 257, 257, 0);
        let ok = LookupAccountSidW(null(), p, name.as_mut_ptr(), &mut n, domain.as_mut_ptr(), &mut d, &mut kind) != 0;
        let known = ok || GetLastError() != ERROR_NONE_MAPPED; // any other error, such as no way to the company's server, says nothing
        LocalFree(p.cast());
        known
    };
    known && key_exists(HKEY_LOCAL_MACHINE, &w(&format!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList\{sid}")))
}

/// true = the key belongs to a user whose account was deleted, and its settings went with it.
fn is_void(key: &str) -> bool {
    key.strip_prefix(r"HKU\").and_then(|k| k.split('\\').next()).is_some_and(|sid| !key_exists(HKEY_USERS, &w(sid)) && !has_account(sid))
}

/// The settings of a user who is not signed in are not there: then "it is gone" must not pass for "it is put back".
fn user_is_here(key: &str) -> Result<(), String> {
    match key.split('\\').collect::<Vec<_>>()[..] {
        ["HKU", sid, ..] if !key_exists(HKEY_USERS, &w(sid)) => Err("this belongs to another user of this PC, who must be signed in".into()),
        _ => Ok(()),
    }
}

/// Deletes the key if nothing is in it.
fn prune(root: HKEY, sub: &str) -> bool {
    unsafe {
        let (mut k, mut keys, mut values) = (null_mut(), 1, 1);
        if RegOpenKeyExW(root, w(sub).as_ptr(), 0, KEY_READ, &mut k) != 0 {
            return false;
        }
        let rc = RegQueryInfoKeyW(k, null_mut(), null_mut(), null(), &mut keys, null_mut(), null_mut(), &mut values, null_mut(), null_mut(), null_mut(), null_mut());
        RegCloseKey(k);
        rc == 0 && keys == 0 && values == 0 && RegDeleteKeyW(root, w(sub).as_ptr()) == 0
    }
}

/// The text values of a key: (name, text).
pub fn strings(path: &str) -> Vec<(String, String)> {
    let (root, sub) = split(path);
    let mut out = vec![];
    unsafe {
        let mut k = null_mut();
        if RegOpenKeyExW(root, sub.as_ptr(), 0, KEY_READ, &mut k) != 0 {
            return out;
        }
        let mut name = vec![0u16; 16384];
        let mut data = vec![0u16; 32768];
        for i in 0.. {
            let (mut nl, mut dl, mut ty) = (name.len() as u32, (data.len() * 2) as u32, 0);
            match RegEnumValueW(k, i, name.as_mut_ptr(), &mut nl, null(), &mut ty, data.as_mut_ptr().cast(), &mut dl) {
                0 if ty == REG_SZ || ty == REG_EXPAND_SZ => {
                    let t = String::from_utf16_lossy(&data[..dl as usize / 2]);
                    out.push((String::from_utf16_lossy(&name[..nl as usize]), t.trim_end_matches('\0').to_string()));
                }
                0 | ERROR_MORE_DATA => {}
                _ => break,
            }
        }
        RegCloseKey(k);
    }
    out
}

pub struct Windows;

impl Sys for Windows {
    fn service(&self, name: &str) -> Option<(String, bool)> {
        Some((config(name)?.0, state(name).is_some_and(|s| s.dwCurrentState != SERVICE_STOPPED)))
    }

    fn set_start(&mut self, name: &str, start: &str) -> Result<(), String> {
        let ty = match start {
            "auto" | "delayed-auto" => SERVICE_AUTO_START,
            "demand" => SERVICE_DEMAND_START,
            "disabled" => SERVICE_DISABLED,
            _ => return Err("unknown start mode".into()),
        };
        let s = open(name, SERVICE_CHANGE_CONFIG)?;
        unsafe {
            if ChangeServiceConfigW(s.0, SERVICE_NO_CHANGE, ty, SERVICE_NO_CHANGE, null(), null(), null_mut(), null(), null(), null(), null()) == 0 {
                return Err(error(GetLastError()));
            }
            if ty == SERVICE_AUTO_START {
                let d = SERVICE_DELAYED_AUTO_START_INFO { fDelayedAutostart: (start == "delayed-auto") as i32 };
                if ChangeServiceConfig2W(s.0, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, (&raw const d).cast()) == 0 {
                    return Err(error(GetLastError()));
                }
            }
        }
        Ok(())
    }

    fn stop(&mut self, name: &str) -> bool {
        if let Ok(s) = open(name, SERVICE_STOP) {
            let mut st: SERVICE_STATUS = unsafe { std::mem::zeroed() };
            unsafe { ControlService(s.0, SERVICE_CONTROL_STOP, &mut st) };
        }
        (0..40).any(|_| {
            let stopped = state(name).is_none_or(|s| s.dwCurrentState == SERVICE_STOPPED);
            if !stopped {
                sleep(Duration::from_millis(200));
            }
            stopped
        })
    }

    fn start(&mut self, name: &str) -> bool {
        open(name, SERVICE_START).is_ok_and(|s| unsafe { StartServiceW(s.0, 0, null()) } != 0)
    }

    fn read(&self, key: &str, name: &str) -> Val {
        let (root, sub) = split(key);
        let (mut ty, mut len, mut buf) = (0, 1024u32, [0u8; 1024]);
        match unsafe { RegGetValueW(root, sub.as_ptr(), w(name).as_ptr(), RRF_RT_ANY, &mut ty, buf.as_mut_ptr().cast(), &mut len) } {
            0 if ty == REG_DWORD && len == 4 => Val::Dword(u32::from_le_bytes(buf[..4].try_into().unwrap())),
            0 if ty == REG_SZ => Val::Text(String::from_utf16_lossy(&buf[..len as usize].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()).trim_end_matches('\0').into()),
            0 if ty == REG_BINARY => Val::Bin(buf[..len as usize].to_vec()),
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Val::Missing,
            _ => Val::Other, // unreadable counts as "leave alone"
        }
    }

    fn write(&mut self, key: &str, name: &str, v: &Val) -> Result<(), String> {
        if key.starts_with("HKCU") {
            own_registry()?;
        }
        if *v == Val::Missing && is_void(key) {
            return Ok(());
        }
        user_is_here(key)?;
        let (root, sub) = split(key);
        let set = |ty, data: &[u8]| unsafe { RegSetKeyValueW(root, sub.as_ptr(), w(name).as_ptr(), ty, data.as_ptr().cast(), data.len() as u32) };
        let rc = match v {
            Val::Missing => match unsafe { RegDeleteKeyValueW(root, sub.as_ptr(), w(name).as_ptr()) } {
                ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => 0,
                rc => rc,
            },
            Val::Dword(d) => set(REG_DWORD, &d.to_le_bytes()),
            Val::Bin(b) => set(REG_BINARY, b),
            Val::Text(t) => set(REG_SZ, &w(t).into_iter().flat_map(u16::to_le_bytes).collect::<Vec<_>>()),
            Val::Other => return Err("unexpected type".into()),
        };
        if rc != 0 {
            return Err(error(rc));
        }
        if self.read(key, name) != *v { Err("Windows did not keep the change".into()) } else { Ok(()) }
    }

    fn has_key(&self, key: &str) -> bool {
        let (root, sub) = split(key);
        key_exists(root, &sub)
    }

    fn delete_key(&mut self, key: &str) -> Result<(), String> {
        if is_void(key) {
            return Ok(());
        }
        user_is_here(key)?;
        let (root, sub) = split(key);
        match unsafe { RegDeleteTreeW(root, sub.as_ptr()) } {
            0 | ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => {}
            rc => return Err(error(rc)),
        }
        // a folder verb brought its parents with it: ...\Classes\Folder\shell and ...\Classes\Folder
        if let Some((_, mut sub)) = key.split_once('\\').filter(|_| key.contains(r"\Software\Classes\")) {
            while let Some((up, _)) = sub.rsplit_once('\\').filter(|(up, _)| !up.ends_with(r"\Classes") && prune(root, up)) {
                sub = up;
            }
        }
        Ok(())
    }

    fn swap_out(&mut self, name: &str, sid: &str, clean: bool, hides: bool) -> Result<(), String> {
        crate::win_swap::swap_out(name, sid, clean, hides)
    }

    fn may_swap_out(&self, name: &str, sid: &str) -> Result<(), String> {
        crate::win_swap::may_swap_out(name, sid)
    }
}

// ---------- who we are ----------

/// Startup apps belong to the signed-in user. Refuse when this program sees somebody else's settings: it was started with another
/// administrator's password, or from inside a packaged app, which gets a private copy of the registry.
pub(crate) fn own_registry() -> Result<(), String> {
    unsafe {
        let mut n = 0;
        if GetCurrentPackageFullName(&mut n, null_mut()) != APPMODEL_ERROR_NO_PACKAGE {
            return Err("SaveMem was started from inside another app; start it from File Explorer instead".into());
        }
        let (mut me, mut len) = ([0u16; 257], 257);
        let (mut signed_in, mut bytes) = (null_mut(), 0);
        if GetUserNameW(me.as_mut_ptr(), &mut len) == 0 || WTSQuerySessionInformationW(null_mut(), WTS_CURRENT_SESSION, WTSUserName, &mut signed_in, &mut bytes) == 0 {
            return Err("cannot tell who is signed in".into());
        }
        let same = text(me.as_ptr()).eq_ignore_ascii_case(&text(signed_in));
        WTSFreeMemory(signed_in.cast());
        if same { Ok(()) } else { Err("SaveMem runs as another user than the one who is signed in; start it without administrator rights for startup apps".into()) }
    }
}

pub fn is_admin() -> bool {
    unsafe {
        let mut t = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t) == 0 {
            return false;
        }
        let mut e = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut n = 0;
        let ok = GetTokenInformation(t, TokenElevation, (&raw mut e).cast(), size_of_val(&e) as u32, &mut n) != 0;
        CloseHandle(t);
        ok && e.TokenIsElevated != 0
    }
}

pub(crate) fn folder(id: &windows_sys::core::GUID) -> Result<PathBuf, String> {
    unsafe {
        let mut p = null_mut();
        let rc = SHGetKnownFolderPath(id, 0, null_mut(), &mut p);
        let s = text(p);
        CoTaskMemFree(p.cast());
        if rc != 0 || s.is_empty() { Err("cannot find a Windows folder that SaveMem needs".into()) } else { Ok(PathBuf::from(s)) }
    }
}

/// Only one SaveMem at a time may change the PC, or one could undo what the other is still doing. Held until it is dropped.
pub fn lock(undo: &std::path::Path) -> Result<Option<std::fs::File>, String> {
    use std::os::windows::fs::OpenOptionsExt;
    const DELETE_ON_CLOSE: u32 = 0x0400_0000;
    let f = undo.with_file_name("lock");
    let _ = std::fs::create_dir_all(f.parent().unwrap_or(&f));
    match std::fs::OpenOptions::new().write(true).create(true).access_mode(GENERIC_WRITE | 0x1_0000 /* DELETE */).share_mode(0).custom_flags(DELETE_ON_CLOSE).open(&f) {
        Ok(f) => Ok(Some(f)),
        Err(e) if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION as i32) => Err("SaveMem is still busy with another change; try again in a few minutes".into()),
        Err(_) => Ok(None), // no right to write there: the change itself says so
    }
}

/// Undo files: machine-wide changes under Program Files, where only administrators can write; the user's own in their profile.
pub fn undo_file(machine: bool) -> Result<PathBuf, String> {
    Ok(folder(if machine { &FOLDERID_ProgramFiles } else { &FOLDERID_LocalAppData })?.join("SaveMem").join("undo.txt"))
}

pub fn utf8_console() {
    unsafe { SetConsoleOutputCP(65001) };
}

/// The console window belongs to this program alone: it was opened by a double click and closes when it ends.
pub fn own_console() -> bool {
    let mut p = [0u32; 2];
    unsafe { GetConsoleProcessList(p.as_mut_ptr(), 2) == 1 }
}

/// Quotes one argument the way Windows programs split their command line.
fn quote(a: &str) -> String {
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in a.chars() {
        if c == '"' {
            out.push_str(&"\\".repeat(slashes + 1)); // the ones already written, doubled, and one for the quote
        }
        slashes = if c == '\\' { slashes + 1 } else { 0 };
        out.push(c);
    }
    out + &"\\".repeat(slashes) + "\""
}

/// Runs this program again with administrator rights and waits for it. Windows asks the user first.
pub fn run_as_admin(args: &[&str]) -> Result<bool, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let (verb, file) = (w("runas"), w(&exe.to_string_lossy()));
    let params = w(&args.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" "));
    unsafe {
        let mut i: SHELLEXECUTEINFOW = std::mem::zeroed();
        i.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        i.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
        (i.lpVerb, i.lpFile, i.lpParameters) = (verb.as_ptr(), file.as_ptr(), params.as_ptr());
        if ShellExecuteExW(&mut i) == 0 {
            return Err(match GetLastError() {
                ERROR_CANCELLED => "You didn't give permission, so nothing was changed there.".into(),
                c => error(c),
            });
        }
        if i.hProcess.is_null() {
            return Err("Windows did not start SaveMem as administrator.".into());
        }
        WaitForSingleObject(i.hProcess, INFINITE);
        let mut code = 1;
        GetExitCodeProcess(i.hProcess, &mut code);
        CloseHandle(i.hProcess);
        Ok(code == 0)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn quoted_arguments_survive() {
        for (a, q) in [("My App", r#""My App""#), (r"a\", r#""a\\""#), (r#"a"b"#, r#""a\"b""#), (r#"a\"b"#, r#""a\\\"b""#), ("", r#""""#)] {
            assert_eq!(super::quote(a), q);
        }
    }
}
