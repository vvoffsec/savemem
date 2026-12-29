//! The Windows side of the swaps: files, scheduled tasks and programs. All of it needs administrator rights.
use crate::{engine::Sys, swap::{self, Kind, Parts, Swap, Task}, win::{self, Windows, error, text, w}};
use std::{fs, io::{Read, Write}, os::windows::{fs::OpenOptionsExt, process::CommandExt}, path::{Path, PathBuf}, process::{Command, Stdio}, ptr::null, sync::mpsc, thread::{self, sleep}, time::{Duration, Instant}};
use windows_sys::Win32::{
    Foundation::*,
    Security::{Authorization::ConvertSidToStringSidW, *},
    Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW, QueryDosDeviceW, SECURITY_IDENTIFICATION},
    System::{SystemInformation::GetSystemDirectoryW, Threading::*, WindowsProgramming::DRIVE_FIXED},
    UI::{Shell::{ABM_GETSTATE, ABM_SETSTATE, ABS_ALWAYSONTOP, ABS_AUTOHIDE, APPBARDATA, FOLDERID_LocalAppData, FOLDERID_ProgramData, FOLDERID_ProgramFiles, FOLDERID_RoamingAppData, SHAppBarMessage}, WindowsAndMessaging::FindWindowW},
};

include!(concat!(env!("OUT_DIR"), "/parts.rs"));

/// Whether this build carries the programs of this swap.
pub fn included(s: &swap::Swap) -> bool {
    s.files.iter().all(|(_, exe)| part(exe).is_some())
}

/// The program, packed by build.rs.
fn part(exe: &str) -> Option<&'static [u8]> {
    PARTS.iter().find(|p| p.0 == exe).map(|p| p.1)
}

fn program_files() -> Result<PathBuf, String> {
    win::folder(&FOLDERID_ProgramFiles)
}

fn system32(exe: &str) -> PathBuf {
    let mut b = [0u16; 260];
    let n = unsafe { GetSystemDirectoryW(b.as_mut_ptr(), 260) } as usize;
    PathBuf::from(String::from_utf16_lossy(&b[..n.min(260)])).join(exe)
}

fn explorer() -> PathBuf {
    system32("").with_file_name("explorer.exe") // next to System32
}

/// Runs a program without a window. Err = what it said.
fn quiet(exe: &Path, args: &[&str]) -> Result<(), String> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let o = Command::new(exe).args(args).stdin(Stdio::null()).creation_flags(CREATE_NO_WINDOW).output().map_err(|e| format!("{}: {e}", exe.display()))?;
    if o.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&o.stderr);
    Err(format!("{} failed: {}", exe.file_name().unwrap_or_default().to_string_lossy(), said.lines().next().unwrap_or("no reason given").trim()))
}

fn schtasks(args: &[&str]) -> Result<(), String> {
    quiet(&system32("schtasks.exe"), args)
}

