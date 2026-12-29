//! The SaveMem window. The look is in `ui/app.slint`.
#![cfg_attr(windows, windows_subsystem = "windows")]
#[cfg(windows)]
#[path = "gui/windows.rs"]
mod backend;
#[cfg(not(windows))]
#[path = "gui/demo.rs"]
mod backend; // example data, to work on the look without Windows

use savemem::{breakdown::Breakdown, catalog, report::{Item, Mem, When, mb}};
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
    pub breakdown: Breakdown,
    /// Empty when this copy of SaveMem has no parts to swap in.
    pub swaps: Vec<Swap>,
}

/// The part of the screen that the taskbar leaves free, and what the title bar and the borders add to a window. In pixels of the
/// screen, `scale` of them to one of the window's own.
pub struct Screen {
    pub at: (i32, i32),
    pub size: (i32, i32),
    pub frame: (i32, i32),
    pub scale: f32,
}

/// Where the window opens, and how large it is inside: as large as `wanted` if there is room, in the middle of the screen.
fn fit(s: &Screen, wanted: (f32, f32)) -> ((i32, i32), (f32, f32)) {
    let side = |at: i32, free: i32, frame: i32, wanted: f32| {
        let inside = wanted.min(((free - frame) as f32 / s.scale).floor());
        (at + ((free - frame - (inside * s.scale) as i32) / 2).max(0), inside)
    };
    let (x, width) = side(s.at.0, s.size.0, s.frame.0, wanted.0);
    let (y, height) = side(s.at.1, s.size.1, s.frame.1, wanted.1);
    ((x, y), (width, height))
}

/// What came of turning things off or on.
#[derive(Default)]
pub struct Report {
    pub problems: Vec<String>,
    pub freed: HashMap<String, u64>,
    pub restart: bool,
    /// What to say when it worked, instead of counting what is off: a title, and a line below it.
    pub done: Option<(String, String)>,
}

struct State {
    view: View,
    picked: HashSet<String>,
    freed: HashMap<String, u64>,
}

/// The memory map in `ui/map.slint` has this many squares.
const SQUARES: u64 = 512;
/// Programs with a row of their own. The others share one.
const PROGRAMS: usize = 25;

/// The squares that `bytes` take. Anything that uses memory gets at least one.
fn squares(bytes: u64, total: u64) -> i32 {
    if bytes == 0 { 0 } else { ((bytes * SQUARES + total / 2) / total.max(1)).clamp(1, SQUARES) as i32 }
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

/// The small words and the number, such as ("up to", "212 MB").
fn amount(m: Mem) -> (String, String) {
    match m {
        Mem::Own(_) => ("".into(), m.show()),
        Mem::Shared(b) => ("up to".into(), mb(b)),
        _ => (m.show(), "".into()),
    }
}

fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(rows))
}

