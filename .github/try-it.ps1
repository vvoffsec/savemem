# Runs the real programs on GitHub's Windows machine, which is deleted afterwards. Don't run this on your own PC.
$ErrorActionPreference = 'Stop'
if (-not $env:GITHUB_ACTIONS) { throw 'This script is only for the automatic builds.' }
$cli = "$PWD/target/release/savemem-cli.exe"
function Check($ok, $what) { if (-not $ok) { throw "FAILED: $what" }; "ok: $what" }
function Invoke-SaveMem { & $cli @args; Check ($LASTEXITCODE -eq 0) "savemem-cli $args" }

# This machine has the Visual C++ files, but a clean Windows doesn't.
# WinRust's programs are packed inside SaveMem, so they are looked at as they were before.
$parts = @(Get-ChildItem "$env:SAVEMEM_PARTS" -Filter *.exe | ForEach-Object FullName)
Check ($env:SAVEMEM_PARTS -and $parts.Count -eq 6) "found WinRust's programs"
foreach ($exe in @("$PWD/target/release/SaveMem.exe", $cli) + $parts) {
    $text = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($exe))
    Check ($text -notmatch '(?i)vcruntime\d+\.dll') "$(Split-Path $exe -Leaf) runs without the Visual C++ files"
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
# Whether the Windows taskbar hides itself: what Explorer says, and what it saved for the next sign-in.
function Get-AutoHide {
    if (-not ('SaveMemTest.Taskbar' -as [type])) {
        Add-Type -Namespace SaveMemTest -Name Taskbar -MemberDefinition '
            [StructLayout(LayoutKind.Sequential)] public struct Data { public uint size; public IntPtr window; public uint message, edge; public int left, top, right, bottom; public IntPtr param; }
            [DllImport("shell32.dll")] public static extern UIntPtr SHAppBarMessage(uint message, ref Data data);'
    }
    $d = New-Object 'SaveMemTest.Taskbar+Data'
    $d.size = [Runtime.InteropServices.Marshal]::SizeOf($d)
    $now = [SaveMemTest.Taskbar]::SHAppBarMessage(4, [ref]$d).ToUInt64() -band 1 # ABM_GETSTATE, ABS_AUTOHIDE
    $saved = (Get-ItemProperty HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StuckRects3 -ErrorAction Ignore).Settings
    "now=$now saved=$(if ($saved.Count -gt 8) { $saved[8] -band 1 } else { 0 })"
}
# What WinRust's programs save for the user and undo has to delete. It keeps what the user made or added with them ($kept).
$kept = 'mods', 'store', 'notepad-session', 'regedit-backups', 'registry-backups'
function Get-Left {
    foreach ($root in $env:ProgramData, $env:APPDATA, $env:LOCALAPPDATA) {
        foreach ($name in 'WinRust', 'rs-shell', 'rs-search', 'reshell', 'rust-explorer', 'topbar-taskband') {
            if (-not (Test-Path "$root\$name")) { continue }
            $in = @(Get-ChildItem "$root\$name" -Force)
            if ($name -in 'WinRust', 'rs-search' -and ($in | Where-Object Name -in $kept)) { $in | Where-Object Name -notin $kept | ForEach-Object FullName }
            else { "$root\$name" }
        }
    }
    "$env:TEMP\rx-drag.log" | Where-Object { Test-Path $_ }
    $shell = New-Object -ComObject WScript.Shell
    Get-ChildItem "$env:APPDATA\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar\*.lnk" -ErrorAction Ignore |
        Where-Object { $shell.CreateShortcut($_.FullName).TargetPath -match '\\rust-explorer\.exe$' } | ForEach-Object FullName
    Get-ChildItem $env:APPDATA -File | Where-Object Name -match '^(topbar-|winrust-|launcher-hotkey|bar-clock)' | ForEach-Object FullName
}
$keys = 'SearchHost', 'SearchApp', 'SearchUI' | ForEach-Object { "HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\$_.exe" }
$keys += 'Directory', 'Folder', 'Drive' | ForEach-Object { "HKCU:\Software\Classes\$_\shell\open" }
$keys += 'HKCU:\Software\rs-shell', 'HKCU:\Software\WinRust', "$env:SystemRoot\System32\config\systemprofile\AppData\Local\rs-search"
function Look-Swaps {
    "WSearch=$((Get-Service WSearch -ErrorAction Ignore).StartType)"
    "restart=$((Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon').AutoRestartShell)"
    foreach ($f in 'rs-search', 'topbar', 'rust-explorer') { "$f=$(Test-Path "$env:ProgramFiles\$f")" }
    foreach ($k in $keys) { "$k=$(Test-Path $k)" }
    "taskbar hides itself: $(Get-AutoHide)"
    "saved=$((Get-Left) -join ', ')"
    "tasks=$((Get-ScheduledTask | Where-Object TaskName -match '^(rs-|topbar$|reshell$|savemem-explorer$)').TaskName)"
}
$before = Look-Swaps
Invoke-SaveMem swap swap-search --yes
foreach ($i in 1..30) { # its window starts through a scheduled task, a moment after the swap is done
    $missing = 'rs', 'rs-launcher' | Where-Object { -not (Get-Process $_ -ErrorAction Ignore) }
    if (-not $missing) { break }
    Start-Sleep 1
}
Check (-not $missing) "WinRust's search is running (missing: $missing)"
Invoke-SaveMem swap swap-desktop --yes # it would start at the next sign-in
Check (@(Get-ScheduledTask topbar, reshell, rs-overlay).Count -eq 3) "WinRust's desktop is set up"
# Undo runs as administrator, so where another user made a link instead of WinRust's folder, only the link may go.
$link, $far = "$env:ProgramData\WinRust", "$env:TEMP\elsewhere"
if (-not (Test-Path $link)) {
    New-Item "$far\mods" -ItemType Directory -Force | Out-Null
    Set-Content "$far\mine.txt", "$far\mods\mine.txt" 1
    New-Item $link -ItemType Junction -Target $far | Out-Null
}
Invoke-SaveMem undo
Check (-not (Test-Path $far) -or ((Test-Path "$far\mine.txt") -and (Test-Path "$far\mods\mine.txt"))) 'undo did not follow a link'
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
