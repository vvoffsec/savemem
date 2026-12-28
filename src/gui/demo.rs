//! Example data, so that the window can be worked on without Windows. Nothing is turned off.
use crate::{Report, Screen, Swap, SwapState, View};
use savemem::{breakdown::{Measured, breakdown}, catalog, report::{self, Group, Item, Mem, When}};
use std::{collections::HashMap, sync::Mutex, thread::sleep, time::Duration};

fn m(x: u64) -> u64 {
    x << 20
}

static OFF: Mutex<Vec<String>> = Mutex::new(vec![]);

fn items() -> Vec<Item> {
    let mut v: Vec<Item> = [("DiagTrack", 31), ("MapsBroker", 6), ("WSearch", 86), ("Spooler", 12)].iter()
        .filter_map(|(n, x)| catalog::SERVICES.iter().find(|s| s.name == *n).map(|s| report::service_item(s, Mem::Own(m(*x))))).collect();
    let procs = [("Widgets.exe", 148), ("msedge.exe", 212), ("Discord.exe", 384)].map(|(n, x)| report::Proc { pid: 1, name: n.into(), private: m(x), working: 0 });
    v.extend(catalog::SETTINGS.iter().map(|s| report::setting_item(s, &procs)));
    v.push(report::startup_item(&catalog::RUN_KEYS[0], "Discord", "Update.exe --processStart Discord.exe", &procs, 0));
    v.push(report::startup_item(&catalog::RUN_KEYS[0], "Spotify", "Spotify.exe", &procs, 0));
    v.sort_by_key(|i| (Group::ALL.iter().position(|g| *g == i.group), std::cmp::Reverse(i.mem.bytes())));
    v
}

pub fn look() -> Result<View, String> {
    sleep(Duration::from_millis(700)); // about as long as a real PC takes
    let off = OFF.lock().unwrap().clone();
    let freed: u64 = items().iter().filter(|i| off.contains(&i.id) && i.when == When::Now).map(|i| i.mem.bytes()).sum();
    let gb = |x: f64| (x * 1073741824.0) as u64;
    let used = gb(9.4) - freed;
    let procs: Vec<report::Proc> = [
        ("chrome.exe", 1890), ("llama-server.exe", 210), ("claude.exe", 640), ("claude.exe", 330), ("Discord.exe", 384), ("msedge.exe", 212), ("Widgets.exe", 148), ("explorer.exe", 121),
        ("SearchIndexer.exe", 86), ("svchost.exe", 410), ("MemCompression", 620),
    ].iter().enumerate().map(|(pid, (name, x))| report::Proc { pid: pid as u32, name: name.to_string(), private: m(*x), working: m(*x) }).chain((100..130).map(|pid| report::Proc { pid, name: format!("small-{pid}.exe"), private: m(9), working: m(9) })).collect();
    let measured = Measured { files: HashMap::from([(0, m(140)), (1, m(1710)), (2, m(60))]), common: m(190), pools: m(730), drivers: m(60), cache: m(120), tables: m(190), held: m(310), graphics: m(540), unsaved: m(70) };
    Ok(View {
        used, total: gb(15.8), items: items().into_iter().filter(|i| !off.contains(&i.id)).collect(), off, breakdown: breakdown(used, &procs, &measured),
    })
}

pub fn screen() -> Option<Screen> {
    None
}

pub fn helper(_: &[String]) -> Option<i32> {
    None
}

pub fn turn_off(ids: &[String]) -> Report {
    sleep(Duration::from_millis(1200));
    let mut r = Report::default();
    if ids.iter().any(|i| i == "Spooler") {
        r.problems.push("Couldn't turn off Printing. Windows refused the change.".into());
    }
    for i in items().into_iter().filter(|i| ids.contains(&i.id) && i.id != "Spooler") {
        r.restart |= i.when == When::Restart;
        if catalog::known_service(&i.id) {
            r.freed.insert(i.id.clone(), i.mem.bytes());
        }
        OFF.lock().unwrap().push(i.id);
    }
    r
}

pub fn turn_on(ids: &[String]) -> Report {
    OFF.lock().unwrap().retain(|i| !ids.contains(i));
    Report::default()
}

/// Examples for the "Lighter versions" tab, shown with `--swaps`. Nothing is behind them yet.
pub fn swaps() -> Vec<Swap> {
    let changes = "SaveMem saves the Windows settings first, so you can swap back at any time.";
    vec![
        Swap {
            id: "search".into(), title: "File search".into(), gains: "Finds files as you type, and uses less memory.".into(),
            loses: "You can't search by typing in Start any more.".into(), mem: "148 MB".into(), changes: changes.into(), ..Default::default()
        },
        Swap {
            id: "desktop".into(), title: "Taskbar, desktop and File Explorer".into(), gains: "A lighter desktop that looks much the same.".into(),
            loses: "Programs that change the taskbar or desktop stop working.".into(), mem: "366 MB".into(), changes: changes.into(),
            warning: "If this goes wrong, you can end up without a taskbar until you swap back.".into(), state: SwapState::Original, ..Default::default()
        },
    ]
}