fn task_exists(name: &str) -> bool {
    system32("Tasks").join(name).exists() || Windows.has_key(&format!(r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Schedule\TaskCache\Tree\{name}"))
}

fn create_task(name: &str, xml: &str) -> Result<(), String> {
    // next to the undo file, where only administrators can change it before Windows reads it
    let file = program_files()?.join("SaveMem").join("task.xml");
    let e = |e: std::io::Error| format!("{}: {e}", file.display());
    fs::create_dir_all(file.parent().unwrap()).map_err(e)?;
    let bytes: Vec<u8> = [0xFEFF].into_iter().chain(xml.encode_utf16()).flat_map(u16::to_le_bytes).collect();
    fs::write(&file, bytes).map_err(e)?;
    let r = schtasks(&["/Create", "/TN", name, "/XML", &file.to_string_lossy()]);
    let _ = fs::remove_file(&file);
    r
}

fn my_sid() -> Result<String, String> {
    unsafe {
        let mut t = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t) == 0 {
            return Err(error(GetLastError()));
        }
        let (mut buf, mut n) = ([0u64; 32], 0);
        let ok = GetTokenInformation(t, TokenUser, buf.as_mut_ptr().cast(), size_of_val(&buf) as u32, &mut n) != 0;
        CloseHandle(t);
        let mut p = std::ptr::null_mut();
        if !ok || ConvertSidToStringSidW((*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut p) == 0 {
            return Err("cannot tell who is signed in".into());
        }
        let s = text(p);
        LocalFree(p.cast());
        Ok(s)
    }
}

/// The program of a process as Windows' kernel names it (\Device\HarddiskVolume3\...). Works for the search too, which runs as
/// SYSTEM and can't be opened without administrator rights.
fn kernel_image(pid: u32) -> Option<String> {
    #[repr(C)]
    struct Query { pid: usize, len: u16, max: u16, name: *mut u16 }
    let mut b = [0u16; 1024];
    let mut q = Query { pid: pid as usize, len: 0, max: size_of_val(&b) as u16, name: b.as_mut_ptr() };
    let rc = unsafe { win::NtQuerySystemInformation(88, (&raw mut q).cast(), size_of::<Query>() as u32, std::ptr::null_mut()) };
    (rc >= 0).then(|| String::from_utf16_lossy(&b[..q.len as usize / 2]))
}

/// The kernel's name for a path such as C:\Program Files\...
fn kernel_path(p: &str) -> Option<String> {
    let mut b = [0u16; 1024];
    let n = unsafe { QueryDosDeviceW(w(p.get(..2)?).as_ptr(), b.as_mut_ptr(), 1024) };
    (n != 0).then(|| format!("{}{}", unsafe { text(b.as_ptr()) }, &p[2..]))
}

/// The program of a process, with its full path.
fn image(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let (mut b, mut n) = ([0u16; 1024], 1024);
        let ok = QueryFullProcessImageNameW(h, 0, b.as_mut_ptr(), &mut n) != 0;
        CloseHandle(h);
        ok.then(|| String::from_utf16_lossy(&b[..n as usize]))
    }
}

/// The processes that run SaveMem's copy of a program, not another one of the same name.
pub fn ours(folder: &str, exe: &str) -> Vec<u32> {
    let Ok(path) = program_files().map(|p| p.join(folder).join(exe).to_string_lossy().into_owned()) else { return vec![] };
    let kernel = kernel_path(&path);
    let same = |pid| match image(pid) {
        Some(i) => i.eq_ignore_ascii_case(&path),
        None => kernel_image(pid).zip(kernel.as_ref()).is_some_and(|(i, k)| i.eq_ignore_ascii_case(k)),
    };
    win::processes().unwrap_or_default().into_iter().filter(|p| p.name.eq_ignore_ascii_case(exe) && same(p.pid)).map(|p| p.pid).collect()
}

/// Lets an administrator end a program that runs as SYSTEM.
fn debug_privilege() {
    unsafe {
        let mut t = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut t) == 0 {
            return;
        }
        let mut p: TOKEN_PRIVILEGES = std::mem::zeroed();
        p.PrivilegeCount = 1;
        p.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
        if LookupPrivilegeValueW(null(), w("SeDebugPrivilege").as_ptr(), &mut p.Privileges[0].Luid) != 0 {
            AdjustTokenPrivileges(t, 0, &p, 0, std::ptr::null_mut(), std::ptr::null_mut());
        }
        CloseHandle(t);
    }
}

fn end(pid: u32) {
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, pid);
        if !h.is_null() {
            TerminateProcess(h, 0);
            WaitForSingleObject(h, 5000);
            CloseHandle(h);
        }
    }
}

fn windows_taskbar() -> bool {
    unsafe { !FindWindowW(w("Shell_TrayWnd").as_ptr(), null()).is_null() }
}

fn taskbar(message: u32, state: u32) -> usize {
    unsafe {
        let mut d: APPBARDATA = std::mem::zeroed();
        d.cbSize = size_of::<APPBARDATA>() as u32;
        d.hWnd = FindWindowW(w("Shell_TrayWnd").as_ptr(), null());
        d.lParam = state as isize;
        SHAppBarMessage(message, &mut d)
    }
}

fn taskbar_hides() -> bool {
    taskbar(ABM_GETSTATE, 0) & ABS_AUTOHIDE as usize != 0
}

/// WinRust's bar makes the Windows taskbar hide itself, and Explorer remembers that. A new Explorer needs a moment to take it.
fn set_taskbar(hides: bool) {
    let mut right = 0;
    for _ in 0..30 {
        if taskbar_hides() == hides {
            right += 1;
            if right == 6 {
                return;
            }
        } else {
            right = 0;
            taskbar(ABM_SETSTATE, if hides { ABS_AUTOHIDE } else { ABS_ALWAYSONTOP });
        }
        sleep(Duration::from_millis(250));
    }
}

/// Where the bar writes down the Windows settings that it changes while it runs: the taskbar's mode, the color of the taskbar and
/// the touchpad's swipes. Its `--restore` puts them back and deletes the files.
fn notes() -> Vec<PathBuf> {
    let Ok(d) = win::folder(&FOLDERID_RoamingAppData) else { return vec![] };
    ["taskbar-state", "system-theme", "touchpad-swipes"].map(|n| d.join(format!("topbar-{n}.txt"))).into()
}

