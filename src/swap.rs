//! Swaps: WinRust's programs in place of a part of Windows, and back. The Windows files stay where they are.
//! The folder, task and registry names are WinRust's, because its programs look for each other there.
use crate::{engine::{self, Change, Sys, old_of}, journal::{self, Entry, Old, Val}, report::When};
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind { Search, Desktop }

pub struct Swap {
    pub kind: Kind,
    pub id: &'static str,
    pub title: &'static str,
    pub experimental: bool,
    pub gains: &'static str,
    pub loses: &'static str,
    /// What to know before the swap; empty if there is nothing.
    pub warning: &'static str,
    pub when: When,
    /// (folder under Program Files, program)
    pub files: &'static [(&'static str, &'static str)],
    /// The Windows programs it stands in for.
    pub windows: &'static [&'static str],
}

pub const SWAPS: &[Swap] = &[
    Swap {
        kind: Kind::Search,
        id: "swap-search",
        title: "File search",
        experimental: false,
        gains: "Finds files by name on all your drives as you type. Press Alt+Space to open it.",
        loses: "Search in Start and on the taskbar stops working. Searching inside files and mail gets slower or finds less.",
        warning: "",
        when: When::Now,
        files: &[("rs-search", "rs.exe"), ("rs-search", "rs-launcher.exe")],
        windows: &["SearchIndexer.exe", "SearchHost.exe", "SearchApp.exe", "SearchProtocolHost.exe", "SearchFilterHost.exe"],
    },
    Swap {
        kind: Kind::Desktop,
        id: "swap-desktop",
        title: "Taskbar, desktop and File Explorer",
        experimental: true,
        gains: "A lighter taskbar, Start menu, desktop and file manager take over at each sign-in.",
        loses: "Add-ons for the Windows taskbar or desktop stop working, such as Fences and StartAllBack. Some Windows features may look different or be missing.",
        warning: "This is experimental: it was only tested on a clean Windows 11, not with games, several screens or sleep. If the taskbar doesn't come up, sign out and in again. If that doesn't help, press Ctrl+Shift+Esc, choose Run new task, open SaveMem and swap back.",
        when: When::SignIn,
        files: &[("topbar", "topbar.exe"), ("topbar", "reshell.exe"), ("rust-explorer", "rust-explorer.exe"), ("rust-explorer", "rs-shell.exe")],
        windows: &["explorer.exe"],
    },
];

pub fn find(id: &str) -> Option<&'static Swap> {
    SWAPS.iter().find(|s| s.id.eq_ignore_ascii_case(id))
}

/// Folders of an installed WinRust. Its own installer keeps its own records, so the two must not mix.
pub const WINRUST_FOLDERS: &[&str] = &["WinRust", "rs-search", "topbar", "rust-explorer"];

const IFEO: &str = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options";
const SEARCH_WINDOWS: &[&str] = &["SearchHost.exe", "SearchApp.exe", "SearchUI.exe"];
const WINLOGON: &str = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon";
const SHELL_SWITCH: &str = r"Software\rs-shell";
const FOLDER_KINDS: &[&str] = &["Directory", "Folder", "Drive"];

fn folder_verb(kind: &str) -> String {
    format!(r"Software\Classes\{kind}\shell\open")
}

/// The search window of Start and the taskbar, by Windows build.
pub fn search_window(build: u32) -> &'static str {
    match build { ..19041 => "SearchUI.exe", 19041..22000 => "SearchApp.exe", _ => "SearchHost.exe" }
}

pub fn valid_sid(s: &str) -> bool {
    s.len() < 190 && s.strip_prefix("S-1-").is_some_and(|r| r.split('-').count() >= 2 && r.split('-').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())))
}

