//! Looking, turning off and turning back on, on the real PC.
use crate::{catalog, engine::{self, Off, Sys, Undone}, journal::{self, Val}, report::{self, Group, Item, Mem, Proc, When}, swap::{self, Kind, SWAPS, Swap}, win::{self, Windows}, win_swap};
use std::{thread::sleep, time::{Duration, SystemTime}};

pub struct Scan { pub totals: report::Totals, pub procs: Vec<Proc>, pub items: Vec<Item>, pub admin: bool }

pub fn processes() -> Result<Vec<Proc>, String> {
    let mut p = win::processes()?;
    if p.iter().all(|p| p.private == 0) {
        p.iter_mut().for_each(|p| p.private = p.working); // Wine does not fill in the private part
    }
    Ok(p)
}

/// Everything that is on now and can be turned off: by group, then largest first.
pub fn scan() -> Result<Scan, String> {
    let (totals, procs, svcs) = (win::totals(), processes()?, win::services()?);
    let mut items = vec![];
    for s in catalog::SERVICES {
        let Some((start, running)) = Windows.service(s.name) else { continue };
        // one that waits to be asked and does not run uses nothing; a disabled one stops by itself at the next restart
        if start != "disabled" && (running || start.contains("auto")) {
            items.push(report::service_item(s, report::service_mem(s.name, &svcs, &procs)));
        }
    }
    for s in catalog::SETTINGS {
        let on = s.values.iter().any(|v| !matches!(Windows.read(v.key, v.name), Val::Dword(d) if d == v.data));
        let item = report::setting_item(s, &procs);
        if on && item.mem != Mem::NotRunning {
            items.push(item);
        }
    }
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64 / 100 + 116_444_736_000_000_000);
    for k in catalog::RUN_KEYS {
        for (name, command) in win::strings(k.run) {
            let off = matches!(Windows.read(k.approved, &name), Val::Bin(b) if engine::startup_is_off(&b));
            if !off && !name.is_empty() && !catalog::KEEP_STARTUP.iter().any(|x| x.eq_ignore_ascii_case(&name)) {
                items.push(report::startup_item(k, &name, &command, &procs, now));
            }
        }
    }
    items.sort_by_key(|i| (Group::ALL.iter().position(|g| *g == i.group), std::cmp::Reverse(i.mem.bytes())));
    Ok(Scan { totals, procs, items, admin: win::is_admin() })
}

pub struct Outcome {
    pub id: String,
    pub title: String,
    pub result: Result<Off, String>,
    /// Measured, for services that stopped.
    pub freed: Option<u64>,
}

/// Machine-wide items need administrator rights; without them they fail and change nothing.
pub fn turn_off(items: &[&Item]) -> Vec<Outcome> {
    let size = |pid: u32| processes().ok().and_then(|p| p.into_iter().find(|p| p.pid == pid)).map_or(0, |p| p.private);
    items.iter().map(|i| {
        let pid = if i.when == When::Now { win::service_pid(&i.id) } else { 0 };
        let before = if pid != 0 { size(pid) } else { 0 };
        let result = if i.machine && !win::is_admin() {
            Err("needs administrator rights".into())
        } else {
            win::undo_file(i.machine).and_then(|f| win::lock(&f).and_then(|_lock| engine::turn_off(&mut Windows, &f, &i.id, &i.changes)))
        };
        let freed = (pid != 0 && result == Ok(Off::Done)).then(|| {
            sleep(Duration::from_millis(500)); // the process ends just after its service
            before.saturating_sub(size(pid))
        });
        Outcome { id: i.id.clone(), title: i.title.clone(), result, freed }
    }).collect()
}

/// What SaveMem has turned off: (name, machine-wide).
pub fn turned_off() -> Result<Vec<(String, bool)>, String> {
    let mut ids: Vec<(String, bool)> = vec![];
    for machine in [true, false] {
        for e in journal::load(&win::undo_file(machine)?)? {
            if !ids.iter().any(|i| i.0 == e.id) {
                ids.push((e.id, machine));
            }
        }
    }
    Ok(ids)
}

/// Turns items back on; all of them when `ids` is empty. Only the kind asked for: machine-wide, or the user's own.
pub fn turn_on(ids: &[String], machine: bool) -> Result<Vec<Undone>, String> {
    let file = win::undo_file(machine)?;
    let _lock = win::lock(&file)?;
    engine::undo(&mut Windows, &file, ids)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SwapState {
    /// Windows' own part is in use.
    Windows,
    /// WinRust's part is in use.
    Swapped,
    /// The desktop is swapped, but Windows' own still runs: it changes at the next sign-in, or WinRust's did not start.
    Waiting,
    /// The search is swapped, but it does not run.
    Stopped,
}

pub struct SwapView {
    pub swap: &'static Swap,
    pub state: SwapState,
    /// Memory now of Windows' own programs for this part, and of WinRust's.
    pub windows: u64,
    pub winrust: u64,
}

/// The swaps that this copy of SaveMem has the programs for. None if it was built without them.
pub fn swaps() -> Result<Vec<SwapView>, String> {
    let (procs, off) = (processes()?, turned_off()?);
    // one that is swapped in can be swapped back by any copy of SaveMem
    let offered = |s: &&swap::Swap| win_swap::included(s) || off.iter().any(|o| o.0 == s.id);
    Ok(SWAPS.iter().filter(offered).map(|s| {
        let running: Vec<Vec<u32>> = s.files.iter().map(|(f, e)| win_swap::ours(f, e)).collect();
        // every program of the desktop but the file manager shows at once whether it took over
        let up = !running[0].is_empty();
        SwapView {
            swap: s,
            state: match (off.iter().any(|o| o.0 == s.id), up, s.kind) {
                (false, ..) => SwapState::Windows,
                (true, true, _) => SwapState::Swapped,
                (true, false, Kind::Desktop) => SwapState::Waiting,
                (true, false, Kind::Search) => SwapState::Stopped,
            },
            windows: procs.iter().filter(|p| s.windows.iter().any(|w| w.eq_ignore_ascii_case(&p.name))).map(|p| p.private).sum(),
            winrust: procs.iter().filter(|p| running.iter().flatten().any(|r| *r == p.pid)).map(|p| p.private).sum(),
        }
    }).collect())
}

/// Puts WinRust's part in place of Windows' own. Needs administrator rights, and up to three minutes for the search.
/// `turn_on(&[id], true)` swaps back.
pub fn swap_in(id: &str) -> Result<(), String> {
    let s = swap::find(id).ok_or("SaveMem does not know this part")?;
    let file = win::undo_file(true)?;
    let _lock = win::lock(&file)?;
    swap::swap_in(&mut Windows, &file, s)
}
