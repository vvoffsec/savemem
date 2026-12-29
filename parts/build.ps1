# Builds WinRust's programs for SaveMem's swaps from one fixed commit of its source, with the changes in winrust.patch:
# - The search and the Start menu don't lead to WinRust's store for add-ons and programs, or to its page for reporting problems.
# - The bar's settings don't check for a newer WinRust: its installer would break SaveMem's undo.
# - The bar doesn't call 1.1.1.1 and 8.8.8.8 when Windows says that there is no internet.
# WinRust's installer and updater are not built.
# Then build SaveMem with SAVEMEM_PARTS set to the output folder.
param(
    [ValidateSet('search', 'desktop', 'all')][string]$What = 'all',
    [string]$Out = "$PSScriptRoot\out",
    [string]$Source = "$PSScriptRoot\winrust"
)
$ErrorActionPreference = 'Stop'
$commit = '33af69fbe8c2be54bca36d1d724af5b771a8c561' # main on 2026-12-28, 377 commits after v0.9.0
# When you change the commit, also look at WinRust's .cargo/config.toml files: SaveMem's own config replaces their rustflags, because
# parts\winrust lies inside this repo. Now both only set crt-static.

function Check { if ($LASTEXITCODE) { throw "the last command ended with $LASTEXITCODE" } }

New-Item $Out, $Source -ItemType Directory -Force | Out-Null
$Out = Resolve-Path $Out
Push-Location $Source
try {
    git init -q; Check
    git config core.autocrlf false; Check # or the patch doesn't fit
    git fetch -q --depth 1 https://github.com/HuhDept/WinRust $commit; Check
    git checkout -q --force FETCH_HEAD; Check
    if ((git rev-parse HEAD) -ne $commit) { throw 'this is another commit than the fixed one' }
    git apply --unidiff-zero --whitespace=nowarn "$PSScriptRoot\winrust.patch"; Check
    if ($What -ne 'search') {
        cargo build --release --locked -p topbar -p reshell -p rust-explorer -p rs-shell; Check
        Copy-Item target\release\topbar.exe, target\release\reshell.exe, target\release\rust-explorer.exe, target\release\rs-shell.exe $Out
    }
    if ($What -ne 'desktop') {
        Set-Location plugins\rust-search
        cargo build --release --locked --bin rs --bin rs-launcher; Check
        Copy-Item target\release\rs.exe, target\release\rs-launcher.exe $Out
    }
} finally { Pop-Location }
Get-ChildItem $Out | Get-FileHash | Format-Table Hash, Path
