//! Turning the raw numbers into the report. No Windows calls here.
use crate::{catalog::{self, RunKey, Service, Setting}, engine::Change, journal::Val};
use std::{collections::HashMap, fmt::Write};

pub struct Proc { pub pid: u32, pub name: String, pub private: u64, pub working: u64 }
pub struct Svc { pub name: String, pub pid: u32 }
pub struct Totals { pub total: u64, pub available: u64, pub kernel: u64 }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mem {
    /// All of it goes when the item is off.
    Own(u64),
    /// The process also does something else.
    Shared(u64),
    NotRunning,
    Unknown,
}

impl Mem {
    pub fn bytes(self) -> u64 {
        match self { Mem::Own(b) | Mem::Shared(b) => b, _ => 0 }
    }
    pub fn show(self) -> String {
        match self {
            Mem::Own(b) => mb(b),
            Mem::Shared(b) => format!("up to {}", mb(b)),
            Mem::NotRunning => "Not running".into(),
            Mem::Unknown => "Not known".into(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum When { Now, SignIn, Restart }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Group { Easy, Depends, Startup }

impl Group {
    pub const ALL: [Group; 3] = [Group::Easy, Group::Depends, Group::Startup];
    pub fn title(self) -> &'static str {
        match self {
            Group::Easy => "Most people won't miss these",
            Group::Depends => "Depends on how you use your PC",
            Group::Startup => "Apps that open when you sign in",
        }
    }
    fn of(easy: bool) -> Group {
        if easy { Group::Easy } else { Group::Depends }
    }
}

#[derive(Clone, Debug)]
pub struct Item {
    pub id: String,
    pub title: String,
    pub loses: String,
    pub group: Group,
    pub mem: Mem,
    pub when: When,
    pub machine: bool,
    pub changes: Vec<Change>,
}

pub fn mb(b: u64) -> String {
    let m = b as f64 / 1048576.0;
    if m >= 1024.0 { format!("{:.1} GB", m / 1024.0) } else if m >= 9.95 { format!("{m:.0} MB") } else { format!("{m:.1} MB") }
}

/// Memory by program name, largest first: (name, processes, bytes).
pub fn by_name(procs: &[Proc]) -> Vec<(String, usize, u64)> {
    let mut m: HashMap<String, (String, usize, u64)> = HashMap::new();
    for p in procs {
        let e = m.entry(p.name.to_lowercase()).or_insert((p.name.clone(), 0, 0));
        e.1 += 1;
        e.2 += p.private;
    }
    let mut v: Vec<_> = m.into_values().collect();
    v.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
    v
}

fn named(procs: &[Proc], names: &[&str]) -> Mem {
    let v: Vec<u64> = procs.iter().filter(|p| names.iter().any(|n| n.eq_ignore_ascii_case(&p.name))).map(|p| p.private).collect();
    if v.is_empty() { Mem::NotRunning } else { Mem::Own(v.iter().sum()) }
}

pub fn service_mem(name: &str, svcs: &[Svc], procs: &[Proc]) -> Mem {
    let Some(s) = svcs.iter().find(|s| s.name.eq_ignore_ascii_case(name) && s.pid != 0) else { return Mem::NotRunning };
    let Some(p) = procs.iter().find(|p| p.pid == s.pid) else { return Mem::Unknown };
    if svcs.iter().filter(|o| o.pid == s.pid).count() > 1 { Mem::Shared(p.private) } else { Mem::Own(p.private) }
}

pub fn service_item(s: &Service, mem: Mem) -> Item {
    Item { id: s.name.into(), title: s.title.into(), loses: s.loses.into(), group: Group::of(s.easy), mem, when: When::Now, machine: true, changes: vec![Change::Service(s.name.into())] }
}

pub fn setting_item(s: &Setting, procs: &[Proc]) -> Item {
    Item {
        id: s.id.into(), title: s.title.into(), loses: s.loses.into(), group: Group::of(s.easy),
        mem: match named(procs, s.procs) {
            _ if s.procs.is_empty() => Mem::Unknown,
            Mem::Own(b) if s.id == "edge-background" => Mem::Shared(b), // Edge may be open right now
            m => m,
        },
        when: When::Restart,
        machine: true,
        changes: s.values.iter().map(|v| Change::Reg { key: v.key.into(), name: v.name.into(), to: Val::Dword(v.data) }).collect(),
    }
}

/// `now`: the Windows time that Task Manager keeps next to the "off" flag.
pub fn startup_item(k: &RunKey, name: &str, command: &str, procs: &[Proc], now: u64) -> Item {
    let mut off = vec![3u8, 0, 0, 0];
    off.extend(now.to_le_bytes());
    Item {
        id: format!("{}{name}", k.id),
        title: name.into(),
        loses: "It no longer opens by itself. You can still open it.".into(),
        group: Group::Startup,
        mem: program(command).map_or(Mem::Unknown, |p| named(procs, &[&p])),
        when: When::SignIn,
        machine: catalog::is_machine_key(k.approved),
        changes: vec![Change::Reg { key: k.approved.into(), name: name.into(), to: Val::Bin(off) }],
    }
}

/// The program a startup command runs. None when it is only a helper that starts something else.
pub fn program(command: &str) -> Option<String> {
    let c = command.trim();
    let lower = c.to_ascii_lowercase();
    // Discord and others: Update.exe --processStart Discord.exe
    if let Some(i) = lower.find("--processstart ") {
        let rest = c[i + 15..].trim();
        let name = rest.strip_prefix('"').map_or_else(|| rest.split(' ').next(), |r| r.split('"').next());
        return name.filter(|s| !s.is_empty()).map(str::to_string);
    }
    let path = match c.strip_prefix('"') {
        Some(r) => r.split('"').next()?,
        None => lower.find(".exe").map_or(c, |i| &c[..i + 4]),
    };
    let name = path.rsplit(['\\', '/']).next()?.trim();
    let helper = ["rundll32.exe", "cmd.exe", "powershell.exe", "pwsh.exe", "wscript.exe", "cscript.exe", "mshta.exe", "explorer.exe", "conhost.exe"];
    (!name.is_empty() && !helper.iter().any(|h| h.eq_ignore_ascii_case(name))).then(|| name.to_string())
}

pub fn render(t: &Totals, procs: &[Proc], items: &[Item], admin: bool) -> String {
    let mut s = String::new();
    let used = t.total.saturating_sub(t.available);
    let _ = writeln!(s, "MEMORY NOW\n  {} of {} in use ({}%)", mb(used), mb(t.total), used * 100 / t.total.max(1));
    let _ = writeln!(s, "  {} in {} running programs and services, {} in the Windows kernel\n", mb(procs.iter().map(|p| p.private).sum()), procs.len(), mb(t.kernel));
    let _ = writeln!(s, "BIGGEST PROGRAMS");
    for (n, c, b) in by_name(procs).into_iter().take(15) {
        let _ = writeln!(s, "  {:>8}  {n}{}", mb(b), if c > 1 { format!("  ({c} processes)") } else { String::new() });
    }
    let _ = writeln!(s, "\nYOU CAN TURN OFF");
    if items.is_empty() {
        let _ = writeln!(s, "  nothing on the list is on");
    }
    let mut group = None;
    for (i, it) in items.iter().enumerate() {
        if group != Some(it.group) {
            group = Some(it.group);
            let _ = writeln!(s, "\n  {}", it.group.title());
        }
        let _ = writeln!(s, "  {:>2}. {:<14} {}{}", i + 1, it.mem.show(), it.title, if it.machine && !admin { "  [administrator]" } else { "" });
        let _ = writeln!(s, "      {}", it.loses);
    }
    s
}

/// A snapshot is a plain text file: `used`, then one line per program.
pub fn snapshot(t: &Totals, procs: &[Proc]) -> String {
    let mut s = format!("savemem-snapshot 1\nused\t{}\n", t.total.saturating_sub(t.available));
    for (n, c, b) in by_name(procs) {
        let _ = writeln!(s, "{b}\t{c}\t{}", n.replace(char::is_control, "?"));
    }
    s
}

type Snapshot = (u64, HashMap<String, u64>);

fn parse(s: &str) -> Option<Snapshot> {
    let mut l = s.lines();
    if l.next()? != "savemem-snapshot 1" {
        return None;
    }
    let used = l.next()?.strip_prefix("used\t")?.parse().ok()?;
    let m = l.map(|l| { let mut f = l.splitn(3, '\t'); let b = f.next()?.parse().ok()?; f.next()?; Some((f.next()?.to_string(), b)) }).collect::<Option<_>>()?;
    Some((used, m))
}

pub fn compare(before: &str, after: &str) -> Result<String, String> {
    let (a, b) = (parse(before).ok_or("the first file is not a SaveMem snapshot")?, parse(after).ok_or("the second file is not a SaveMem snapshot")?);
    let d = |x: u64, y: u64| if y <= x { format!("-{}", mb(x - y)) } else { format!("+{}", mb(y - x)) };
    let mut s = format!("Memory in use: {} before, {} after ({})\n\nBIGGEST DIFFERENCES\n", mb(a.0), mb(b.0), d(a.0, b.0));
    let mut names: Vec<&String> = a.1.keys().chain(b.1.keys().filter(|k| !a.1.contains_key(*k))).collect();
    let get = |m: &HashMap<String, u64>, k: &str| m.get(k).copied().unwrap_or(0);
    names.sort_by_key(|k| (std::cmp::Reverse(get(&a.1, k).abs_diff(get(&b.1, k))), k.to_lowercase()));
    for n in names.into_iter().filter(|k| get(&a.1, k).abs_diff(get(&b.1, k)) >= 1 << 19).take(15) {
        let _ = writeln!(s, "  {:>9}  {n}", d(get(&a.1, n), get(&b.1, n)));
    }
    s += "\nOpen apps change these numbers. For a fair result, take both snapshots a few minutes after a restart with nothing opened.\n";
    Ok(s)
}

/// "1,3 5-7" as positions from 0. Err names the part that is wrong.
pub fn pick(s: &str, n: usize) -> Result<Vec<usize>, String> {
    let mut v = vec![];
    for p in s.split([',', ' ']).filter(|p| !p.is_empty()) {
        let (a, b) = p.split_once('-').unwrap_or((p, p));
        let r = |x: &str| x.parse::<usize>().ok().filter(|x| (1..=n).contains(x));
        match (r(a), r(b)) {
            (Some(a), Some(b)) if a <= b => v.extend(a - 1..b),
            _ => return Err(format!("\"{p}\" is not a number from the list")),
        }
    }
    v.sort();
    v.dedup();
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p(pid: u32, name: &str, m: u64) -> Proc { Proc { pid, name: name.into(), private: m << 20, working: 0 } }
    fn s(name: &str, pid: u32) -> Svc { Svc { name: name.into(), pid } }

    #[test]
    fn shared_service_processes_are_not_counted_as_savings() {
        let (sv, pr) = ([s("DiagTrack", 5), s("DPS", 6), s("BFE", 6), s("Gone", 7)], [p(5, "svchost.exe", 20), p(6, "svchost.exe", 30)]);
        assert_eq!(service_mem("diagtrack", &sv, &pr), Mem::Own(20 << 20));
        assert_eq!(service_mem("DPS", &sv, &pr), Mem::Shared(30 << 20));
        assert_eq!(service_mem("Fax", &sv, &pr), Mem::NotRunning);
        assert_eq!(service_mem("Gone", &sv, &pr), Mem::Unknown);
    }

    #[test]
    fn finds_the_program_in_a_startup_command() {
        for (c, want) in [
            (r#""C:\Program Files\A B\app.exe" --min"#, Some("app.exe")), (r"C:\Program Files\A B\App.EXE /tray", Some("App.EXE")),
            (r#""C:\U\Discord\Update.exe" --processStart Discord.exe"#, Some("Discord.exe")), (r#"Update.exe --processStart "My App.exe""#, Some("My App.exe")),
            (r"rundll32.exe x.dll,Run", None), ("", None), (r"%windir%\system32\É.exe", Some("É.exe")),
        ] {
            assert_eq!(program(c).as_deref(), want, "{c}");
        }
    }

    #[test]
    fn picks_numbers() {
        assert_eq!(pick("1,3 5-7, 3", 8).unwrap(), [0, 2, 4, 5, 6]);
        for bad in ["0", "9", "x", "3-1", "-", "1-99"] { assert!(pick(bad, 8).is_err(), "{bad}"); }
    }

    #[test]
    fn compares_snapshots() {
        let t = |a| Totals { total: 8 << 30, available: a, kernel: 0 };
        let a = snapshot(&t(4 << 30), &[p(1, "a.exe", 100), p(2, "A.exe", 50), p(3, "b.exe", 10)]);
        let b = snapshot(&t(5 << 30), &[p(1, "a.exe", 20), p(4, "c.exe", 5)]);
        let r = compare(&a, &b).unwrap();
        assert!(r.contains("4.0 GB before, 3.0 GB after (-1.0 GB)"), "{r}");
        assert!(r.contains("-130 MB  a.exe") && r.contains("+5.0 MB  c.exe") && r.contains("-10 MB  b.exe"), "{r}");
        assert!(compare("x", &b).is_err());
    }

    #[test]
    fn startup_flag_matches_task_manager() {
        let i = startup_item(&catalog::RUN_KEYS[0], "X", "x.exe", &[], 0x0102030405060708);
        let Change::Reg { to: Val::Bin(b), .. } = &i.changes[0] else { panic!() };
        assert_eq!(b, &[3, 0, 0, 0, 8, 7, 6, 5, 4, 3, 2, 1]);
        assert!(!i.machine && crate::engine::startup_is_off(b) && !crate::engine::startup_is_off(&[2, 0]) && !crate::engine::startup_is_off(&[6]));
    }
}