fn draw(app: &App, s: &State) {
    let v = &s.view;
    let picked: Vec<&Item> = v.items.iter().filter(|i| s.picked.contains(&i.id)).collect();
    let gain = picked.iter().map(|i| i.mem.bytes()).sum::<u64>().min(v.used);
    let unknown = picked.iter().any(|i| i.mem == Mem::Unknown);
    app.set_used((v.used as f64 / f64::from(1 << 30)) as f32);
    app.set_total_text(mb(v.total).into());
    app.set_used_squares(squares(v.used, v.total));
    app.set_picked_squares(squares(gain, v.total));
    app.set_square_text(if v.total == 0 { "".into() } else { format!("Each square is about {}", mb(v.total / SQUARES)).into() });
    app.set_item_count(v.items.len() as i32);
    app.set_picked_count(picked.len() as i32);
    // The words stay as they were while the bar at the bottom leaves.
    if !picked.is_empty() {
        app.set_picks_title(format!("{} picked", count(picked.len())).into());
        app.set_picks_text(match (gain, unknown) {
            (0, true) => "SaveMem can't tell how much memory this uses".into(),
            (0, false) => "Not using memory right now".into(),
            (b, true) => format!("Uses about {}, plus some SaveMem can't measure", mb(b)).into(),
            (b, false) => format!("Uses about {}", mb(b)).into(),
        });
        app.set_go_text(format!("Turn off {}", count(picked.len())).into());
        app.set_picked(model(picked.iter().map(|i| Row { title: (&i.title).into(), detail: format!("{} {}", when(i), i.loses).into(), ..Default::default() }).collect()));
    }

    let sections: Vec<(&str, Vec<Row>)> = v.items.chunk_by(|a, b| a.group == b.group).map(|g| (g[0].group.title(), g.iter().map(|i| {
        let (about, mem) = amount(i.mem);
        Row {
            id: (&i.id).into(), title: (&i.title).into(), detail: (&i.loses).into(), about: about.into(), mem: mem.into(),
            squares: squares(i.mem.bytes(), v.total), on: s.picked.contains(&i.id), ..Default::default()
        }
    }).collect())).collect();
    // The same lists stay in place, so that a tick is animated and doesn't lose the keyboard's place.
    let old = app.get_sections();
    let ids = |r: ModelRc<Row>| r.iter().map(|r| r.id).collect::<Vec<_>>();
    if old.iter().map(|s| ids(s.rows)).eq(sections.iter().map(|(_, r)| r.iter().map(|r| r.id.clone()).collect::<Vec<_>>())) {
        for (section, (_, rows)) in old.iter().zip(sections) {
            for (k, row) in rows.into_iter().enumerate() {
                if section.rows.row_data(k).as_ref() != Some(&row) {
                    section.rows.set_row_data(k, row);
                }
            }
        }
    } else {
        app.set_sections(model(sections.into_iter().map(|(t, rows)| Section { title: t.into(), rows: model(rows) }).collect()));
    }
    app.set_off_count(v.off.len() as i32);
    app.set_off_rows(model(v.off.iter().map(|id| Row { id: id.into(), title: catalog::title(id).into(), detail: off_detail(id, &s.freed).into(), ..Default::default() }).collect()));
    let b = &v.breakdown;
    let row = |title: &str, detail: String, bytes: u64, of: u64| Row {
        title: title.into(), detail: detail.into(), mem: mb(bytes).into(), squares: squares(bytes, v.total), part: bytes as f32 / of.max(1) as f32, ..Default::default()
    };
    app.set_parts(model(b.parts.iter().map(|p| row(p.title, p.detail.clone(), p.bytes, v.used)).collect()));
    let largest = b.programs.first().map_or(1, |p| p.bytes);
    let (shown, small) = b.programs.split_at(b.programs.len().min(PROGRAMS));
    let mut programs: Vec<Row> = shown.iter().map(|p| row(&p.name, p.note(), p.bytes, largest)).collect();
    if !small.is_empty() {
        programs.push(row(&format!("{} smaller ones", small.len()), String::new(), small.iter().map(|p| p.bytes).sum(), largest));
    }
    app.set_programs(model(programs));
    if !app.get_swaps().iter().eq(v.swaps.iter().cloned()) {
        app.set_swaps(model(v.swaps.clone()));
    }
}

/// What the bar says when the work is done: a title, and a line below it.
fn done(before: &[String], s: &State) -> Option<(String, String)> {
    let new: Vec<&String> = s.view.off.iter().filter(|i| !before.contains(i)).collect();
    let back = before.iter().filter(|i| !s.view.off.contains(i)).count();
    if new.is_empty() {
        return (back > 0).then(|| (format!("{} turned back on", count(back)), "You can turn it off again under Can turn off.".into()));
    }
    let freed: u64 = new.iter().filter_map(|i| s.freed.get(*i)).sum();
    let text = if freed == 0 { "You can turn it back on here at any time.".into() } else { format!("Freed about {}.", mb(freed)) };
    Some((format!("{} turned off", count(new.len())), text))
}

