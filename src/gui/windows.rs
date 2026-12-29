//! The window's way to the real PC. The window itself runs without administrator rights; changes for the whole PC are made by a
//! second, short run of this program (`helper`) that Windows asks the user about.
use crate::{Report, Screen, Swap, SwapState, View};
use savemem::{breakdown::breakdown, engine::Sys, ops, report::{Item, Mem, When, mb}, swap, win, win_memory};
use windows_sys::Win32::{Foundation::{POINT, RECT}, Graphics::Gdi::*, UI::{HiDpi::*, WindowsAndMessaging::*}};

pub fn look() -> Result<View, String> {
    let s = ops::scan()?;
    let mut off: Vec<String> = ops::turned_off()?.into_iter().map(|(id, _)| id).collect();
    off.retain(|id| !s.items.iter().any(|i| i.id == *id)); // something else turned it on again
    off.retain(|id| !id.starts_with("swap-")); // swaps have their own tab
    let used = s.totals.used();
    Ok(View { used, total: s.totals.total, breakdown: breakdown(used, &s.procs, &win_memory::measure(&s.procs)), items: s.items, off, swaps: swaps()? })
}

/// The "Lighter versions" tab.
fn swaps() -> Result<Vec<Swap>, String> {
    Ok(ops::swaps()?.into_iter().map(|v| {
        let (state, message) = match v.state {
            ops::SwapState::Windows => (SwapState::Original, ""),
            ops::SwapState::Swapped => (SwapState::Swapped, ""),
            ops::SwapState::Waiting => (SwapState::Waiting, "Sign out and in again to see it. If you already did, it didn't start, and Windows kept its own."),
            ops::SwapState::Stopped => (SwapState::Problem, "The new search isn't running. Restart your PC, or swap back."),
        };
        let desktop = v.swap.kind == swap::Kind::Desktop;
        Swap {
            id: v.swap.id.into(), title: v.swap.title.into(), gains: v.swap.gains.into(), loses: v.swap.loses.into(), state, message: message.into(),
            mem: mb(if state == SwapState::Swapped { v.winrust } else { v.windows }).into(),
            warning: if desktop { "If this goes wrong, you can be left without a taskbar. Signing out and in again brings the Windows one back in most cases.".into() } else { "".into() },
            changes: match (state, desktop) {
                (SwapState::Original, true) => "SaveMem installs WinRust's taskbar, desktop and file manager. They take over when you sign in again. Folders open in the new file manager right away.",
                (SwapState::Original, false) => "SaveMem installs WinRust's search and turns Windows Search off once the new one works. This can take a few minutes. The new search can see the names of all files on this PC.",
                (_, true) => "The Windows taskbar, desktop and File Explorer come back now. Save your work in open folder windows first.",
                (_, false) => "Windows Search comes back now. It may need some time to read your files again.",
            }.into(),
        }
    }).collect())
}

/// Why a swap failed, from the run with administrator rights to the window. Only administrators can write there.
fn reason() -> Option<std::path::PathBuf> {
    win::undo_file(true).ok().map(|f| f.with_file_name("last-error.txt"))
}

pub fn swap(id: &str, swap_in: bool) -> Report {
    let mut r = Report::default();
    let title = savemem::catalog::title(id);
    if let Err(e) = as_admin(if swap_in { "--swap" } else { "--on" }, &[id.to_string()]) {
        r.problems.push(e);
        return r;
    }
    match ops::turned_off() {
        Ok(off) if off.iter().any(|o| o.0 == id) == swap_in => {
            let later = swap_in && swap::find(id).is_some_and(|s| s.when == When::SignIn);
            r.done = Some((format!("{title}: {}", if swap_in { "swapped in" } else { "swapped back" }), if later { "Sign out and in again to see it.".into() } else if swap_in { "You can swap back here at any time.".into() } else { "Windows uses its own again.".into() }));
        }
        Ok(_) => {
            let why = reason().and_then(|f| std::fs::read_to_string(f).ok()).map_or(String::new(), |t| format!(" {t}."));
            r.problems.push(format!("Couldn't swap {title}{}.{why}", if swap_in { " in" } else { " back" }));
        }
        Err(e) => r.problems.push(e),
    }
    r
}

fn note(problem: Option<&str>) {
    let Some(f) = reason() else { return };
    let _ = match problem {
        Some(p) => f.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&f, p)),
        None => std::fs::remove_file(&f),
    };
}

