//! Turning things off and back on. All Windows calls go through `Sys`, so this can be tested without Windows.
use crate::{journal::{self, Entry, Old, Val}, swap};
use std::path::Path;

pub trait Sys {
    /// Start mode ("auto", ...) and whether it runs. None = no such service.
    fn service(&self, name: &str) -> Option<(String, bool)>;
    fn set_start(&mut self, name: &str, start: &str) -> Result<(), String>;
    /// Stops it and waits a moment. false = still running.
    fn stop(&mut self, name: &str) -> bool;
    fn start(&mut self, name: &str) -> bool;
    fn read(&self, key: &str, name: &str) -> Val;
    /// `Val::Missing` deletes the value.
    fn write(&mut self, key: &str, name: &str, v: &Val) -> Result<(), String>;
    fn has_key(&self, key: &str) -> bool;
    /// Deletes a key and all in it. One that is gone already is fine.
    fn delete_key(&mut self, key: &str) -> Result<(), String>;
    /// Ends SaveMem's copies of the swapped programs, removes their files and tasks, and gives Windows its own part back.
    /// `clean`: also what they saved for the user. `hides`: the user's Windows taskbar hides itself.
    fn swap_out(&mut self, name: &str, sid: &str, clean: bool, hides: bool) -> Result<(), String>;
    /// Err = why this swap can't be undone now. Asked before anything changes.
    fn may_swap_out(&self, name: &str, sid: &str) -> Result<(), String>;
}

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Service(String),
    Reg { key: String, name: String, to: Val },
    /// Makes a registry key that must not be there yet.
    NewKey(String),
}

#[derive(Debug, PartialEq)]
pub enum Off {
    Done,
    /// Off from the next restart; it would not stop now.
    StillRunning,
    AlreadyOff,
}

pub(crate) fn old_of(sys: &dyn Sys, c: &Change) -> Result<Old, String> {
    match c {
        Change::Service(n) => {
            let (start, running) = sys.service(n).ok_or("this service is not on this PC")?;
            Ok(Old::Service { name: n.clone(), start, running })
        }
        Change::Reg { key, name, to } => match (sys.read(key, name), to) {
            (val @ Val::Missing, _) | (val @ Val::Dword(_), Val::Dword(_)) => Ok(Old::Reg { key: key.clone(), name: name.clone(), val }),
            (Val::Bin(b), Val::Bin(_)) if b.len() <= 64 => Ok(Old::Reg { key: key.clone(), name: name.clone(), val: Val::Bin(b) }),
            _ => Err("this setting has an unexpected type, so it was left alone".into()),
        },
        Change::NewKey(key) if sys.has_key(key) => Err("another program already uses this setting, so it was left alone".into()),
        Change::NewKey(key) => Ok(Old::NoKey { key: key.clone() }),
    }
}

fn is_off(old: &Old, c: &Change) -> bool {
    match (old, c) {
        (Old::Service { start, running, .. }, _) => start == "disabled" && !running,
        (Old::Reg { val: Val::Bin(b), .. }, Change::Reg { to: Val::Bin(_), .. }) => startup_is_off(b),
        (Old::Reg { val, .. }, Change::Reg { to, .. }) => val == to,
        _ => false,
    }
}

/// Task Manager's flag: an odd first byte means off.
pub fn startup_is_off(b: &[u8]) -> bool {
    b.first().is_some_and(|x| x & 1 == 1)
}

pub fn turn_off(sys: &mut dyn Sys, undo: &Path, id: &str, changes: &[Change]) -> Result<Off, String> {
    let before = journal::load(undo)?;
    let mut todo = vec![];
    for c in changes {
        let old = old_of(sys, c)?;
        if !is_off(&old, c) {
            todo.push((c, old));
        }
    }
    if todo.is_empty() {
        return Ok(Off::AlreadyOff);
    }
    let mut after = before.clone();
    for (_, old) in &todo {
        // a value that is in the file already keeps its first, original state
        if !after.iter().any(|e| e.same_target(old)) {
            after.push(Entry { id: id.into(), old: old.clone() });
        }
    }
    journal::save(undo, &after)?;
    let mut still = false;
    for (i, (c, _)) in todo.iter().enumerate() {
        if let Err(e) = apply(sys, c).map(|running| still |= running) {
            // take back what this item changed so far; if that works the undo file goes back too
            let back = todo[..i].iter().all(|(_, old)| restore(sys, old, false).is_ok());
            if back {
                journal::save(undo, &before)?;
            }
            return Err(e);
        }
    }
    Ok(if still { Off::StillRunning } else { Off::Done })
}

