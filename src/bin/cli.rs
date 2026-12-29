//! The command line version.
#[cfg(not(windows))]
fn main() {
    eprintln!("SaveMem runs on Windows only");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    std::process::exit(app::run());
}

#[cfg(windows)]
mod app {
    use savemem::{breakdown::breakdown, catalog, engine::Off, ops::{self, Scan, SwapState}, report::{self, Item, When}, win, win_memory};
    use std::{fs, io::{self, BufRead, Write}};

    const HELP: &str = "SaveMem: shows what uses memory, turns off what you pick, and can turn it back on.

  savemem-cli                    the report, then asks what to turn off
  savemem-cli report             only the report; changes nothing
  savemem-cli off <name>...      shows what would change; add --yes to do it
  savemem-cli undo [<name>...]   turns everything on and swaps everything back, or only the names given
  savemem-cli swap [<name>]      swaps a part of Windows for WinRust's; add --yes to do it
  savemem-cli status             what SaveMem has turned off or swapped
  savemem-cli snapshot <file>    saves the memory use to a file
  savemem-cli compare <a> <b>    compares two snapshots

`savemem-cli off` without a name lists the names.";

    pub fn run() -> i32 {
        win::utf8_console();
        let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        let r = match a[..] {
            [] => ask(),
            ["report"] => ops::scan().map(|s| print!("{}", text(&s))),
            ["off", ref names @ ..] => off(names),
            ["undo", ref names @ ..] => undo(&names.iter().map(|s| s.to_string()).collect::<Vec<_>>()),
            ["swap", ref names @ ..] => swap(names),
            ["status"] => status(),
            ["snapshot", file] => snapshot(file),
            ["compare", x, y] => read(x).and_then(|x| report::compare(&x, &read(y)?)).map(|s| print!("{s}")),
            ["help" | "--help" | "-h" | "/?"] => { println!("{HELP}"); Ok(()) }
            _ => { eprintln!("{HELP}"); return 2 }
        };
        if let Err(e) = &r {
            eprintln!("\nERROR: {e}");
        }
        if a.is_empty() && win::own_console() {
            line("\nPress Enter to close.");
        }
        r.is_err() as i32
    }

    fn text(s: &Scan) -> String {
        let b = breakdown(s.totals.used(), &s.procs, &win_memory::measure(&s.procs));
        report::render(&s.totals, &b, &s.items, s.admin)
    }

    fn line(prompt: &str) -> String {
        print!("{prompt} ");
        let _ = io::stdout().flush();
        let mut s = String::new();
        let _ = io::stdin().lock().read_line(&mut s);
        s.trim().to_string()
    }

    fn ask() -> Result<(), String> {
        let s = ops::scan()?;
        print!("{}", text(&s));
        if !s.admin {
            println!("\nItems marked [administrator] need a right click > Run as administrator.");
        }
        let picked = loop {
            let l = line("\nType the numbers to turn off (for example 1,3), U to turn everything back on, or press Enter to change nothing:");
            if l.is_empty() {
                return Ok(());
            }
            if l.eq_ignore_ascii_case("u") {
                return if line("Turn everything back on? Type YES:") == "YES" { undo(&[]) } else { Ok(()) };
            }
            match report::pick(&l, s.items.len()) {
                Ok(v) if !v.is_empty() => break v,
                Ok(_) => {}
                Err(e) => println!("{e}"),
            }
        };
        let items: Vec<&Item> = picked.iter().map(|&i| &s.items[i]).collect();
        plan(&items);
        if line("\nType YES to do this:") != "YES" {
            println!("Nothing was changed.");
            return Ok(());
        }
        apply(&items)
    }

    fn off(names: &[&str]) -> Result<(), String> {
        let yes = names.contains(&"--yes");
        let s = ops::scan()?;
        let mut items: Vec<&Item> = vec![];
        for n in names.iter().filter(|n| **n != "--yes") {
            let i = s.items.iter().find(|i| i.id.eq_ignore_ascii_case(n)).ok_or(format!("\"{n}\" is not on, or SaveMem does not handle it (nothing was changed)"))?;
            if !items.iter().any(|x| x.id == i.id) {
                items.push(i);
            }
        }
        if items.is_empty() {
            println!("Names you can use:");
            s.items.iter().for_each(|i| println!("  {:<24} {}", i.id, i.title));
            return Ok(());
        }
        plan(&items);
        if !yes {
            println!("\nNothing was changed. Add --yes to do this.");
            return Ok(());
        }
        apply(&items)
    }

    fn plan(items: &[&Item]) {
        println!("\nThis will turn off:");
        for i in items {
            let when = match i.when { When::Now => "now", When::SignIn => "from the next sign-in", When::Restart => "after a restart" };
            println!("  {} ({when})\n      {}", i.title, i.loses);
        }
    }