/// The screen with the mouse pointer on it. Windows gives its real pixels only after `App::new`.
pub fn screen() -> Option<Screen> {
    unsafe {
        let mut pointer = POINT::default();
        GetCursorPos(&mut pointer);
        let monitor = MonitorFromPoint(pointer, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let (mut dpi, mut same) = (0, 0);
        if GetMonitorInfoW(monitor, &mut info) == 0 || GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut same) != 0 {
            return None;
        }
        let mut frame = RECT::default();
        AdjustWindowRectExForDpi(&mut frame, WS_OVERLAPPEDWINDOW, 0, WS_EX_WINDOWEDGE, dpi);
        let free = info.rcWork;
        Some(Screen { at: (free.left, free.top), size: (free.right - free.left, free.bottom - free.top), frame: (frame.right - frame.left, frame.bottom - frame.top), scale: dpi as f32 / 96.0 })
    }
}

/// `--off <name>...`, `--on <name>...` and `--swap <name>`, run as administrator by `turn_off` and `turn_on` below.
pub fn helper(args: &[String]) -> Option<i32> {
    let (what, ids) = args.split_first()?;
    let ok = match what.as_str() {
        "--off" => {
            let s = ops::scan().ok();
            let items: Vec<&Item> = s.iter().flat_map(|s| &s.items).filter(|i| i.machine && ids.contains(&i.id)).collect();
            items.len() == ids.len() && ops::turn_off(&items).iter().all(|o| o.result.is_ok())
        }
        "--swap" => {
            let result = ids.first().ok_or("nothing to swap".to_string()).and_then(|id| ops::swap_in(id));
            note(result.as_ref().err().map(String::as_str));
            result.is_ok()
        }
        "--on" if ids.iter().any(|i| i.starts_with("swap-")) => {
            let result = ops::turn_on(ids, true).and_then(|v| v.into_iter().try_for_each(|u| u.result));
            note(result.as_ref().err().map(String::as_str));
            result.is_ok()
        }
        "--on" if !ids.is_empty() => ops::turn_on(ids, true).is_ok_and(|v| v.iter().all(|u| u.result.is_ok())),
        _ => return None,
    };
    Some(!ok as i32)
}

/// Runs the helper, or does its work here when the window already has administrator rights. Err = it did not run at all.
fn as_admin(what: &str, ids: &[String]) -> Result<(), String> {
    let mut args = vec![what.to_string()];
    args.extend_from_slice(ids);
    if win::is_admin() {
        helper(&args);
        return Ok(());
    }
    win::run_as_admin(&args.iter().map(String::as_str).collect::<Vec<_>>()).map(|_| ())
}

pub fn turn_off(ids: &[String]) -> Report {
    let mut r = Report::default();
    let before = match ops::scan() {
        Ok(s) => s.items,
        Err(e) => { r.problems.push(e); return r }
    };
    let (machine, own): (Vec<&Item>, Vec<&Item>) = before.iter().filter(|i| ids.contains(&i.id)).partition(|i| i.machine);
    for o in ops::turn_off(&own) {
        if let Err(e) = o.result {
            r.problems.push(format!("Couldn't turn off {}: {e}.", o.title));
        }
    }
    if !machine.is_empty() {
        if let Err(e) = as_admin("--off", &machine.iter().map(|i| i.id.clone()).collect::<Vec<_>>()) {
            r.problems.push(e);
            return r;
        }
        let still_on = ops::scan().map_or(vec![], |s| s.items);
        for i in machine {
            if still_on.iter().any(|s| s.id == i.id) {
                r.problems.push(format!("Couldn't turn off {}. Windows refused the change.", i.title));
            } else if i.when == When::Now {
                match (win::Windows.service(&i.id), i.mem) {
                    (Some((_, true)), _) => r.restart = true, // it stops at the next restart
                    (_, Mem::Own(b)) => { r.freed.insert(i.id.clone(), b); }
                    _ => {}
                }
            } else {
                r.restart |= i.when == When::Restart;
            }
        }
    }
    r
}

pub fn turn_on(ids: &[String]) -> Report {
    let mut r = Report::default();
    let off = match ops::turned_off() {
        Ok(o) => o,
        Err(e) => { r.problems.push(e); return r }
    };
    let pick = |machine| -> Vec<String> { off.iter().filter(|(id, m)| *m == machine && ids.contains(id)).map(|(id, _)| id.clone()).collect() };
    let (machine, own) = (pick(true), pick(false));
    if !own.is_empty() && let Err(e) = ops::turn_on(&own, false) {
        r.problems.push(e);
    }
    if !machine.is_empty() && let Err(e) = as_admin("--on", &machine) {
        r.problems.push(e);
        return r;
    }
    for (id, _) in ops::turned_off().unwrap_or_default() {
        if ids.contains(&id) {
            r.problems.push(format!("Couldn't turn {} back on. You can try again.", savemem::catalog::title(&id)));
        }
    }
    r
}

