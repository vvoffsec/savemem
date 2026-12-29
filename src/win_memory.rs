//! Measures the memory that no program's own number shows. Everything here only reads, and works without administrator rights.
use crate::{breakdown::Measured, report::Proc, win::NtQuerySystemInformation};
use std::{hash::{DefaultHasher, Hash, Hasher}, ptr::{null, null_mut}};
use windows_sys::Win32::{
    Foundation::*,
    System::{Memory::*, Performance::*, ProcessStatus::*, Threading::*},
};

const PAGE: u64 = 4096;

pub fn measure(procs: &[Proc]) -> Measured {
    let mut m = Measured::default();
    files(procs, &mut m);
    kernel(&mut m);
    counters(&mut m);
    m
}

struct Process(HANDLE);
impl Drop for Process {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// Fills `buf` with the working set of a process, one entry per page from 1 on, and says how many there are.
fn pages(h: &Process, buf: &mut Vec<usize>) -> Option<usize> {
    // The process keeps running, so there may be more the next time.
    for _ in 0..4 {
        if unsafe { QueryWorkingSet(h.0, buf.as_mut_ptr().cast(), size_of_val(&buf[..]) as u32) } != 0 {
            return Some(buf[0].min(buf.len() - 1));
        }
        if unsafe { GetLastError() } != ERROR_BAD_LENGTH {
            return None;
        }
        let need = buf[0] + buf[0] / 8 + 1024;
        if need > buf.len() {
            buf.resize(need, 0);
        }
    }
    None
}

/// Files that programs have open, such as their own code or an AI model, and memory they share. Windows leaves these out of the
/// number that Task Manager shows. Processes of other users and of Windows itself can't be read without more rights.
fn files(procs: &[Proc], m: &mut Measured) {
    let mut buf = vec![0usize; 1 << 16];
    let mut used = vec![];
    for (i, p) in procs.iter().enumerate() {
        // Windows' sign-in process holds passwords. Security programs rightly dislike anyone who opens it.
        if !p.name.eq_ignore_ascii_case("lsass.exe") {
            shared(p, i as u32, &mut buf, &mut used);
        }
    }
    let program: Vec<usize> = procs.iter().map(|p| procs.iter().position(|q| q.name.eq_ignore_ascii_case(&p.name)).unwrap_or(0)).collect();
    let (own, common) = split(&mut used, &program);
    m.files = procs.iter().zip(own).filter(|(_, b)| *b > 0).map(|(p, b)| (p.pid, b)).collect();
    m.common = common;
}

/// Adds (which page, which process) for every file or shared page that a process has in memory. Windows has a count of the processes
/// that share a page, but on a Windows 11 PC it was 7 for every page. So this finds out which pages are the same.
fn shared(p: &Proc, who: u32, buf: &mut Vec<usize>, used: &mut Vec<(u64, u32)>) {
    let h = Process(unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, 0, p.pid) });
    if h.0.is_null() {
        return;
    }
    let Some(n) = pages(&h, buf) else { return };
    let list = &mut buf[1..=n];
    list.sort_unstable_by_key(|p| p >> 12);
    let (mut end, mut base, mut id) = (0, 0, None);
    // bit 8: the page can be shared, bits 12 and up: its place
    for place in list.iter().filter(|p| *p >> 8 & 1 == 1).map(|p| p & !0xFFF) {
        if place >= end {
            let mut r = MEMORY_BASIC_INFORMATION::default();
            if unsafe { VirtualQueryEx(h.0, place as *const _, &mut r, size_of_val(&r)) } == 0 {
                continue;
            }
            end = r.BaseAddress as usize + r.RegionSize;
            if base != r.AllocationBase as usize {
                base = r.AllocationBase as usize;
                id = Some(match r.Type {
                    MEM_IMAGE => hash(&("program", base)), // at the same place in every process
                    _ => match file_at(&h, place) {
                        Some(file) => hash(&("file", file)),
                        // Memory without a name, shared by the processes of one program. Pieces of the same size count as the same.
                        None => hash(&("memory", p.name.to_lowercase(), r.RegionSize)),
                    },
                });
            }
        }
        if let Some(id) = id {
            used.push((hash(&(id, place - base)), who));
        }
    }
}

fn hash(x: &impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    x.hash(&mut h);
    h.finish()
}

