//! The SaveMem window. The look is in `ui/app.slint`.
#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(windows)]
#[path = "gui/windows.rs"]
mod backend;
#[cfg(not(windows))]
#[path = "gui/demo.rs"]
mod backend; // example data, to work on the look without Windows

use savemem::{catalog, report::{Item, Mem, When, mb}};
use slint::{ComponentHandle, Model, ModelRc, VecModel};
use std::{cell::RefCell, collections::{HashMap, HashSet}, rc::Rc};

slint::include_modules!();

/// What the PC looks like now.
pub struct View {
    pub used: u64,
    pub total: u64,
    pub items: Vec<Item>,
    /// Names of what SaveMem turned off.
    pub off: Vec<String>,
    /// (name, number of processes, bytes)
    pub programs: Vec<(String, usize, u64)>,
}

/// What came of turning things off or on.
#[derive(Default)]
pub struct Report {
    pub problems: Vec<String>,
    pub freed: HashMap<String, u64>,
    pub restart: bool,
}

struct State {
    view: View,
    picked: HashSet<String>,
    freed: HashMap<String, u64>,
}

fn count(n: usize) -> String {
    if n == 1 { "1 item".into() } else { format!("{n} items") }
}

fn when(i: &Item) -> &'static str {
    match i.when { When::Now => "Now.", When::SignIn => "From your next sign-in.", When::Restart => "After a restart." }
}

fn off_detail(id: &str, freed: &HashMap<String, u64>) -> String {
    match freed.get(id) {
        Some(b) => format!("Off. Freed about {}.", mb(*b)),
        None if catalog::startup_name(id).is_some() => "Doesn't open by itself when you sign in.".into(),
        None if catalog::known_service(id) => "Off.".into(),
        None => "Off after a restart.".into(),
    }
}

fn model(rows: Vec<Row>) -> ModelRc<Row> {
    ModelRc::new(VecModel::from(rows))
}

fn draw(app: &App, s: &State) {
    let v = &s.view;
    let picked: Vec<&Item> = v.items.iter().filter(|i| s.picked.contains(&i.id)).collect();
    let gain = picked.iter().map(|i| i.mem.bytes()).sum::<u64>().min(v.used);
    let unknown = picked.iter().any(|i| i.mem == Mem::Unknown);
    app.set_used_text(format!("{} of {} in use", mb(v.used), mb(v.total)).into());
    app.set_used_part(v.used as f32 / v.total.max(1) as f32);
    app.set_gain_part(gain as f32 / v.total.max(1) as f32);
    app.set_gain_text(match (picked.is_empty(), gain, unknown) {
        (true, ..) => "Pick items to see how much memory they use".into(),
        (_, 0, true) => "SaveMem can't tell how much your picks use".into(),
        (_, b, true) => format!("Your picks use about {}, plus some SaveMem can't measure", mb(b)).into(),
        (_, b, false) => format!("Your picks use about {}", mb(b)).into(),
    });
    let n = v.items.len();
    let rows: Vec<Row> = (0..n).map(|k| {
        let i = &v.items[k];
        let other = |j: Option<&Item>| j.is_none_or(|j: &Item| j.group != i.group);
        Row {
            id: (&i.id).into(), title: (&i.title).into(), detail: (&i.loses).into(), mem: i.mem.show().into(), on: s.picked.contains(&i.id),
            header: if other(k.checked_sub(1).map(|j| &v.items[j])) { i.group.title().into() } else { "".into() },
            last: other(v.items.get(k + 1)),
        }
    }).collect();
    // The same list stays in place, so that a tick doesn't lose the keyboard's place in it.
    let old = app.get_rows();
    if old.iter().map(|r| r.id).eq(rows.iter().map(|r| r.id.clone())) {
        for (k, row) in rows.into_iter().enumerate() {
            old.set_row_data(k, row);
        }
    } else {
        app.set_rows(model(rows));
    }
    app.set_picked(model(picked.iter().map(|i| Row { title: (&i.title).into(), detail: format!("{} {}", when(i), i.loses).into(), ..Default::default() }).collect()));
    app.set_go_text(if picked.is_empty() { "Turn off".into() } else { format!("Turn off {}", count(picked.len())).into() });
    app.set_foot_text(if picked.is_empty() { "Nothing picked yet.".into() } else { format!("{} picked. Nothing changes until you confirm.", count(picked.len())).into() });
    let m = v.off.len();
    app.set_off_rows(model(v.off.iter().enumerate().map(|(k, id)| Row { id: id.into(), title: catalog::title(id).into(), detail: off_detail(id, &s.freed).into(), last: k + 1 == m, ..Default::default() }).collect()));
    let top = v.programs.len().min(25);
    app.set_programs(model(v.programs.iter().take(top).enumerate().map(|(k, (name, c, b))| Row {
        title: name.into(), detail: if *c > 1 { format!("{c} processes").into() } else { "".into() }, mem: mb(*b).into(), last: k + 1 == top, ..Default::default()
    }).collect()));
}

