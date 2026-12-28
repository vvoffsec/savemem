//! Example data, so that the window can be worked on without Windows. Nothing is turned off.
use crate::{Report, Swap, SwapState, View};
use savemem::{catalog, report::{self, Group, Item, Mem, When}};
use std::{sync::Mutex, thread::sleep, time::Duration};

static OFF: Mutex<Vec<String>> = Mutex::new(vec![]);

fn items() -> Vec<Item> {
    let m = |x: u64| x << 20;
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
    Ok(View {
        used: gb(9.4) - freed, total: gb(15.8), items: items().into_iter().filter(|i| !off.contains(&i.id)).collect(), off,
        programs: vec![("chrome.exe".into(), 24, 1890 << 20), ("Discord.exe".into(), 6, 384 << 20), ("msedge.exe".into(), 9, 212 << 20), ("explorer.exe".into(), 1, 121 << 20)],
    })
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