fn file_at(h: &Process, place: usize) -> Option<Vec<u16>> {
    let mut name = [0u16; 512];
    let n = unsafe { GetMappedFileNameW(h.0, place as *const _, name.as_mut_ptr(), name.len() as u32) } as usize;
    (n > 0).then(|| name[..n].to_vec())
}

/// Splits each page between the processes that use it. The bytes for each process, and of the pages that many programs use.
/// `program` says which processes belong together.
fn split(used: &mut Vec<(u64, u32)>, program: &[usize]) -> (Vec<u64>, u64) {
    used.sort_unstable();
    used.dedup(); // the same file twice in one process
    let (mut own, mut common) = (vec![0u64; program.len()], 0);
    let mut programs = vec![];
    for page in used.chunk_by(|a, b| a.0 == b.0) {
        programs.clear();
        for (_, who) in page {
            let p = program[*who as usize];
            if !programs.contains(&p) {
                programs.push(p);
            }
            if programs.len() > 3 {
                break;
            }
        }
        if programs.len() > 3 {
            common += PAGE;
        } else {
            page.iter().for_each(|(_, who)| own[*who as usize] += PAGE / page.len() as u64);
        }
    }
    (own, common)
}

/// The memory of Windows itself, from SYSTEM_PERFORMANCE_INFORMATION. Older versions of Windows know less of it.
fn kernel(m: &mut Measured) {
    let mut b = [0u64; 0x178 / 8];
    let size = |b: &mut [u64]| unsafe { NtQuerySystemInformation(2, b.as_mut_ptr().cast(), size_of_val(b) as u32, &mut 0) };
    if size(&mut b) < 0 && size(&mut b[..0x138 / 8]) < 0 {
        return;
    }
    let at = |offset: usize| (b[offset / 8] >> (offset % 8 * 8) & 0xFFFF_FFFF) * PAGE;
    m.pools = at(0x74) + at(0xA8); // nonpaged, and the paged part that is in memory
    m.drivers = at(0x8C) + at(0xAC);
    m.cache = at(0xA4);
    m.tables = at(0x160) + at(0x168); // its list of all memory, and its own page tables
    m.held = at(0x158) + at(0x170);
}

/// Windows' performance counters, by their English names. A counter that this PC does not have stays 0.
fn counters(m: &mut Measured) {
    unsafe {
        let mut q = null_mut();
        if PdhOpenQueryW(null(), 0, &mut q) != 0 {
            return;
        }
        let add = |path: &str| {
            let path: Vec<u16> = path.encode_utf16().chain([0]).collect();
            let mut c = null_mut();
            (PdhAddEnglishCounterW(q, path.as_ptr(), 0, &mut c) == 0).then_some(c)
        };
        let (unsaved, graphics) = (add(r"\Memory\Modified Page List Bytes"), add(r"\GPU Adapter Memory(*)\Shared Usage"));
        if PdhCollectQueryData(q) == 0 {
            m.unsaved = unsaved.map_or(0, |c| sum(c));
            m.graphics = graphics.map_or(0, |c| sum(c));
        }
        PdhCloseQuery(q);
    }
}

unsafe fn sum(c: PDH_HCOUNTER) -> u64 {
    let (mut len, mut n) = (0, 0);
    unsafe {
        if PdhGetFormattedCounterArrayW(c, PDH_FMT_LARGE, &mut len, &mut n, null_mut()) != PDH_MORE_DATA {
            return 0;
        }
        let mut buf = vec![0u64; (len as usize).div_ceil(8)];
        let items = buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        if PdhGetFormattedCounterArrayW(c, PDH_FMT_LARGE, &mut len, &mut n, items) != 0 {
            return 0;
        }
        std::slice::from_raw_parts(items, n as usize).iter().filter(|i| i.FmtValue.CStatus <= 1).map(|i| i.FmtValue.Anonymous.largeValue.max(0) as u64).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_page_counts_once() {
        let mut used = vec![(1, 0), (1, 0), (2, 0), (2, 1)]; // one that only the first process has, twice, and one that two share
        used.extend((0..8).map(|who| (3, who))); // one that every program has
        used.extend((8..16).map(|who| (4, who))); // one that a program with eight processes keeps to itself
        let program: Vec<usize> = (0..16).map(|p| p.min(8)).collect();
        let (own, common) = split(&mut used, &program);
        assert_eq!((own[0], own[1], common), (PAGE + PAGE / 2, PAGE / 2, PAGE));
        assert_eq!((own[2..8].iter().sum::<u64>(), own[8..].iter().sum()), (0, PAGE));
    }
}