/// A file or folder that WinRust's programs put directly into AppData\Roaming.
fn loose(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["launcher-hotkey.txt", "bar-clock.txt", "topbar-taskband"].contains(&n.as_str()) || ((n.starts_with("topbar-") || n.starts_with("winrust-")) && (n.ends_with(".txt") || n.ends_with(".tmp")))
}

/// In WinRust's folders, but made by the user or the only way back from something. WinRust's own uninstaller keeps these too.
const KEEP: &[&str] = &["mods", "store", "notepad-session", "regedit-backups", "registry-backups"];

/// The parts of a saved folder that undo keeps.
fn kept(folder: &Path) -> Vec<PathBuf> {
    KEEP.iter().map(|k| folder.join(k)).filter(|p| fs::read_dir(p).is_ok_and(|mut d| d.next().is_some())).collect()
}

/// What WinRust's programs save for the user: settings, history and copies of pictures.
fn data() -> Vec<PathBuf> {
    let mut v = vec![];
    for (at, folders) in [(&FOLDERID_RoamingAppData, &["WinRust", "rust-explorer"][..]), (&FOLDERID_LocalAppData, &["WinRust", "rust-explorer", "rs-shell", "rs-search", "reshell"]), (&FOLDERID_ProgramData, &["WinRust"])] {
        if let Ok(d) = win::folder(at) {
            v.extend(folders.iter().map(|f| d.join(f)));
        }
    }
    if let Some(files) = win::folder(&FOLDERID_RoamingAppData).ok().and_then(|d| fs::read_dir(d).ok()) {
        v.extend(files.flatten().filter(|f| loose(&f.file_name().to_string_lossy())).map(|f| f.path()));
    }
    v.push(std::env::temp_dir().join("rx-drag.log")); // WinRust-zip, next to it, may hold the only copy of an edited file
    v.retain(|p| p.symlink_metadata().is_ok());
    v
}

fn data_key(sid: &str) -> String {
    format!(r"HKU\{sid}\Software\WinRust")
}

fn delete_data(sid: &str) -> Result<(), String> {
    let keep = notes(); // one that is still there has a setting that could not be put back
    for p in data().into_iter().filter(|p| !keep.contains(p)) {
        // never look inside a link: this runs as administrator, and anyone may make one in ProgramData
        let link = p.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink());
        let shared = win::folder(&FOLDERID_ProgramData).is_ok_and(|d| p.starts_with(d));
        let kept = if link || shared { vec![] } else { kept(&p) };
        let parts = if kept.is_empty() { vec![p] } else { fs::read_dir(&p).map_err(|e| format!("{}: {e}", p.display()))?.flatten().map(|f| f.path()).collect() };
        let is_kept = |p: &Path| kept.iter().any(|k| k.file_name().zip(p.file_name()).is_some_and(|(a, b)| a.eq_ignore_ascii_case(b)));
        for p in parts.iter().filter(|p| !is_kept(p)) {
            if p.symlink_metadata().is_ok_and(|m| m.is_file()) {
                fs::remove_file(p).map_err(|e| format!("{}: {e}", p.display()))?;
            } else {
                remove_folder(p)?;
            }
        }
    }
    Windows.delete_key(&data_key(sid))
}

