# Runs the real programs on GitHub's Windows machine, which is deleted afterwards. Don't run this on your own PC.
$ErrorActionPreference = 'Stop'
if (-not $env:GITHUB_ACTIONS) { throw 'This script is only for the automatic builds.' }
$cli = "$PWD/target/release/savemem-cli.exe"
function Check($ok, $what) { if (-not $ok) { throw "FAILED: $what" }; "ok: $what" }
function Invoke-SaveMem { & $cli @args; Check ($LASTEXITCODE -eq 0) "savemem-cli $args" }

# This machine has the Visual C++ files, but a clean Windows doesn't.
foreach ($exe in 'SaveMem', 'savemem-cli') {
    $text = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes("$PWD/target/release/$exe.exe"))
    Check ($text -notmatch '(?i)vcruntime\d+\.dll') "$exe runs without the Visual C++ files"
}

$policy = 'HKLM:\SOFTWARE\Policies\Microsoft\Windows\AppPrivacy'
$listed = [regex]::Matches((Get-Content src/catalog.rs -Raw), '(?m)^    svc\("(\w+)"') | ForEach-Object { $_.Groups[1].Value }
Check ($listed.Count -eq 18) 'found the services that SaveMem handles'
function Look {
    "store-background=$((Get-ItemProperty $policy -ErrorAction Ignore).LetAppsRunInBackground)"
    foreach ($n in $listed) { "$n=$((Get-Service $n -ErrorAction Ignore).StartType)" }
}
Invoke-SaveMem report

# A startup app and a running service that this machine surely has.
New-ItemProperty HKCU:\Software\Microsoft\Windows\CurrentVersion\Run -Name TryIt -Value 'C:\nowhere\tryit.exe' -Force | Out-Null
Set-Service Spooler -StartupType Automatic; Start-Service Spooler
$before = Look
$names = 'Spooler', 'store-background', 'startup:TryIt'

Invoke-SaveMem off @names
Check (-not (Compare-Object $before (Look))) 'without --yes nothing changes'

Invoke-SaveMem off @names --yes
Check ((Get-Service Spooler).StartType -eq 'Disabled') 'the service is disabled'
Check ((Get-Service Spooler).Status -eq 'Stopped') 'the service is stopped'
Check ((Get-ItemProperty $policy).LetAppsRunInBackground -eq 2) 'the setting is off'
Invoke-SaveMem status

Invoke-SaveMem undo
$diff = Compare-Object $before (Look)
$diff | Out-String | Write-Host
Check (-not $diff) 'undo put everything back'

# WinRust's search and desktop in place of the Windows ones, and back.
$programs = 'rs', 'rs-launcher', 'topbar', 'reshell', 'rust-explorer', 'rs-shell'
function Look-Swaps {
    "WSearch=$((Get-Service WSearch -ErrorAction Ignore).StartType)"
    "restart=$((Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon').AutoRestartShell)"
    foreach ($f in 'rs-search', 'topbar', 'rust-explorer') { "$f=$(Test-Path "$env:ProgramFiles\$f")" }
    foreach ($d in $env:APPDATA, $env:LOCALAPPDATA) { "saved=$((Get-ChildItem $d | Where-Object Name -match '^(WinRust|rs-|reshell|rust-explorer|topbar)').Name)" }
    "tasks=$((Get-ScheduledTask | Where-Object TaskName -match '^(rs-|topbar$|reshell$)').TaskName)"
}
$before = Look-Swaps
Invoke-SaveMem swap swap-search --yes
Check (@(Get-Process rs, rs-launcher -ErrorAction Ignore).Count -ge 2) "WinRust's search is running"
Invoke-SaveMem swap swap-desktop --yes # it would start at the next sign-in
Check (@(Get-ScheduledTask topbar, reshell, rs-overlay).Count -eq 3) "WinRust's desktop is set up"
Invoke-SaveMem undo
Check (-not (Get-Process $programs -ErrorAction Ignore)) "WinRust's programs are gone"
$diff = Compare-Object $before (Look-Swaps)
$diff | Out-String | Write-Host
Check (-not $diff) 'the Windows parts are back as they were'

# The window opens and stays open.
$app = Start-Process "$PWD/target/release/SaveMem.exe" -PassThru
Start-Sleep 8
Check (-not $app.HasExited) 'the window is open'
$app.Refresh(); "The window uses $([int]($app.PrivateMemorySize64 / 1MB)) MB"
$cpu = $app.TotalProcessorTime; Start-Sleep 5; $app.Refresh()
"While idle for 5 seconds it used $([int]($app.TotalProcessorTime - $cpu).TotalMilliseconds) ms of processor time"
$app.Kill()