/// true = a service that is off now but still runs.
pub(crate) fn apply(sys: &mut dyn Sys, c: &Change) -> Result<bool, String> {
    match c {
        Change::Service(n) => {
            sys.set_start(n, "disabled")?;
            Ok(sys.service(n).is_some_and(|s| s.1) && !sys.stop(n))
        }
        Change::Reg { key, name, to } => sys.write(key, name, to).map(|_| false),
        Change::NewKey(_) => Ok(false), // comes into being with its first value
    }
}

fn restore(sys: &mut dyn Sys, old: &Old, last_swap: bool) -> Result<(), String> {
    match old {
        Old::Service { name, start, running } => {
            if sys.service(name).is_none() {
                return Ok(()); // it was uninstalled since: nothing to put back
            }
            // a write that changes nothing may still be refused, and then the item could never be undone
            if sys.service(name).is_some_and(|s| s.0 != *start) {
                sys.set_start(name, start)?;
            }
            if *running && !sys.service(name).is_some_and(|s| s.1) {
                sys.start(name); // if it does not start now, it does at the next restart
            }
            Ok(())
        }
        Old::Reg { key, name, val } if key.starts_with("HKLM") && sys.read(key, name) == *val => Ok(()),
        Old::Reg { key, name, val } => sys.write(key, name, val),
        Old::NoKey { key } if swap::taken_over(sys, key) => Ok(()), // another program uses it now
        Old::NoKey { key } => sys.delete_key(key),
        Old::Swap { name, sid, fresh, hides } => sys.swap_out(name, sid, *fresh && last_swap, *hides),
    }
}

pub struct Undone {
    pub id: String,
    pub result: Result<(), String>,
}