/// The bar pins its file manager to the taskbar when File Explorer isn't pinned. Without the program that pin is dead.
fn remove_pins() {
    let Ok(d) = win::folder(&FOLDERID_RoamingAppData) else { return };
    let Ok(files) = fs::read_dir(d.join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar")) else { return };
    for f in files.flatten().map(|f| f.path()).filter(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk"))) {
        if fs::read(&f).is_ok_and(|b| swap::points_to_file_manager(&b)) {
            let _ = fs::remove_file(f);
        }
    }
}

const EXPLORER_TASK: &str = "savemem-explorer";

/// Makes sure that the Windows taskbar is back.
fn give_taskbar_back(bar: &Path, had_bar: bool, hides: bool) -> Result<(), String> {
    // it leaves this folder at its first start
    let ran = had_bar || !windows_taskbar() || notes().iter().any(|f| f.exists()) || win::folder(&FOLDERID_RoamingAppData).is_ok_and(|d| d.join("topbar-taskband").exists());
    if !ran {
        return Ok(()); // --restore would only reset the user's own taskbar setting
    }
    bring_taskbar(bar)?;
    set_taskbar(hides);
    Ok(())
}

fn bring_taskbar(bar: &Path) -> Result<(), String> {
    let up = || (0..75).any(|_| windows_taskbar() || { sleep(Duration::from_millis(200)); false });
    if bar.exists() {
        let _ = quiet(bar, &["--restore"]);
        if up() {
            return Ok(());
        }
    }
    if windows_taskbar() {
        return Ok(());
    }
    // Explorer must run with the user's normal rights, and a task is the way there from an administrator's program
    // rs-shell's stand-in for Explorer would keep the new one from taking the desktop
    let stand_in = system32("ShellAppRuntime.exe").to_string_lossy().into_owned();
    let all = win::processes().unwrap_or_default();
    all.iter().filter(|p| p.name.eq_ignore_ascii_case("ShellAppRuntime.exe") && image(p.pid).is_some_and(|i| i.eq_ignore_ascii_case(&stand_in))).for_each(|p| end(p.pid));
    let name = EXPLORER_TASK;
    let t = Task { name: name.into(), exe: ("", ""), args: String::new(), user: Some(my_sid()?) };
    let _ = schtasks(&["/Delete", "/TN", name, "/F"]);
    let r = create_task(name, &t.xml_for(&explorer().to_string_lossy(), false)).and_then(|_| schtasks(&["/Run", "/TN", name]));
    let back = r.is_ok() && up();
    let _ = schtasks(&["/Delete", "/TN", name, "/F"]);
    if back { Ok(()) } else { Err("the Windows taskbar did not come back; sign out and in again".into()) }
}

fn remove_folder(p: &Path) -> Result<(), String> {
    for _ in 0..25 {
        match fs::remove_dir_all(p) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => sleep(Duration::from_millis(200)), // a program that just ended holds its file a moment
            _ => return Ok(()),
        }
    }
    fs::remove_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))
}

/// `Sys::may_swap_out`.
pub(crate) fn may_swap_out(name: &str, sid: &str) -> Result<(), String> {
    // the desktop belongs to one person: only from their own session can it come back
    if swap::find(name).is_some_and(|s| s.kind == Kind::Desktop) && my_sid()? != sid && win::has_account(sid) {
        return Err("the person who swapped this has to swap it back, signed in as an administrator".into());
    }
    if Windows.has_key(WINRUST_INSTALLED) {
        return Err("WinRust itself was installed over it; remove that with WinRust's own installer first".into());
    }
    Ok(())
}

/// WinRust's entry in Windows' list of installed apps. Its uninstaller removes it with the last part.
const WINRUST_INSTALLED: &str = r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\WinRust";

/// `Sys::swap_out`.
pub(crate) fn swap_out(name: &str, sid: &str, clean: bool, hides: bool) -> Result<(), String> {
    let s = swap::find(name).ok_or("unknown swap")?;
    let pf = program_files()?;
    debug_privilege();
    if task_exists(EXPLORER_TASK) {
        let _ = schtasks(&["/Delete", "/TN", EXPLORER_TASK, "/F"]); // not /End: that would end the user's Explorer
    }
    for t in swap::task_names(s.kind) {
        if task_exists(&t) {
            let _ = schtasks(&["/End", "/TN", &t]);
            schtasks(&["/Delete", "/TN", &t, "/F"])?;
        }
    }
    let had_bar = s.kind == Kind::Desktop && !ours("topbar", "topbar.exe").is_empty();
    // twice: the last one, the watcher, starts the others again
    for _ in 0..2 {
        for (folder, exe) in s.files.iter().rev() {
            ours(folder, exe).into_iter().for_each(end);
        }
    }
    if let Some((_, exe)) = s.files.iter().find(|(f, e)| !ours(f, e).is_empty()) {
        return Err(format!("{exe} would not stop"));
    }
    if s.kind == Kind::Desktop {
        give_taskbar_back(&pf.join("topbar").join("topbar.exe"), had_bar, hides)?;
    }
    for (folder, _) in s.files {
        remove_folder(&pf.join(folder))?;
    }
    if s.kind == Kind::Search {
        // the list of file names that the search kept for its next start
        remove_folder(&system32(r"config\systemprofile\AppData\Local\rs-search"))?;
    }
    // another administrator can swap the search back too, but these files are looked up for whoever runs SaveMem
    if my_sid()? != sid {
        return Ok(());
    }
    if s.kind == Kind::Desktop {
        remove_pins();
    }
    if clean { delete_data(sid) } else { Ok(()) }
}

/// One question to the new search. It says nothing until it has read the whole drive.
fn ask(drive: char, q: &str) -> Option<String> {
    let mut f = fs::OpenOptions::new().read(true).write(true).security_qos_flags(SECURITY_IDENTIFICATION).open(format!(r"\\.\pipe\rs-search-{drive}")).ok()?;
    f.write_all(q.as_bytes()).ok()?;
    let mut out = vec![];
    let _ = f.read_to_end(&mut out); // it ends by closing the pipe, which reads as an error
    Some(String::from_utf8_lossy(&out).into_owned())
}