/// Runs `work` away from the window, then looks at the PC again and shows the result.
fn go(app: &App, busy: &str, work: impl FnOnce() -> Report + Send + 'static) {
    app.set_busy(busy.into());
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let mut r = work();
        let view = backend::look().map_err(|e| r.problems.push(format!("SaveMem couldn't check your PC. {e}"))).ok();
        let _ = weak.upgrade_in_event_loop(move |app| STATE.with_borrow_mut(|s| {
            if let Some(v) = view {
                s.view = v;
            }
            s.freed.extend(r.freed);
            let State { view, picked, freed } = s;
            picked.retain(|p| view.items.iter().any(|i| i.id == *p));
            freed.retain(|f, _| view.off.contains(f));
            app.set_restart((app.get_restart() || r.restart) && !view.off.is_empty());
            app.set_problem(r.problems.join("\n").into());
            app.set_busy("".into());
            draw(&app, s);
        }));
    });
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State { view: View { used: 0, total: 0, items: vec![], off: vec![], programs: vec![] }, picked: HashSet::new(), freed: HashMap::new() });
}

fn main() -> Result<(), slint::PlatformError> {
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    if let Some(code) = backend::helper(&args) {
        std::process::exit(code);
    }
    let app = App::new()?;
    app.set_version(env!("CARGO_PKG_VERSION").into());
    if args.iter().any(|a| a == "--dark") {
        app.invoke_dark_mode(true);
    }
    let with = |f: fn(&App)| { let w = app.as_weak(); move || f(&w.unwrap()) };
    let weak = Rc::new(app.as_weak());
    let w = weak.clone();
    app.on_toggle(move |id| STATE.with_borrow_mut(|s| {
        if !s.picked.remove(id.as_str()) {
            s.picked.insert(id.into());
        }
        draw(&w.unwrap(), s);
    }));
    app.on_turn_off(with(|app| {
        let ids: Vec<String> = STATE.with_borrow(|s| s.view.items.iter().filter(|i| s.picked.contains(&i.id)).map(|i| i.id.clone()).collect());
        app.set_tab(1);
        go(app, &format!("Turning off {}", count(ids.len())), move || backend::turn_off(&ids));
    }));
    let w = weak.clone();
    app.on_turn_on(move |id| {
        let id = id.to_string();
        go(&w.unwrap(), &format!("Turning {} back on", catalog::title(&id)), move || backend::turn_on(&[id]));
    });
    app.on_turn_on_all(with(|app| {
        let ids = STATE.with_borrow(|s| s.view.off.clone());
        go(app, &format!("Turning {} back on", count(ids.len())), move || backend::turn_on(&ids));
    }));
    app.on_refresh(with(|app| go(app, "Checking your PC", Report::default)));
    app.on_close_problem(with(|app| app.set_problem("".into())));
    go(&app, "Checking your PC", Report::default);
    app.run()
}