/// Runs `work` away from the window, then looks at the PC again and shows the result. `working` = "" only looks.
fn go(app: &App, working: &str, work: impl FnOnce() -> Report + Send + 'static) {
    app.set_working(working.into());
    app.set_checking(working.is_empty());
    app.set_done(false);
    let weak = app.as_weak();
    std::thread::spawn(move || {
        let mut r = work();
        let view = backend::look().map_err(|e| r.problems.push(format!("SaveMem couldn't check your PC. {e}"))).ok();
        let _ = weak.upgrade_in_event_loop(move |app| STATE.with_borrow_mut(|s| {
            let before = s.view.off.clone();
            if let Some(v) = view {
                s.view = v;
            }
            s.freed.extend(r.freed);
            let State { view, picked, freed } = s;
            picked.retain(|p| view.items.iter().any(|i| i.id == *p));
            freed.retain(|f, _| view.off.contains(f));
            app.set_restart((app.get_restart() || r.restart) && !view.off.is_empty());
            app.set_problem(r.problems.join("\n").into());
            let checked = app.get_checking();
            app.set_working("".into());
            app.set_checking(false);
            if !checked && let Some((title, text)) = r.done.or_else(|| done(&before, s)) {
                app.set_done_text(text.into());
                app.set_done_title(title.into());
                app.set_done(true);
            }
            if s.view.off.iter().any(|i| !before.contains(i)) && !checked {
                app.invoke_choose(1);
            }
            // Rows that were turned back on close first, then the list is drawn anew.
            let rows = app.get_off_rows();
            let mut closing = false;
            for (k, mut row) in rows.iter().enumerate().filter(|(_, r)| !s.view.off.iter().any(|i| *i == *r.id)) {
                closing = true;
                row.leaving = true;
                rows.set_row_data(k, row);
            }
            if closing && app.get_tab() == 1 {
                let weak = app.as_weak();
                slint::Timer::single_shot(std::time::Duration::from_millis(280), move || STATE.with_borrow(|s| draw(&weak.unwrap(), s)));
            } else {
                draw(&app, s);
            }
        }));
    });
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State { view: View { used: 0, total: 0, items: vec![], off: vec![], breakdown: Breakdown::default(), swaps: vec![] }, picked: HashSet::new(), freed: HashMap::new() });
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
    if let Some(s) = backend::screen() {
        let ((x, y), (width, height)) = fit(&s, (app.get_first_width(), app.get_first_height()));
        app.window().set_position(slint::PhysicalPosition::new(x, y));
        app.window().set_size(slint::LogicalSize::new(width, height));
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
    let w = weak.clone();
    app.on_swap(move |id, swap_in| {
        let id = id.to_string();
        go(&w.unwrap(), &format!("{}: {}", if swap_in { "Swapping in" } else { "Swapping back" }, catalog::title(&id)), move || backend::swap(&id, swap_in));
    });
    app.on_refresh(with(|app| go(app, "", Report::default)));
    app.on_close_problem(with(|app| app.set_problem("".into())));
    go(&app, "", Report::default);
    app.run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_opens_inside_the_screen() {
        let wanted = (976.0, 780.0);
        // (free space, title bar and borders, scale): a small laptop, 1920x1080 at 150%, 1366x768, 1920x1080, and a second screen
        for (at, size, frame, scale) in [
            ((0, 0), (1280, 752), (16, 39), 1.0), ((0, 0), (1920, 1008), (22, 56), 1.5), ((0, 0), (1366, 720), (16, 39), 1.0),
            ((0, 0), (1920, 1032), (16, 39), 1.0), ((-2560, 40), (2560, 1400), (26, 71), 2.0),
        ] {
            let ((x, y), (w, h)) = fit(&Screen { at, size, frame, scale }, wanted);
            assert!(x >= at.0 && y >= at.1, "{size:?}");
            assert!(x + (w * scale) as i32 + frame.0 <= at.0 + size.0 && y + (h * scale) as i32 + frame.1 <= at.1 + size.1, "{size:?}");
            assert!(w == wanted.0 && h <= wanted.1 && h > 480.0, "{size:?}: {w} x {h}");
        }
        assert_eq!(fit(&Screen { at: (0, 0), size: (1920, 1032), frame: (16, 39), scale: 1.0 }, wanted), ((464, 106), wanted));
    }
}
