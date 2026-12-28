//! Where all the memory in use goes. The parts always add up to what Windows calls "in use". No Windows calls here.
use crate::report::{Proc, mb};
use std::{collections::HashMap, fmt::Write};

/// What `win_memory` could measure. 0 = nothing, or Windows did not tell.
#[derive(Default)]
pub struct Measured {
    /// Files and shared memory by process. What they share is split between them.
    pub files: HashMap<u32, u64>,
    /// What four or more programs share, counted once. It is mostly parts of Windows.
    pub common: u64,
    pub pools: u64,
    pub drivers: u64,
    pub cache: u64,
    /// Windows' records of which memory is where.
    pub tables: u64,
    /// What drivers took for themselves. It can overlap with `graphics`, so it is only mentioned.
    pub held: u64,
    pub graphics: u64,
    pub unsaved: u64,
}

#[derive(Debug, PartialEq)]
pub struct Part { pub title: &'static str, pub detail: String, pub bytes: u64 }

#[derive(Debug, PartialEq)]
pub struct Program { pub name: String, pub processes: usize, pub bytes: u64, /** The part of `bytes` that is files and shared memory. */ pub files: u64 }

impl Program {
    /// Says how many processes it has, and when much of its memory is files.
    pub fn note(&self) -> String {
        let mut n = vec![];
        if self.processes > 1 {
            n.push(format!("{} processes", self.processes));
        }
        if self.files >= 100 << 20 && self.files * 4 >= self.bytes {
            n.push(format!("{} is open files", mb(self.files)));
        }
        n.join(", ")
    }
}

#[derive(Default)]
pub struct Breakdown {
    /// Largest first, except for what is left over.
    pub parts: Vec<Part>,
    /// Largest first. They add up to the part called "Programs".
    pub programs: Vec<Program>,
}

/// Windows keeps compressed memory in a process of its own. It belongs to other programs.
fn compressed(p: &Proc) -> bool {
    ["MemCompression", "Memory Compression"].contains(&p.name.as_str())
}

pub fn breakdown(used: u64, procs: &[Proc], m: &Measured) -> Breakdown {
    let mut by_name: HashMap<String, Program> = HashMap::new();
    for p in procs.iter().filter(|p| !compressed(p)) {
        let e = by_name.entry(p.name.to_lowercase()).or_insert(Program { name: p.name.clone(), processes: 0, bytes: 0, files: 0 });
        let files = m.files.get(&p.pid).copied().unwrap_or(0);
        e.processes += 1;
        e.files += files;
        e.bytes += p.private + files;
    }
    let mut programs: Vec<Program> = by_name.into_values().collect();
    programs.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.name.cmp(&b.name)));

    // The numbers are read one after the other while the PC works, and a few can overlap. No part gets more than what is left.
    let mut left = used;
    let mut take = |b: u64| { let b = b.min(left); left -= b; b };
    let mut parts = vec![];
    let mut add = |title, bytes, detail: String| if bytes > 0 { parts.push(Part { title, detail, bytes }) };
    let own = take(programs.iter().map(|p| p.bytes).sum());
    add("Programs", own, "Everything that is running, open or in the background. The list is below.".into());
    add("Compressed memory", take(procs.iter().filter(|p| compressed(p)).map(|p| p.private.max(p.working)).sum()),
        "Memory your programs haven't used for a while, packed smaller by Windows.".into());
    add("Shared by many programs", take(m.common), "Parts of Windows that most programs use, counted once.".into());
    let (lists, drivers, cache) = (take(m.pools + m.tables), take(m.drivers), take(m.cache));
    add("Windows core", lists + drivers + cache, format!("{} for its own lists, {} for drivers and {} for files it works with.", mb(lists), mb(drivers), mb(cache)));
    add("Waiting to be saved", take(m.unsaved), "Changed memory that Windows still has to write to the disk.".into());
    add("Graphics", take(m.graphics), "Normal memory that the graphics chip borrows.".into());
    parts.sort_by_key(|p| std::cmp::Reverse(p.bytes));
    if left > 0 {
        let held = m.held.min(left);
        let detail = if held > 0 { format!("Drivers hold up to {} of it. The rest can be files of Windows services and small records about each program.", mb(held)) } else { "Memory held by drivers, files of Windows services and small records about each program.".into() };
        parts.push(Part { title: "Everything else", detail, bytes: left });
    }
    Breakdown { parts, programs }
}

pub fn render(b: &Breakdown) -> String {
    let mut s = String::from("WHERE IT GOES\n");
    for p in &b.parts {
        let _ = writeln!(s, "  {:>8}  {}\n            {}", mb(p.bytes), p.title, p.detail);
    }
    s += "\nBIGGEST PROGRAMS\n";
    for p in b.programs.iter().take(15) {
        let _ = writeln!(s, "  {:>8}  {}{}", mb(p.bytes), p.name, match p.note() { n if n.is_empty() => n, n => format!("  ({n})") });
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p(pid: u32, name: &str, private: u64, working: u64) -> Proc { Proc { pid, name: name.into(), private, working } }

    #[test]
    fn the_parts_add_up() {
        let procs = [p(1, "llama.exe", 100, 5000), p(2, "a.exe", 300, 900), p(3, "A.exe", 200, 400), p(4, "MemCompression", 10, 700)];
        let m = Measured { files: HashMap::from([(1, 4800), (3, 50)]), common: 90, pools: 500, drivers: 40, cache: 60, tables: 20, held: 5000, graphics: 1000, unsaved: 30 };
        let b = breakdown(9000, &procs, &m);
        assert_eq!(b.parts.iter().map(|p| p.bytes).sum::<u64>(), 9000);
        assert_eq!(b.programs[0], Program { name: "llama.exe".into(), processes: 1, bytes: 4900, files: 4800 });
        assert_eq!((b.programs[1].processes, b.programs[1].bytes, b.programs.len()), (2, 550, 2));
        let part = |t| b.parts.iter().find(|p| p.title == t).map(|p| p.bytes);
        assert_eq!((part("Programs"), part("Compressed memory"), part("Windows core")), (Some(5450), Some(700), Some(620)));
        assert_eq!(b.parts.last().map(|p| (p.title, p.bytes)), Some(("Everything else", 9000 - 5450 - 700 - 90 - 620 - 30 - 1000)));
    }

    #[test]
    fn the_parts_never_exceed_what_is_in_use() {
        let m = Measured { pools: 600, graphics: 900, unsaved: 50, ..Default::default() };
        let b = breakdown(1000, &[p(1, "a.exe", 700, 700)], &m);
        assert_eq!(b.parts.iter().map(|p| (p.title, p.bytes)).collect::<Vec<_>>(), [("Programs", 700), ("Windows core", 300)]);
    }
}
