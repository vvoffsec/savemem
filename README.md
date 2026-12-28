# SaveMem

See what uses memory on your Windows PC, turn off what you don't need, and turn it back on whenever you like.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/savemem-dark.png">
  <img src="docs/savemem.png" alt="The SaveMem window: a map of the PC's memory made of small squares, and a list of items with a checkbox, what you lose, and how much memory each one uses">
</picture>

*The numbers in the picture are examples.*

> **SaveMem is new.** Every build is tested on GitHub's Windows Server machines, but it hasn't been tried on many everyday
> Windows 10 and 11 PCs yet. Create a restore point first, and please [open an issue](../../issues) if something looks wrong.

## Use it

1. Download `SaveMem.exe` from [Releases](../../releases) and open it. There is nothing to install.
2. Tick what you don't need. Each item says what you lose and how much memory it uses.
3. Choose **Turn off**, check the list, and confirm. Windows asks for permission when a change affects the whole PC.
4. To go back, open **Turned off** and choose **Turn back on**.

The file isn't signed, so Windows may say that it doesn't know the publisher. You can [build it yourself](#build) instead.

The squares at the top are your PC's memory. Point at an item to see how many squares it takes. What you tick turns green, and
the squares shrink to dots when that memory is free again. If you switch off **Animation effects** in the Windows settings,
SaveMem doesn't animate either.

**Where it goes** splits all the memory in use into parts: your programs, Windows itself, compressed memory, graphics and so on. The
parts add up to the number at the top. Programs count the files they have open too, such as an AI model, so a number can be higher
than in Task Manager.

## What it can turn off

- 18 Windows services, such as telemetry, Windows Search, printing and Xbox services. You only see the ones that are on.
- Widgets, Edge and Store apps running in the background, and the separate process for each service.
- Apps that open by themselves when you sign in.

It leaves these alone on purpose: Windows Update, Defender and memory integrity, SysMain, drivers and the desktop.
SaveMem removes no apps, has no updater and doesn't use the internet.

## How much memory you get back

- The numbers are each program's private working set, the same number that Task Manager shows for a process.
- "up to" means that the program also does something else, so you get back less than that.
- "Not known" means that SaveMem can't tell in advance. To find out, compare two snapshots (see below).
- Windows uses free memory to speed things up, so more free memory doesn't always make a PC faster. It helps most when memory
  is nearly full.

## How undo works

SaveMem saves the old value before each change, in `C:\Program Files\SaveMem\undo.txt` (whole PC) and
`%LOCALAPPDATA%\SaveMem\undo.txt` (your startup apps). Keep these files until you have turned everything back on. Undo only
touches items on SaveMem's own list, whatever the files say. Empty registry keys can stay behind.

## Command line

`savemem-cli.exe` does the same without a window. Changes to the whole PC need a terminal opened as administrator.

| Command | What it does |
|---|---|
| `savemem-cli report` | Shows the report and changes nothing |
| `savemem-cli off` | Lists the names you can use |
| `savemem-cli off <name>...` | Shows what would change. Add `--yes` to do it |
| `savemem-cli undo [<name>...]` | Turns everything back on, or only the names given |
| `savemem-cli status` | Shows what SaveMem has turned off |
| `savemem-cli snapshot <file>` | Saves the memory use to a file |
| `savemem-cli compare <a> <b>` | Compares two snapshots |

## Build

You need [Rust](https://rustup.rs) 1.95 or later.

    cargo test
    cargo build --release                                  # on Windows
    cargo build --release --target x86_64-pc-windows-gnu   # on Linux, with mingw-w64

On Linux, `cargo run` opens the window with example data, which is handy for working on the look in `ui/`.

To publish a version, change `version` in `Cargo.toml` and push a tag such as `v0.3.0`. GitHub builds it and drafts a release.

## License

MIT or Apache 2.0, whichever you prefer. SaveMem is built from [WinRust](https://github.com/HuhDept/WinRust); see [NOTICE](NOTICE).

<a href="https://slint.dev"><img src="docs/made-with-slint.png" alt="Made with Slint" height="80"></a>
