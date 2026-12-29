//! The undo file. The old value of everything is saved here before it is changed.
use crate::{catalog, swap};
use std::{fs, io::{self, Write}, path::Path};

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Missing,
    Dword(u32),
    Bin(Vec<u8>),
    /// Only ever written, never saved: SaveMem sets a text only where there was none.
    Text(String),
    /// Another type: SaveMem does not overwrite it.
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Old {
    Service { name: String, start: String, running: bool },
    Reg { key: String, name: String, val: Val },
    /// A registry key that was not there. Undo deletes it with everything in it.
    NoKey { key: String },
    /// A part of Windows was swapped for the user with this SID. Undo removes SaveMem's files and scheduled tasks, and also what
    /// WinRust's programs saved if there was nothing of theirs before (`fresh`). `hides`: the user's Windows taskbar hides itself.
    Swap { name: String, sid: String, fresh: bool, hides: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: String,
    pub old: Old,
}

/// By `fresh` + 2 * `hides`.
const SWAP_NOTES: [&str; 4] = ["-", "fresh", "hides", "fresh,hides"];

pub const START_MODES: &[&str] = &["auto", "delayed-auto", "demand", "disabled"];

impl Entry {
    /// The same service or registry value, whatever its old state.
    pub fn same_target(&self, o: &Old) -> bool {
        match (&self.old, o) {
            (Old::Service { name: a, .. }, Old::Service { name: b, .. }) => a.eq_ignore_ascii_case(b),
            (Old::Reg { key: a, name: x, .. }, Old::Reg { key: b, name: y, .. }) => a.eq_ignore_ascii_case(b) && x.eq_ignore_ascii_case(y),
            (Old::NoKey { key: a }, Old::NoKey { key: b }) => a.eq_ignore_ascii_case(b),
            (Old::Swap { name: a, .. }, Old::Swap { name: b, .. }) => a == b,
            _ => false,
        }
    }

    fn line(&self) -> Result<String, String> {
        let f = match &self.old {
            Old::Service { name, start, running } => vec!["service".into(), self.id.clone(), name.clone(), start.clone(), if *running { "running" } else { "stopped" }.into()],
            Old::Reg { key, name, val } => {
                let v = match val {
                    Val::Missing => "missing".into(),
                    Val::Dword(d) => format!("dword:{d}"),
                    Val::Bin(b) => format!("bin:{}", b.iter().map(|x| format!("{x:02x}")).collect::<String>()),
                    Val::Text(_) | Val::Other => return Err("this value has a type that cannot be saved".into()),
                };
                vec!["reg".into(), self.id.clone(), key.clone(), name.clone(), v]
            }
            Old::NoKey { key } => vec!["nokey".into(), self.id.clone(), key.clone(), "-".into(), "-".into()],
            Old::Swap { name, sid, fresh, hides } => vec!["swap".into(), self.id.clone(), name.clone(), sid.clone(), SWAP_NOTES[usize::from(*fresh) + 2 * usize::from(*hides)].into()],
        };
        if f.iter().any(|x| x.chars().any(char::is_control)) {
            return Err("the name has characters that cannot be saved".into());
        }
        Ok(f.join("\t"))
    }

    /// None for a damaged line and for anything SaveMem never changes: a planted undo file must not be able to do more.
    fn parse(l: &str) -> Option<Entry> {
        let f: Vec<&str> = l.split('\t').collect();
        let [kind, id, a, b, c] = f[..] else { return None };
        let old = match kind {
            "service" if catalog::known_service(a) && START_MODES.contains(&b) => {
                Old::Service { name: a.into(), start: b.into(), running: match c { "running" => true, "stopped" => false, _ => return None } }
            }
            "reg" => {
                let val = match c.split_once(':') {
                    None if c == "missing" => Val::Missing,
                    Some(("dword", d)) => Val::Dword(d.parse().ok()?),
                    Some(("bin", h)) => Val::Bin(unhex(h)?),
                    _ => return None,
                };
                let ok = match &val {
                    Val::Dword(_) => catalog::known_setting_value(a, b),
                    Val::Bin(_) => catalog::known_startup_key(a),
                    _ => catalog::known_setting_value(a, b) || catalog::known_startup_key(a),
                } || (!matches!(val, Val::Bin(_)) && swap::known_value(a, b));
                if !ok {
                    return None;
                }
                Old::Reg { key: a.into(), name: b.into(), val }
            }
            "nokey" if b == "-" && c == "-" && swap::known_key(a) => Old::NoKey { key: a.into() },
            "swap" if swap::find(a).is_some() && swap::valid_sid(b) => {
                let n = SWAP_NOTES.iter().position(|x| *x == c)?;
                Old::Swap { name: a.into(), sid: b.into(), fresh: n & 1 == 1, hides: n & 2 == 2 }
            }
            _ => return None,
        };
        Some(Entry { id: id.into(), old })
    }
}

fn unhex(h: &str) -> Option<Vec<u8>> {
    if !h.is_ascii() || !h.len().is_multiple_of(2) || h.len() > 512 {
        return None;
    }
    (0..h.len()).step_by(2).map(|i| u8::from_str_radix(&h[i..i + 2], 16).ok()).collect()
}

pub fn load(p: &Path) -> Result<Vec<Entry>, String> {
    let text = match fs::read_to_string(p) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(format!("cannot read the undo file {}: {e}", p.display())),
    };
    text.lines().enumerate()
        .map(|(i, l)| Entry::parse(l).ok_or_else(|| format!("line {} of the undo file {} is damaged; nothing was changed", i + 1, p.display())))
        .collect()
}

/// Writes a new file and swaps it in, so a crash leaves the old file or the new one, never half of one.
pub fn save(p: &Path, entries: &[Entry]) -> Result<(), String> {
    let err = |e: io::Error| format!("cannot write the undo file {}: {e}", p.display());
    if entries.is_empty() {
        return match fs::remove_file(p) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(err(e)),
            _ => Ok(()),
        };
    }
    let mut text = String::new();
    for e in entries {
        text += &e.line()?;
        text.push('\n');
    }
    if let Some(d) = p.parent() {
        fs::create_dir_all(d).map_err(err)?;
    }
    let tmp = p.with_extension("new");
    let mut f = fs::File::create(&tmp).map_err(err)?;
    f.write_all(text.as_bytes()).and_then(|_| f.sync_all()).map_err(err)?;
    drop(f);
    fs::rename(&tmp, p).map_err(err)
}