/// Puts back the items in `ids`, or everything when it is empty. What fails stays in the undo file for another try.
pub fn undo(sys: &mut dyn Sys, file: &Path, ids: &[String]) -> Result<Vec<Undone>, String> {
    let entries = journal::load(file)?;
    let mut keep = vec![];
    let mut out: Vec<Undone> = vec![];
    let picked = |e: &Entry| ids.is_empty() || ids.iter().any(|i| i.eq_ignore_ascii_case(&e.id));
    for e in entries.iter().filter(|e| picked(e)) {
        if let Old::Swap { name, sid, .. } = &e.old && let Err(why) = sys.may_swap_out(name, sid) {
            out.push(Undone { id: e.id.clone(), result: Err(why) });
        }
    }
    let refused: Vec<String> = out.iter().map(|u| u.id.clone()).collect();
    // a person's swaps share a folder for their settings, so it stays until the last one goes back
    let mut swaps: Vec<String> = entries.iter().filter_map(|e| match &e.old { Old::Swap { sid, .. } => Some(sid.clone()), _ => None }).collect();
    for e in entries.into_iter().rev() {
        if !picked(&e) || refused.contains(&e.id) {
            keep.push(e);
            continue;
        }
        let r = match &e.old {
            Old::Swap { sid, .. } => {
                // something still points to these programs, so they stay for the next try
                if out.iter().any(|u| u.id == e.id && u.result.is_err()) {
                    keep.push(e);
                    continue;
                }
                let r = restore(sys, &e.old, swaps.iter().filter(|s| *s == sid).count() == 1);
                if r.is_ok() && let Some(i) = swaps.iter().position(|s| s == sid) {
                    swaps.remove(i);
                }
                r
            }
            _ => restore(sys, &e.old, false),
        };
        match out.iter_mut().find(|u| u.id == e.id) {
            Some(u) => if r.is_err() { u.result = r.clone() },
            None => out.push(Undone { id: e.id.clone(), result: r.clone() }),
        }
        if r.is_err() {
            keep.push(e);
        }
    }
    keep.reverse();
    if !out.is_empty() {
        journal::save(file, &keep)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::HashMap, path::PathBuf};

    #[derive(Default, Clone, PartialEq, Debug)]
    struct Fake { svc: HashMap<String, (String, bool)>, reg: HashMap<(String, String), Val>, fail: Vec<String>, stuck: bool }

    impl Sys for Fake {
        fn service(&self, n: &str) -> Option<(String, bool)> { self.svc.get(n).cloned() }
        fn set_start(&mut self, n: &str, s: &str) -> Result<(), String> {
            if self.fail.iter().any(|f| f == n) { return Err("access denied".into()) }
            self.svc.get_mut(n).ok_or("gone")?.0 = s.into();
            Ok(())
        }
        fn stop(&mut self, n: &str) -> bool { if !self.stuck { self.svc.get_mut(n).unwrap().1 = false; } !self.stuck }
        fn start(&mut self, n: &str) -> bool { self.svc.get_mut(n).unwrap().1 = true; true }
        fn read(&self, k: &str, n: &str) -> Val { self.reg.get(&(k.into(), n.into())).cloned().unwrap_or(Val::Missing) }
        fn write(&mut self, k: &str, n: &str, v: &Val) -> Result<(), String> {
            if self.fail.iter().any(|f| f == n) { return Err("access denied".into()) }
            match v { Val::Missing => { self.reg.remove(&(k.into(), n.into())); } v => { self.reg.insert((k.into(), n.into()), v.clone()); } }
            Ok(())
        }
        fn has_key(&self, k: &str) -> bool { self.reg.keys().any(|(x, _)| x == k) }
        fn delete_key(&mut self, _: &str) -> Result<(), String> { unreachable!() }
        fn swap_out(&mut self, _: &str, _: &str, _: bool, _: bool) -> Result<(), String> { unreachable!() }
        fn may_swap_out(&self, _: &str, _: &str) -> Result<(), String> { unreachable!() }
    }

    const RUN: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    const EDGE: &str = r"HKLM\SOFTWARE\Policies\Microsoft\Edge";

    fn file(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("savemem-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d.join("undo.txt")
    }
    fn fake() -> Fake {
        let mut f = Fake::default();
        f.svc.insert("DiagTrack".into(), ("auto".into(), true));
        f.svc.insert("WSearch".into(), ("delayed-auto".into(), true));
        f.svc.insert("Fax".into(), ("demand".into(), false));
        f
    }
    fn svc(n: &str) -> Vec<Change> { vec![Change::Service(n.into())] }
    fn edge() -> Vec<Change> {
        ["StartupBoostEnabled", "BackgroundModeEnabled"].map(|n| Change::Reg { key: EDGE.into(), name: n.into(), to: Val::Dword(0) }).to_vec()
    }

    #[test]
    fn everything_comes_back_exactly() {
        let (p, mut f) = (file("all"), fake());
        f.reg.insert((EDGE.into(), "StartupBoostEnabled".into()), Val::Dword(1));
        f.reg.insert((RUN.into(), "Mail\\App \u{e9}".into()), Val::Bin(vec![2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
        let start = f.clone();
        for s in ["DiagTrack", "WSearch", "Fax"] { assert_eq!(turn_off(&mut f, &p, s, &svc(s)), Ok(Off::Done)); }
        assert_eq!(turn_off(&mut f, &p, "edge-background", &edge()), Ok(Off::Done));
        for n in ["Mail\\App \u{e9}", "New"] {
            assert_eq!(turn_off(&mut f, &p, n, &[Change::Reg { key: RUN.into(), name: n.into(), to: Val::Bin(vec![3; 12]) }]), Ok(Off::Done));
        }
        assert_eq!(f.svc["WSearch"], ("disabled".into(), false));
        assert_eq!(undo(&mut f, &p, &[]).unwrap().len(), 6);
        assert_eq!(f, start);
        assert!(!p.exists());
    }

    #[test]
    fn undo_one_leaves_the_rest() {
        let (p, mut f) = (file("one"), fake());
        for s in ["DiagTrack", "WSearch"] { turn_off(&mut f, &p, s, &svc(s)).unwrap(); }
        undo(&mut f, &p, &["wsearch".into()]).unwrap();
        assert_eq!(f.svc["WSearch"], ("delayed-auto".into(), true));
        assert_eq!(f.svc["DiagTrack"], ("disabled".into(), false));
        assert_eq!(journal::load(&p).unwrap().len(), 1);
    }

    #[test]
    fn original_state_survives_a_second_off() {
        let (p, mut f) = (file("twice"), fake());
        turn_off(&mut f, &p, "DiagTrack", &svc("DiagTrack")).unwrap();
        assert_eq!(turn_off(&mut f, &p, "DiagTrack", &svc("DiagTrack")), Ok(Off::AlreadyOff));
        f.svc.insert("DiagTrack".into(), ("demand".into(), true)); // a Windows update turned it on again
        assert_eq!(turn_off(&mut f, &p, "DiagTrack", &svc("DiagTrack")), Ok(Off::Done));
        undo(&mut f, &p, &[]).unwrap();
        assert_eq!(f.svc["DiagTrack"], ("auto".into(), true));
    }

    #[test]
    fn a_failure_changes_nothing() {
        let (p, mut f) = (file("fail"), fake());
        f.fail = vec!["DiagTrack".into(), "BackgroundModeEnabled".into()];
        let start = f.clone();
        assert!(turn_off(&mut f, &p, "DiagTrack", &svc("DiagTrack")).is_err());
        assert!(turn_off(&mut f, &p, "edge-background", &edge()).is_err());
        assert_eq!(f, start);
        assert!(!p.exists());
    }

    #[test]
    fn a_failed_undo_can_be_tried_again() {
        let (p, mut f) = (file("retry"), fake());
        turn_off(&mut f, &p, "DiagTrack", &svc("DiagTrack")).unwrap();
        f.fail = vec!["DiagTrack".into()];
        assert!(undo(&mut f, &p, &[]).unwrap()[0].result.is_err());
        f.fail.clear();
        assert!(undo(&mut f, &p, &[]).unwrap()[0].result.is_ok());
        assert_eq!(f.svc["DiagTrack"], ("auto".into(), true));
    }

    #[test]
    fn a_service_that_will_not_stop_and_one_that_is_gone() {
        let (p, mut f) = (file("stuck"), fake());
        f.stuck = true;
        assert_eq!(turn_off(&mut f, &p, "DiagTrack", &svc("DiagTrack")), Ok(Off::StillRunning));
        f.svc.remove("DiagTrack");
        assert!(undo(&mut f, &p, &[]).unwrap()[0].result.is_ok());
        assert!(turn_off(&mut f, &p, "DiagTrack", &svc("DiagTrack")).is_err());
    }

    #[test]
    fn a_value_of_another_type_is_left_alone() {
        let (p, mut f) = (file("type"), fake());
        for v in [Val::Other, Val::Bin(vec![1])] {
            f.reg.insert((EDGE.into(), "BackgroundModeEnabled".into()), v);
            assert!(turn_off(&mut f, &p, "edge-background", &edge()).is_err());
            assert!(!p.exists());
        }
    }

    #[test]
    fn damaged_or_planted_undo_files_are_refused() {
        let (p, mut f) = (file("bad"), fake());
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        for l in [
            "service\tx\tWinDefend\tdisabled\tstopped", "service\tx\tDiagTrack\tsometimes\tstopped", "service\tx\tDiagTrack\tauto",
            "reg\tx\tHKLM\\SOFTWARE\\Other\tA\tdword:1", "reg\tx\tHKLM\\SOFTWARE\\Policies\\Microsoft\\Edge\tStartupBoostEnabled\tbin:00", "junk",
        ] {
            let text = format!("service\tDiagTrack\tDiagTrack\tauto\trunning\n{l}\n");
            std::fs::write(&p, &text).unwrap();
            let start = f.clone();
            assert!(undo(&mut f, &p, &[]).is_err(), "{l}");
            assert!(turn_off(&mut f, &p, "WSearch", &svc("WSearch")).is_err(), "{l}");
            assert_eq!(f, start);
            assert_eq!(std::fs::read_to_string(&p).unwrap(), text);
        }
    }
}