/// The part of `HKU\<sid>\...` after the SID.
fn of_user(key: &str) -> Option<&str> {
    let (sid, rest) = key.strip_prefix(r"HKU\")?.split_once('\\')?;
    valid_sid(sid).then_some(rest)
}

/// Keys that a swap may make, so the only ones that undo may delete.
pub fn known_key(key: &str) -> bool {
    match of_user(key) {
        Some(k) => k == SHELL_SWITCH || FOLDER_KINDS.iter().any(|f| k == folder_verb(f)),
        None => SEARCH_WINDOWS.iter().any(|e| key == format!(r"{IFEO}\{e}")),
    }
}

/// Values that a swap may change besides those in the keys it makes.
pub fn known_value(key: &str, name: &str) -> bool {
    match name {
        "AutoRestartShell" => key == WINLOGON,
        "Debugger" => known_key(key) && of_user(key).is_none(),
        _ => false,
    }
}

/// A scheduled task. The desktop's programs run with the user's normal rights.
#[derive(Clone, Debug, PartialEq)]
pub struct Task {
    pub name: String,
    pub exe: (&'static str, &'static str),
    pub args: String,
    /// At this user's sign-in; None = as SYSTEM when Windows starts.
    pub user: Option<String>,
}

impl Task {
    pub fn xml(&self, program_files: &str) -> String {
        self.xml_for(&format!(r"{program_files}\{}\{}", self.exe.0, self.exe.1))
    }

    pub(crate) fn xml_for(&self, path: &str) -> String {
        let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
        let (trigger, who) = match &self.user {
            Some(u) => (format!("<LogonTrigger><UserId>{u}</UserId></LogonTrigger>"), format!("<UserId>{u}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel>")),
            None => ("<BootTrigger/>".into(), "<UserId>S-1-5-18</UserId><RunLevel>HighestAvailable</RunLevel>".into()),
        };
        let args = if self.args.is_empty() { String::new() } else { format!("<Arguments>{}</Arguments>", esc(&self.args)) };
        // priority 4: the default (7) also slows the disk access of everything the program starts
        format!(
            r#"<?xml version="1.0" encoding="UTF-16"?><Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task"><RegistrationInfo><Description>Made by SaveMem. Swap the part back in SaveMem to remove it.</Description></RegistrationInfo><Triggers>{trigger}</Triggers><Principals><Principal id="Author">{who}</Principal></Principals><Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><RestartOnFailure><Interval>PT1M</Interval><Count>3</Count></RestartOnFailure><ExecutionTimeLimit>PT0S</ExecutionTimeLimit><Priority>4</Priority></Settings><Actions Context="Author"><Exec><Command>{}</Command>{args}</Exec></Actions></Task>"#,
            esc(path)
        )
    }
}

pub fn tasks(kind: Kind, sid: &str, drives: &[char]) -> Vec<Task> {
    let user = |name: &str, exe, args: &str| Task { name: name.into(), exe, args: args.into(), user: Some(sid.into()) };
    match kind {
        Kind::Search => drives.iter().map(|d| Task { name: format!("rs-search-{d}"), exe: ("rs-search", "rs.exe"), args: format!("-d {d} --serve --allow {sid}"), user: None })
            .chain([user("rs-launcher", ("rs-search", "rs-launcher.exe"), "")]).collect(),
        Kind::Desktop => vec![
            user("topbar", ("topbar", "topbar.exe"), ""),
            user("reshell", ("topbar", "reshell.exe"), ""),
            user("rs-overlay", ("rust-explorer", "rs-shell.exe"), "--overlay"),
        ],
    }
}

/// Every task name that a swap can have made.
pub fn task_names(kind: Kind) -> Vec<String> {
    let all: Vec<char> = ('A'..='Z').collect();
    tasks(kind, "", &all).into_iter().map(|t| t.name).collect()
}

/// What a swap needs besides services and the registry.
pub trait Parts: Sys {
    /// Err = why this PC can't have the swap now. Ok = the SID of the signed-in user.
    fn ready(&self, s: &Swap) -> Result<String, String>;
    fn build(&self) -> u32;
    fn program_files(&self) -> String;
    /// Local NTFS drives.
    fn drives(&self) -> Vec<char>;
    /// Whether there is anything already that WinRust's programs save for the user.
    fn has_data(&self, sid: &str) -> bool;
    fn put(&mut self, folder: &str, exe: &str) -> Result<(), String>;
    fn add_task(&mut self, t: &Task) -> Result<(), String>;
    fn run_task(&mut self, name: &str) -> Result<(), String>;
    /// Waits until the new search finds a file that every PC has.
    fn search_answers(&mut self) -> bool;
}

fn changes(kind: Kind, sys: &dyn Parts, sid: &str) -> Vec<Change> {
    let text = |key: &str, name: &str, to: String| Change::Reg { key: key.into(), name: name.into(), to: Val::Text(to) };
    let pf = sys.program_files();
    match kind {
        Kind::Search => {
            let key = format!(r"{IFEO}\{}", search_window(sys.build()));
            let mut v = vec![];
            if sys.service("WSearch").is_some() {
                v.push(Change::Service("WSearch".into()));
            }
            if !sys.has_key(&key) {
                v.push(Change::NewKey(key.clone()));
            }
            // rs-launcher closes the search window while this exact value is there
            v.push(text(&key, "Debugger", "cmd.exe /c exit".into()));
            v
        }
        Kind::Desktop => {
            let switch = format!(r"HKU\{sid}\{SHELL_SWITCH}");
            // Windows must not bring its own taskbar back each time rs-shell ends it
            let mut v = vec![
                Change::Reg { key: WINLOGON.into(), name: "AutoRestartShell".into(), to: Val::Dword(0) },
                Change::NewKey(switch.clone()),
                Change::Reg { key: switch, name: "ReplaceExplorer".into(), to: Val::Dword(1) },
            ];
            for kind in FOLDER_KINDS {
                let key = format!(r"HKU\{sid}\{}", folder_verb(kind));
                if sys.has_key(&key) {
                    continue; // another file manager opens these: it stays
                }
                v.push(Change::NewKey(key.clone()));
                let command = format!(r"{key}\command");
                v.push(text(&command, "", format!("\"{pf}\\rust-explorer\\rust-explorer.exe\" \"%1\"")));
                v.push(text(&command, "DelegateExecute", String::new())); // else Windows ignores the command
            }
            v
        }
    }
}

/// Does the whole swap or nothing: if a step fails, everything goes back.
pub fn swap_in(sys: &mut dyn Parts, undo: &Path, s: &Swap) -> Result<(), String> {
    let before = journal::load(undo)?;
    if before.iter().any(|e| matches!(&e.old, Old::Swap { name, .. } if name == s.id)) {
        return Err("this part is swapped already".into());
    }
    let sid = sys.ready(s)?;
    let changes = changes(s.kind, sys, &sid);
    // what the other swap has saved since then doesn't count
    let fresh = before.iter().find_map(|e| match e.old { Old::Swap { fresh, .. } => Some(fresh), _ => None }).unwrap_or_else(|| !sys.has_data(&sid));
    let mut after = before.clone();
    // first in the file, so the last to be undone: Windows' own part is back before SaveMem's goes
    after.push(Entry { id: s.id.into(), old: Old::Swap { name: s.id.into(), sid: sid.clone(), fresh } });
    let mut new_keys: Vec<&str> = vec![];
    for c in &changes {
        match c {
            Change::NewKey(k) => new_keys.push(k),
            Change::Reg { key, .. } if new_keys.iter().any(|k| key.starts_with(k)) => continue, // goes with its key
            _ => {}
        }
        let old = old_of(sys, c)?;
        if !after.iter().any(|e| e.same_target(&old)) {
            after.push(Entry { id: s.id.into(), old });
        }
    }
    journal::save(undo, &after)?;
    let done = steps(sys, s, &sid, &changes);
    let Err(e) = done else { return Ok(()) };
    Err(match engine::undo(sys, undo, &[s.id.into()]) {
        Ok(v) if v.iter().all(|u| u.result.is_ok()) => format!("{e}. Everything was put back"),
        Ok(v) => format!("{e}. Not everything could be put back: {}. Try to swap it back again", v.iter().filter_map(|u| u.result.clone().err()).collect::<Vec<_>>().join("; ")),
        Err(u) => format!("{e}. It could not be put back: {u}"),
    })
}

fn steps(sys: &mut dyn Parts, s: &Swap, sid: &str, changes: &[Change]) -> Result<(), String> {
    for (folder, exe) in s.files {
        sys.put(folder, exe)?;
    }
    let tasks = tasks(s.kind, sid, &sys.drives());
    for t in &tasks {
        sys.add_task(t)?;
    }
    if s.kind == Kind::Search {
        // the Windows search goes off only once the new one has proved that it works
        for t in tasks.iter().filter(|t| t.user.is_none()) {
            sys.run_task(&t.name)?;
        }
        if !sys.search_answers() {
            return Err("the new search did not start".into());
        }
    }
    for c in changes {
        engine::apply(sys, c)?;
    }
    if s.kind == Kind::Search {
        sys.run_task("rs-launcher")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::{BTreeMap, BTreeSet}, path::PathBuf};

    const SID: &str = "S-1-5-21-1-2-3-1001";

    /// A PC whose changing calls can be made to fail one after the other.
    #[derive(Default, Clone, PartialEq, Debug)]
    struct Pc { svc: BTreeMap<String, (String, bool)>, reg: BTreeMap<(String, String), Val>, keys: BTreeSet<String>, files: BTreeSet<String>, tasks: BTreeSet<String>, running: BTreeSet<String>, winrust: bool, deaf: bool, data: bool }
    #[derive(Clone)]
    struct Test { pc: Pc, calls: usize, fail_at: usize }

    impl Test {
        fn new() -> Test {
            let mut pc = Pc::default();
            pc.svc.insert("WSearch".into(), ("delayed-auto".into(), true));
            pc.reg.insert((WINLOGON.into(), "AutoRestartShell".into()), Val::Dword(1));
            Test { pc, calls: 0, fail_at: usize::MAX }
        }
        fn call(&mut self) -> Result<(), String> {
            self.calls += 1;
            if self.calls == self.fail_at { Err("access denied".into()) } else { Ok(()) }
        }
    }

    impl Sys for Test {
        fn service(&self, n: &str) -> Option<(String, bool)> { self.pc.svc.get(n).cloned() }
        fn set_start(&mut self, n: &str, s: &str) -> Result<(), String> { self.call()?; self.pc.svc.get_mut(n).unwrap().0 = s.into(); Ok(()) }
        fn stop(&mut self, n: &str) -> bool { self.pc.svc.get_mut(n).unwrap().1 = false; true }
        fn start(&mut self, n: &str) -> bool { self.pc.svc.get_mut(n).unwrap().1 = true; true }
        fn read(&self, k: &str, n: &str) -> Val { self.pc.reg.get(&(k.into(), n.into())).cloned().unwrap_or(Val::Missing) }
        fn write(&mut self, k: &str, n: &str, v: &Val) -> Result<(), String> {
            self.call()?;
            if *v == Val::Missing { self.pc.reg.remove(&(k.into(), n.into())); } else { self.pc.reg.insert((k.into(), n.into()), v.clone()); }
            Ok(())
        }
        fn has_key(&self, k: &str) -> bool { self.pc.keys.contains(k) || self.pc.reg.keys().any(|(x, _)| x.starts_with(k)) }
        fn delete_key(&mut self, k: &str) -> Result<(), String> { self.call()?; self.pc.reg.retain(|(x, _), _| !x.starts_with(k)); Ok(()) }
        fn swap_out(&mut self, name: &str, sid: &str, clean: bool) -> Result<(), String> {
            self.call()?;
            assert_eq!(sid, SID);
            self.pc.data &= !clean;
            let s = find(name).unwrap();
            for t in task_names(s.kind) { self.pc.tasks.remove(&t); self.pc.running.remove(&t); }
            for (f, e) in s.files { self.pc.files.remove(&format!(r"{f}\{e}")); }
            Ok(())
        }
    }
    impl Parts for Test {
        fn ready(&self, _: &Swap) -> Result<String, String> { if self.pc.winrust { Err("WinRust is installed".into()) } else { Ok(SID.into()) } }
        fn build(&self) -> u32 { 26200 }
        fn program_files(&self) -> String { r"C:\Program Files".into() }
        fn drives(&self) -> Vec<char> { vec!['C', 'D'] }
        fn has_data(&self, _: &str) -> bool { self.pc.data }
        fn put(&mut self, f: &str, e: &str) -> Result<(), String> { self.call()?; self.pc.files.insert(format!(r"{f}\{e}")); Ok(()) }
        fn add_task(&mut self, t: &Task) -> Result<(), String> { self.call()?; self.pc.tasks.insert(t.name.clone()); Ok(()) }
        fn run_task(&mut self, n: &str) -> Result<(), String> { self.call()?; self.pc.running.insert(n.into()); Ok(()) }
        fn search_answers(&mut self) -> bool {
            assert!(self.pc.svc["WSearch"].1 || self.pc.svc["WSearch"].0 == "disabled", "Windows Search stays on until the new one works");
            !self.pc.deaf
        }
    }

    fn file(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("savemem-swap-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d.join("undo.txt")
    }

    #[test]
    fn each_swap_goes_in_and_comes_back_out() {
        for s in SWAPS {
            let (p, mut t) = (file(s.id), Test::new());
            let start = t.pc.clone();
            swap_in(&mut t, &p, s).unwrap();
            assert_eq!(t.pc.files.len(), s.files.len());
            match s.kind {
                Kind::Search => {
                    assert_eq!(t.pc.svc["WSearch"], ("disabled".into(), false));
                    assert_eq!(t.pc.running.iter().collect::<Vec<_>>(), ["rs-launcher", "rs-search-C", "rs-search-D"]);
                    assert_eq!(t.read(&format!(r"{IFEO}\SearchHost.exe"), "Debugger"), Val::Text("cmd.exe /c exit".into()));
                }
                Kind::Desktop => {
                    assert!(t.pc.running.is_empty(), "the desktop waits for the next sign-in");
                    assert_eq!(t.read(WINLOGON, "AutoRestartShell"), Val::Dword(0));
                    assert_eq!(t.read(&format!(r"HKU\{SID}\Software\Classes\Folder\shell\open\command"), "DelegateExecute"), Val::Text(String::new()));
                }
            }
            assert!(swap_in(&mut t, &p, s).unwrap_err().contains("already"));
            assert!(engine::undo(&mut t, &p, &[s.id.into()]).unwrap()[0].result.is_ok());
            assert_eq!(t.pc, start);
            assert!(!p.exists());
        }
    }

    /// Whatever step fails, the PC is as before.
    #[test]
    fn a_failure_at_any_step_puts_everything_back() {
        for s in SWAPS {
            let mut whole = Test::new();
            swap_in(&mut whole, &file("count"), s).unwrap();
            assert!(whole.calls > 6);
            for n in 1..=whole.calls {
                let (p, mut t) = (file("step"), Test::new());
                t.fail_at = n;
                let start = t.pc.clone();
                let e = swap_in(&mut t, &p, s).unwrap_err();
                assert!(e.ends_with("Everything was put back"), "{} step {n}: {e}", s.id);
                assert_eq!(t.pc, start, "{} step {n}", s.id);
                assert!(!p.exists());
            }
        }
    }

    #[test]
    fn a_failed_swap_back_can_be_tried_again() {
        for s in SWAPS {
            let mut whole = Test::new();
            let p = file("again");
            swap_in(&mut whole, &p, s).unwrap();
            let done = whole.calls;
            let (text, swapped) = (std::fs::read_to_string(&p).unwrap(), whole.clone());
            engine::undo(&mut whole, &p, &[]).unwrap();
            for n in done + 1..=whole.calls {
                std::fs::write(&p, &text).unwrap();
                let mut t = swapped.clone();
                t.fail_at = n;
                assert!(engine::undo(&mut t, &p, &[]).unwrap()[0].result.is_err());
                assert!(engine::undo(&mut t, &p, &[]).unwrap()[0].result.is_ok());
                assert_eq!(t.pc, Test::new().pc);
                assert!(!p.exists());
            }
        }
    }

    #[test]
    fn windows_search_stays_when_the_new_one_does_not_answer() {
        let (p, mut t) = (file("deaf"), Test::new());
        t.pc.deaf = true;
        let start = t.pc.clone();
        assert!(swap_in(&mut t, &p, &SWAPS[0]).unwrap_err().contains("did not start"));
        assert_eq!(t.pc, start);
    }

    #[test]
    fn an_installed_winrust_and_other_programs_are_left_alone() {
        let (p, mut t) = (file("winrust"), Test::new());
        t.pc.winrust = true;
        assert!(swap_in(&mut t, &p, &SWAPS[1]).is_err());
        assert_eq!((t.calls, p.exists()), (0, false));

        let (p, mut t) = (file("others"), Test::new());
        let verb = format!(r"HKU\{SID}\Software\Classes\Directory\shell\open\command");
        t.pc.reg.insert((verb.clone(), String::new()), Val::Other); // another file manager
        let start = t.pc.clone();
        swap_in(&mut t, &p, &SWAPS[1]).unwrap();
        assert_eq!(t.read(&verb, ""), Val::Other);
        engine::undo(&mut t, &p, &[]).unwrap();
        assert_eq!(t.pc, start);

        let mut t = Test::new();
        t.pc.reg.insert((format!(r"{IFEO}\SearchHost.exe"), "Debugger".into()), Val::Other);
        let start = t.pc.clone();
        assert!(swap_in(&mut t, &file("ifeo"), &SWAPS[0]).is_err());
        assert_eq!((t.pc, t.calls), (start, 0));
    }

    /// Search that SaveMem had turned off before stays off after a swap and back.
    #[test]
    fn a_search_that_was_off_before_stays_off() {
        let (p, mut t) = (file("off"), Test::new());
        engine::turn_off(&mut t, &p, "WSearch", &[Change::Service("WSearch".into())]).unwrap();
        swap_in(&mut t, &p, &SWAPS[0]).unwrap();
        engine::undo(&mut t, &p, &["swap-search".into()]).unwrap();
        assert_eq!(t.pc.svc["WSearch"], ("disabled".into(), false));
        engine::undo(&mut t, &p, &[]).unwrap();
        assert_eq!(t.pc, Test::new().pc);
    }

    #[test]
    fn only_what_a_swap_makes_can_be_undone() {
        for ok in [r"HKU\S-1-5-21-1-2-3-1001\Software\rs-shell", r"HKU\S-1-12-1-5-6-7-8\Software\Classes\Drive\shell\open"] { assert!(known_key(ok), "{ok}"); }
        for bad in [r"HKU\S-1-5-21-1-2-3-1001\Software", r"HKU\x\Software\rs-shell", r"HKLM\SOFTWARE", IFEO, r"HKU\S-1-5-21-1-2-3-1001\Software\Classes\Drive\shell"] { assert!(!known_key(bad), "{bad}"); }
        assert!(known_key(&format!(r"{IFEO}\SearchHost.exe")) && !known_key(&format!(r"{IFEO}\MsMpEng.exe")));
        assert!(!known_value(WINLOGON, "Shell") && !known_value(&format!(r"{IFEO}\taskmgr.exe"), "Debugger"));
        for (sid, ok) in [("S-1-5-18", true), (SID, true), ("S-1-5", false), ("S-1-5-21-1\"", false), ("", false), ("S-1-5--1", false)] { assert_eq!(valid_sid(sid), ok, "{sid}"); }
        let p = file("planted");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        for l in ["nokey\tx\tHKLM\\SOFTWARE\t-\t-", "swap\tx\tother\tS-1-5-18\t-", "swap\tx\tswap-search\tme\t-", "reg\tx\tHKLM\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Winlogon\tShell\tmissing"] {
            std::fs::write(&p, l).unwrap();
            assert!(journal::load(&p).is_err(), "{l}");
        }
    }

    /// Undo deletes what WinRust's programs saved, but not what was there before, and not while the other swap still uses it.
    #[test]
    fn saved_settings_go_with_the_last_swap() {
        let ids = |s: &Swap| [s.id.to_string()];
        for (first, second) in [(0, 1), (1, 0)] {
            for (out, then) in [(first, second), (second, first)] {
                let (p, mut t) = (file("data"), Test::new());
                swap_in(&mut t, &p, &SWAPS[first]).unwrap();
                t.pc.data = true; // the programs run
                swap_in(&mut t, &p, &SWAPS[second]).unwrap();
                engine::undo(&mut t, &p, &ids(&SWAPS[out])).unwrap();
                assert!(t.pc.data);
                engine::undo(&mut t, &p, &ids(&SWAPS[then])).unwrap();
                assert_eq!(t.pc, Test::new().pc);
            }
            let (p, mut t) = (file("data-all"), Test::new());
            swap_in(&mut t, &p, &SWAPS[first]).unwrap();
            t.pc.data = true;
            swap_in(&mut t, &p, &SWAPS[second]).unwrap();
            engine::undo(&mut t, &p, &[]).unwrap();
            assert_eq!(t.pc, Test::new().pc);
        }
        let (p, mut t) = (file("data-before"), Test::new());
        t.pc.data = true;
        swap_in(&mut t, &p, &SWAPS[1]).unwrap();
        engine::undo(&mut t, &p, &[]).unwrap();
        assert!(t.pc.data);
    }

    #[test]
    fn tasks_run_with_the_rights_they_need() {
        let t = tasks(Kind::Search, SID, &['C']);
        let x = t[0].xml(r"C:\Program Files");
        assert!(x.contains("<BootTrigger/>") && x.contains("<UserId>S-1-5-18</UserId>") && x.contains(&format!("<Arguments>-d C --serve --allow {SID}</Arguments>")));
        assert!(x.contains(r"<Command>C:\Program Files\rs-search\rs.exe</Command>"));
        for t in tasks(Kind::Desktop, SID, &[]).iter().chain(&t[1..]) {
            let x = t.xml(r"C:\Program Files");
            assert!(x.contains("LeastPrivilege") && !x.contains("HighestAvailable") && x.contains(SID), "{x}");
        }
        assert!(task_names(Kind::Search).contains(&"rs-search-Z".to_string()));
    }
}