    fn apply(items: &[&Item]) -> Result<(), String> {
        println!();
        let done = ops::turn_off(items);
        for o in &done {
            match (&o.result, o.freed) {
                (Ok(Off::Done), Some(b)) => println!("  OFF      {}: freed {}", o.title, report::mb(b)),
                (Ok(Off::Done), None) => println!("  OFF      {}", o.title),
                (Ok(Off::StillRunning), _) => println!("  OFF      {}: still running until the next restart", o.title),
                (Ok(Off::AlreadyOff), _) => println!("  ALREADY  {}", o.title),
                (Err(e), _) => println!("  FAILED   {}: {e}", o.title),
            }
        }
        if done.iter().any(|o| o.result == Ok(Off::StillRunning)) || items.iter().any(|i| i.when != When::Now) {
            println!("\nRestart the PC to get the full effect.");
        }
        println!("To turn it back on: savemem-cli undo");
        let failed = done.iter().filter(|o| o.result.is_err()).count();
        if failed > 0 { Err(format!("{failed} of {} not turned off", items.len())) } else { Ok(()) }
    }

    fn undo(ids: &[String]) -> Result<(), String> {
        let wanted = |id: &str| ids.is_empty() || ids.iter().any(|i| i.eq_ignore_ascii_case(id));
        let off = ops::turned_off()?;
        let (mut n, mut failed) = (0, 0);
        for machine in [false, true] {
            if !off.iter().any(|(id, m)| *m == machine && wanted(id)) {
                continue;
            }
            if machine && !win::is_admin() {
                return Err("some items need administrator rights: start SaveMem as administrator and undo again".into());
            }
            for u in ops::turn_on(ids, machine)? {
                n += 1;
                match u.result {
                    Ok(()) => println!("  ON       {}", catalog::title(&u.id)),
                    Err(e) => { failed += 1; println!("  FAILED   {}: {e}", catalog::title(&u.id)) }
                }
            }
        }
        if failed > 0 {
            return Err(format!("{failed} of {n} not turned back on; you can try again"));
        }
        println!("{}", if n == 0 { "There is nothing to turn back on." } else { "Done. Some things come back after a restart." });
        Ok(())
    }

    fn swap(names: &[&str]) -> Result<(), String> {
        let all = ops::swaps()?;
        if all.is_empty() {
            return Err("this copy of SaveMem was built without WinRust's programs".into());
        }
        let Some(n) = names.iter().find(|n| **n != "--yes") else {
            for v in &all {
                let state = match v.state {
                    SwapState::Windows => "Windows' own",
                    SwapState::Swapped => "swapped",
                    SwapState::Waiting => "swapped; starts at your next sign-in. If you have signed in since, it did not start",
                    SwapState::Stopped => "swapped, but it isn't running",
                };
                println!("  {:<14} {} ({state})\n{:17}Windows' own uses {} now, WinRust's {}", v.swap.id, v.swap.title, "", report::mb(v.windows), report::mb(v.winrust));
            }
            return Ok(());
        };
        let s = all.iter().find(|v| v.swap.id.eq_ignore_ascii_case(n)).ok_or(format!("SaveMem has no part named \"{n}\""))?.swap;
        println!("{}{}\n  {}\n  {}", s.title, if s.experimental { " (experimental)" } else { "" }, s.gains, s.loses);
        if !s.warning.is_empty() {
            println!("  {}", s.warning);
        }
        if !names.contains(&"--yes") {
            println!("\nNothing was changed. Add --yes to do this.");
            return Ok(());
        }
        println!("\nThis can take a few minutes.");
        ops::swap_in(s.id)?;
        println!("  SWAPPED  {}{}\nTo swap it back: savemem-cli undo {}", s.title, if s.when == When::SignIn { ". Sign out and in again to see it" } else { "" }, s.id);
        Ok(())
    }

    fn status() -> Result<(), String> {
        let off = ops::turned_off()?;
        println!("{}", if off.is_empty() { "SaveMem has not turned off or swapped anything." } else { "Turned off or swapped by SaveMem:" });
        off.iter().for_each(|(id, _)| println!("  {id:<24} {}", catalog::title(id)));
        Ok(())
    }

    fn snapshot(file: &str) -> Result<(), String> {
        let text = report::snapshot(&win::totals(), &ops::processes()?);
        let mut f = fs::OpenOptions::new().write(true).create_new(true).open(file).map_err(|e| format!("{file}: {e}"))?;
        f.write_all(text.as_bytes()).map_err(|e| format!("{file}: {e}"))?;
        println!("Saved to {file}.");
        Ok(())
    }

    fn read(f: &str) -> Result<String, String> {
        fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))
    }
}