fn system_drive() -> char {
    system32("").to_string_lossy().chars().next().unwrap_or('C').to_ascii_uppercase()
}

impl Parts for Windows {
    fn ready(&self, s: &Swap) -> Result<String, String> {
        if s.files.iter().any(|(_, exe)| part(exe).is_none()) {
            return Err("this copy of SaveMem was built without WinRust's programs".into());
        }
        if !win::is_admin() {
            return Err("needs administrator rights".into());
        }
        win::own_registry().map_err(|_| "SaveMem has to run as the person who is signed in, and that person must be an administrator of this PC")?;
        let pf = program_files()?;
        let mine: Vec<&str> = swap::SWAPS.iter().filter(|o| o.kind != s.kind).flat_map(|o| o.files).map(|f| f.0).collect();
        if swap::WINRUST_FOLDERS.iter().any(|f| !mine.contains(f) && pf.join(f).exists()) || self.has_key(WINRUST_INSTALLED) {
            return Err("WinRust itself is installed on this PC, so SaveMem leaves this part alone; use WinRust's own installer".into());
        }
        if s.kind == Kind::Search && !self.drives().contains(&system_drive()) {
            return Err("the new search can't read the Windows drive".into());
        }
        if let Some(t) = swap::tasks(s.kind, "", &self.drives()).into_iter().find(|t| task_exists(&t.name)) {
            return Err(format!("there is a scheduled task named {} already, so this part was left alone", t.name));
        }
        my_sid()
    }

    fn has_data(&self, sid: &str) -> bool {
        // what an earlier undo kept is no reason to keep more this time
        data().iter().any(|p| kept(p).is_empty() || fs::read_dir(p).is_ok_and(|d| d.count() > kept(p).len())) || self.has_key(&data_key(sid))
    }

    fn taskbar_hides(&self) -> bool {
        taskbar_hides()
    }

    fn build(&self) -> u32 {
        win::strings(r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion").into_iter().find(|v| v.0.eq_ignore_ascii_case("CurrentBuildNumber")).and_then(|v| v.1.parse().ok()).unwrap_or(22000)
    }

    fn program_files(&self) -> String {
        program_files().map_or(String::new(), |p| p.to_string_lossy().into_owned())
    }

    fn drives(&self) -> Vec<char> {
        let all = unsafe { GetLogicalDrives() };
        (0..26).filter(|i| all >> i & 1 == 1).map(|i| (b'A' + i) as char).filter(|d| unsafe {
            let (root, mut fs) = (w(&format!(r"{d}:\")), [0u16; 32]);
            GetDriveTypeW(root.as_ptr()) == DRIVE_FIXED
                && GetVolumeInformationW(root.as_ptr(), std::ptr::null_mut(), 0, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), fs.as_mut_ptr(), 32) != 0
                && text(fs.as_ptr()) == "NTFS"
        }).collect()
    }

    fn put(&mut self, folder: &str, exe: &str) -> Result<(), String> {
        let dir = program_files()?.join(folder);
        let data = part(exe).ok_or("this copy of SaveMem was built without WinRust's programs")?;
        let data = miniz_oxide::inflate::decompress_to_vec(data).map_err(|_| format!("{exe} in this copy of SaveMem is damaged"))?;
        fs::create_dir_all(&dir).and_then(|_| fs::write(dir.join(exe), data)).map_err(|e| format!("{}: {e}", dir.join(exe).display()))
    }

    fn add_task(&mut self, t: &Task) -> Result<(), String> {
        create_task(&t.name, &t.xml(&self.program_files()))
    }

    fn run_task(&mut self, name: &str) -> Result<(), String> {
        schtasks(&["/Run", "/TN", name])
    }

    fn search_answers(&mut self) -> bool {
        let (drive, start) = (system_drive(), Instant::now());
        while start.elapsed() < Duration::from_secs(180) {
            if start.elapsed() > Duration::from_secs(20) && ours("rs-search", "rs.exe").is_empty() {
                return false; // it ended, or Windows did not let it start
            }
            let (tx, rx) = mpsc::channel();
            thread::spawn(move || tx.send(ask(drive, "explorer.exe"))); // a pipe that never answers must not hold us
            if rx.recv_timeout(Duration::from_secs(10)).ok().flatten().is_some_and(|a| a.to_lowercase().contains("explorer.exe")) && !ours("rs-search", "rs.exe").is_empty() {
                return true;
            }
            sleep(Duration::from_millis(500));
        }
        false
    }
}
