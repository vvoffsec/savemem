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

It leaves these alone on purpose: Windows Update, Defender and memory integrity, SysMain and drivers.
SaveMem itself removes no apps, has no updater and doesn't use the internet. The [lighter versions](#lighter-versions) can go online
in two cases, listed there.

## Lighter versions

SaveMem can also swap a part of Windows for one that [WinRust](https://github.com/HuhDept/WinRust) rebuilt in Rust. Open the tab
**Lighter versions**, choose **Swap in** and confirm. You must be signed in as an administrator of the PC. Nothing of Windows is
deleted, and **Swap back** brings the original back.

| | File search | Taskbar, desktop and File Explorer (experimental) |
|---|---|---|
| You get | A small search window: press Alt+Space and type a file name | A lighter taskbar, Start menu, desktop and file manager from your next sign-in. Folders open in the new file manager right away |
| You lose | The search in Start and on the taskbar, for everyone who uses the PC. Only you get the new one, and it doesn't look on USB sticks or network drives. Searching inside files and mail gets slower or finds less | Add-ons for the Windows taskbar or desktop, such as Fences and StartAllBack. Some Windows features look different or are missing |
| Memory saved in a test | About 75 MB | About 10 to 15 MB, or about 85 MB together with the search |

The tests ran on clean Windows 11 virtual machines with 8 GB of memory. WinRust's search keeps a list of all your file names in
memory, so you save less if you have many files.

**The desktop swap is experimental.** It hasn't been tested on Windows 10, or with games, several screens, sleep or several
users. In one early test the PC was off after the restart that followed the swap. It didn't happen again, and we don't know why.
Save your work before you sign out, and keep SaveMem.exe, because you need it to swap back.

If the taskbar doesn't come up, sign out and in again. If that doesn't help, press Ctrl+Shift+Esc, choose **Run new task**, open
SaveMem.exe and choose **Swap back**.

Good to know:

- The search starts with Windows, and the part that reads the file names runs with system rights. SaveMem turns Windows
  Search off only after the new one has answered. If it doesn't answer within three minutes, everything stays as it was.
- Only the person who swapped the desktop can swap it back.
- When you swap the last part back, the settings and history that WinRust's programs saved are deleted, unless you used WinRust
  before. What you made yourself stays, such as add-ons, notes, registry backups, screenshots and recordings. So does what you
  changed in Windows through them, such as the wallpaper.
- WinRust's programs go online in two cases: to upload a screenshot if you choose that, and to ask a Microsoft address whether a
  Wi-Fi network needs a sign-in, while the Wi-Fi panel is open without internet.
- WinRust's store for add-ons is left out. Don't install WinRust itself over a swapped part, or SaveMem can't swap it back.

## How much memory you get back

- The numbers are each program's private working set, the same number that Task Manager shows for a process.
- "up to" means that the program also does something else, so you get back less than that.
- "Not known" means that SaveMem can't tell in advance. To find out, compare two snapshots (see below).
- Windows uses free memory to speed things up, so more free memory doesn't always make a PC faster. It helps most when memory
  is nearly full.

## How undo works

SaveMem saves the old value before each change, in `C:\Program Files\SaveMem\undo.txt` (whole PC) and
`%LOCALAPPDATA%\SaveMem\undo.txt` (your startup apps). Keep these files until you have turned everything back on and swapped
everything back. Undo only touches items on SaveMem's own list, whatever the files say. Empty registry keys can stay behind.

## Command line

`savemem-cli.exe` does the same without a window. Changes to the whole PC need a terminal opened as administrator.

| Command | What it does |
|---|---|
| `savemem-cli report` | Shows the report and changes nothing |
| `savemem-cli off` | Lists the names you can use |
| `savemem-cli off <name>...` | Shows what would change. Add `--yes` to do it |
| `savemem-cli swap [<name>]` | Shows the parts you can swap, or what a swap changes. Add `--yes` to do it |
| `savemem-cli undo [<name>...]` | Turns everything back on and swaps everything back, or only the names given |
| `savemem-cli status` | Shows what SaveMem has turned off or swapped |
| `savemem-cli snapshot <file>` | Saves the memory use to a file |
| `savemem-cli compare <a> <b>` | Compares two snapshots |

## Build

You need [Rust](https://rustup.rs) 1.95 or later.

    cargo test
    cargo build --release                                  # on Windows
    cargo build --release --target x86_64-pc-windows-gnu   # on Linux, with mingw-w64

To include the lighter versions, run `parts/build.ps1` on Windows first, and set `SAVEMEM_PARTS` to the full path of
`parts/out` when you build SaveMem. The script fetches a fixed version of WinRust's source and builds it with the small changes in
`parts/winrust.patch`, which [NOTICE](NOTICE) lists.

On Linux, `cargo run` opens the window with example data, which is handy for working on the look in `ui/`.

To publish a version, change `version` in `Cargo.toml` and push a tag such as `v0.3.0`. GitHub builds it and drafts a release.

## License

MIT or Apache 2.0, whichever you prefer. SaveMem is built from [WinRust](https://github.com/HuhDept/WinRust); see [NOTICE](NOTICE).

<a href="https://slint.dev"><img src="docs/made-with-slint.png" alt="Made with Slint" height="80"></a>
