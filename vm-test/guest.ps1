# Runs inside the throwaway Windows 11 VM. Don't run this on your own PC: it swaps parts of Windows and restarts it many times.
# Each restart runs one step of $plan: wait until Windows is quiet, measure, check, put back, then set up the next step.
param([switch]$Install)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$dir = 'C:\savemem-test'
$hostUrl = 'http://10.0.2.2:8099'
$cli = "$dir\savemem-cli.exe"

function Send($path, $body) {
    foreach ($try in 1..10) {
        try { return Invoke-RestMethod "$hostUrl/$path" -Method Post -Body ([Text.Encoding]::UTF8.GetBytes([string]$body)) -TimeoutSec 60 }
        catch { Start-Sleep 6 }
    }
}
function Say($text) { Send 'log' $text | Out-Null }

if ($Install) {
    New-Item $dir -ItemType Directory -Force | Out-Null
    Copy-Item "$PSScriptRoot\*" $dir -Force
    Get-ChildItem $dir | ForEach-Object { $_.IsReadOnly = $false }
    Set-Content "$dir\step.txt" 0
    powercfg /change standby-timeout-ac 0
    powercfg /change monitor-timeout-ac 0
    # Updates that arrive in the middle would spoil the numbers.
    New-Item HKLM:\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate\AU -Force | Out-Null
    Set-ItemProperty HKLM:\SOFTWARE\Policies\Microsoft\Windows\WindowsUpdate\AU NoAutoUpdate 1 -Type DWord
    $action = New-ScheduledTaskAction powershell.exe "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File $dir\guest.ps1"
    $settings = New-ScheduledTaskSettingsSet -ExecutionTimeLimit ([TimeSpan]::Zero) -AllowStartIfOnBatteries
    $who = New-ScheduledTaskPrincipal -UserId tester -LogonType Interactive -RunLevel Highest
    Register-ScheduledTask savemem-test -Action $action -Trigger (New-ScheduledTaskTrigger -AtLogOn -User tester) -Settings $settings -Principal $who | Out-Null
    Start-ScheduledTask savemem-test
    exit
}

$what = (Get-Content "$dir\what.txt").Trim()
$plan = if ($what -eq 'search') { 'warm-up', 'before-1', 'before-2', 'search-off', 'swap-search', 'after-1' }
    else { 'warm-up', 'before-1', 'swap-desktop', 'before-2', 'both', 'broken-desktop', 'after-1' }
# What SaveMem has to do before the restart that leads to a step.
$does = @{ 'search-off' = , 'WSearch'; 'swap-search' = , 'swap-search'; 'swap-desktop' = , 'swap-desktop'; 'both' = 'swap-search', 'swap-desktop'; 'broken-desktop' = , 'swap-desktop' }

function Run-Cli {
    $ErrorActionPreference = 'Continue' # what a program says about an error must not end this script before it is sent
    $t = Get-Date
    $out = (& $cli @args 2>&1 | Out-String).Trim()
    $code = $LASTEXITCODE
    Say "> savemem-cli $args  [$([int]((Get-Date) - $t).TotalSeconds) s]`n$out"
    if ($code) { throw "savemem-cli $args ended with 0x$('{0:x8}' -f $code): $out" }
    $out
}

# The same as somebody who opens SaveMem without administrator rights sees it.
function Run-Limited($line) {
    $file = "$env:TEMP\limited.txt"
    Remove-Item $file -ErrorAction Ignore
    $who = New-ScheduledTaskPrincipal -UserId tester -LogonType Interactive -RunLevel Limited
    Register-ScheduledTask savemem-look -Action (New-ScheduledTaskAction cmd.exe "/c $cli $line > $file 2>&1") -Principal $who -Force | Out-Null
    Start-ScheduledTask savemem-look
    foreach ($i in 1..30) { Start-Sleep 2; if ((Test-Path $file) -and (Get-ScheduledTask savemem-look).State -eq 'Ready') { break } }
    Unregister-ScheduledTask savemem-look -Confirm:$false
    $out = "$(Get-Content $file -Raw -ErrorAction Ignore)".Trim()
    Say "> savemem-cli $line  [without administrator rights]`n$out"
    $out
}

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

# Everything that a swap can change, as Windows has it now.
$folders = 'rs-search', 'topbar', 'rust-explorer' | ForEach-Object { "$env:ProgramFiles\$_" }
$folders += "$env:SystemRoot\System32\config\systemprofile\AppData\Local\rs-search"
function Get-Config {
    $c = [ordered]@{}
    $p = Get-ItemProperty HKLM:\SYSTEM\CurrentControlSet\Services\WSearch
    $c['WSearch'] = "start=$($p.Start) delayed=$($p.DelayedAutostart)"
    $nt = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
    $c['AutoRestartShell'] = "$((Get-ItemProperty "$nt\Winlogon").AutoRestartShell)"
    $c['Shell'] = "$((Get-ItemProperty "$nt\Winlogon").Shell)"
    foreach ($k in "$nt\Image File Execution Options\SearchHost.exe", 'HKCU:\Software\rs-shell',
        'HKCU:\Software\Classes\Directory', 'HKCU:\Software\Classes\Folder', 'HKCU:\Software\Classes\Drive') { $c[$k] = "$(Test-Path $k)" }
    # the bar changes these by itself while it runs
    $c['taskbar color'] = "$((Get-ItemProperty HKCU:\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize -ErrorAction Ignore).SystemUsesLightTheme)"
    $c['swipes'] = "$((Get-ItemProperty HKCU:\Software\Microsoft\Windows\CurrentVersion\PrecisionTouchPad -ErrorAction Ignore) | Select-Object ThreeFinger* | ConvertTo-Json -Compress)"
    $c['taskbar hides itself'] = Get-AutoHide
    foreach ($f in $folders) { $c[$f] = "$(Test-Path $f)" }
    $c['saved'] = (Get-Left) -join ', '
    $c['tasks'] = @(Get-ScheduledTask -TaskPath \ | Where-Object TaskName -match '^(rs-|topbar|reshell|savemem-explorer)' | ForEach-Object TaskName | Sort-Object) -join ' '
    $c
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
    Get-ChildItem $env:APPDATA, $env:LOCALAPPDATA, $env:ProgramData -File | ForEach-Object FullName
    Get-Item HKCU:\Software\WinRust -ErrorAction Ignore | ForEach-Object Name
}
function Count($name) { @(Get-Process $name -ErrorAction Ignore).Count }
# The Explorer that shows the taskbar and desktop; folder windows and helpers have arguments.
function Get-ShellExplorer { @(Get-CimInstance Win32_Process -Filter "Name='explorer.exe'" | Where-Object { $_.CommandLine -match 'explorer\.exe"?\s*(/NoUACCheck\s*)?$' }).Count }
function Shot($name) { Send "shot?name=$name" '' | Out-Null }
function Keys($keys) { Send 'keys' $keys | Out-Null; Start-Sleep 3 }

try {
    $n = [int](Get-Content "$dir\step.txt")
    $step = $plan[$n]
    $did = @($does[$step] | Where-Object { $_ })
    Say "=== $step (Windows started $((Get-CimInstance Win32_OperatingSystem).LastBootUpTime))"
    if ($step -eq 'warm-up') { Say ((Get-ComputerInfo OsName, OsVersion, OsBuildNumber, CsNumberOfLogicalProcessors, OsTotalVisibleMemorySize | Out-String).Trim())
        Say "$(Get-Item $cli | Select-Object Length, LastWriteTime)  C runtime: $(Test-Path $env:SystemRoot\System32\vcruntime140.dll)  Defender: $(Get-MpThreatDetection -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Resources)"
        Remove-Item "$dir\first.txt" -ErrorAction Ignore # left over when the VM had to be reset in this step
        Run-Cli snapshot "$dir\first.txt" | Out-Null # if SaveMem can't run here, know it now
        Run-Cli swap | Out-Null
        Start-Sleep 600
    }
    else {
        Start-Sleep 60
        Shot "$step-after-1-minute"
        Start-Sleep 300
        $used = foreach ($i in 1..7) {
            $f = "$dir\$step-$i.txt"
            Remove-Item $f -ErrorAction Ignore # left over when the VM had to be reset in this step
            Run-Cli snapshot $f | Out-Null
            [long]((Get-Content $f)[1] -split "`t")[1]
            Start-Sleep 20
        }
        $used = @($used | Sort-Object)
        $config = Get-Config
        # name, processes, private working set
        $of = { param($names) @(Get-CimInstance Win32_PerfRawData_PerfProc_Process | Where-Object { ($_.Name -replace '#\d+$') -in $names }) }
        $windows = & $of @('explorer', 'SearchHost', 'SearchIndexer', 'SearchProtocolHost', 'SearchFilterHost', 'StartMenuExperienceHost', 'ShellExperienceHost')
        $winrust = & $of @('rs', 'rs-launcher', 'topbar', 'reshell', 'rust-explorer', 'rs-shell', 'ShellAppRuntime')
        $r = [ordered]@{
            step = $step; used = $used[3]; low = $used[0]; high = $used[6]
            processes = @(Get-Process).Count
            windows = [long]($windows | Measure-Object WorkingSetPrivate -Sum).Sum
            winrust = [long]($winrust | Measure-Object WorkingSetPrivate -Sum).Sum
            # Memory that a program holds even while Windows keeps it out of RAM: the fairer number for one that sits idle.
            windowsCommit = [long]($windows | Measure-Object PrivateBytes -Sum).Sum
            winrustCommit = [long]($winrust | Measure-Object PrivateBytes -Sum).Sum
            commit = [long](Get-CimInstance Win32_PerfRawData_PerfOS_Memory).CommittedBytes
            parts = (@($windows) + @($winrust) | ForEach-Object { "$($_.Name) $([math]::Round($_.WorkingSetPrivate / 1MB, 1)) MB ($([math]::Round($_.PrivateBytes / 1MB, 1)) committed)" }) -join ', '
            config = $config
            problems = @()
        }
        Send "file?name=$step-snapshot.txt" (Get-Content "$dir\$step-4.txt" -Raw) | Out-Null
        $views = [ordered]@{ 'as administrator' = Run-Cli swap; 'without administrator rights' = '' }
        if ($did -like 'swap-*') { $views['without administrator rights'] = Run-Limited swap }
        Shot $step

        foreach ($id in @($did -like 'swap-*')) {
            if ($step -eq 'broken-desktop') { continue }
            foreach ($v in $views.Keys) { if ($views[$v] -notmatch "$id\s.*\(swapped\)") { $r.problems += "SaveMem $v does not say that $id is swapped and runs" } }
        }
        if ($did -contains 'swap-search') {
            foreach ($p in 'rs', 'rs-launcher') { if (-not (Count $p)) { $r.problems += "$p does not run" } }
            foreach ($p in 'SearchHost', 'SearchIndexer') { if (Count $p) { $r.problems += "Windows' $p still runs" } }
            Set-Content "$dir\zebraproof.txt" 'a new file'
            Start-Sleep 5
            $ErrorActionPreference = 'Continue'
            $found = & "$env:ProgramFiles\rs-search\rs.exe" zebraproof 2>&1 | Out-String
            $all = & "$env:ProgramFiles\rs-search\rs.exe" explorer.exe 2>&1 | Out-String
            $ErrorActionPreference = 'Stop'
            Say "rs zebraproof: $found`nrs explorer.exe: $all"
            Say "Right after searching: $(& $of @('rs', 'rs-launcher') | ForEach-Object { "$($_.Name) $([math]::Round($_.WorkingSetPrivate / 1MB, 1)) MB ($([math]::Round($_.PrivateBytes / 1MB, 1)) committed)" })"
            # without a server, rs.exe reads the drive itself, which works here because this script is an administrator
            if ("$found$all" -match 'no server running') { $r.problems += 'the search service did not answer' }
            if ($found -notmatch 'zebraproof\.txt') { $r.problems += 'the new search did not find a new file' }
            if ($all -notmatch 'Windows\\explorer\.exe') { $r.problems += 'the new search did not find explorer.exe' }
            Remove-Item "$dir\zebraproof.txt"
            Keys 'alt+spc'; Keys 'n o t e p a d'; Shot "$step-alt-space"; Keys 'esc'
        }
        if ($step -in 'swap-desktop', 'both') {
            foreach ($p in 'topbar', 'reshell', 'rust-explorer', 'rs-shell') { if (-not (Count $p)) { $r.problems += "$p does not run" } }
            if (Get-ShellExplorer) { $r.problems += "Windows' own taskbar program still runs" }
            Keys 'meta_l'; Shot "$step-start-menu"; Keys 'esc'
            Keys 'meta_l+e'; Start-Sleep 5; Shot "$step-files"
            # A bar that crashes has to come back.
            Stop-Process -Name topbar -Force
            Start-Sleep 20
            if (-not (Count topbar)) { $r.problems += 'the taskbar did not come back after a crash' }
        }
        if ($step -eq 'broken-desktop' -and -not (Get-ShellExplorer)) { $r.problems += "with WinRust's taskbar missing, Windows' own did not stay" }
        if ($step -like 'after-*') {
            $first = Get-Content "$dir\original.json" -Raw | ConvertFrom-Json
            foreach ($k in $config.Keys) { if ("$($first.$k)" -ne $config[$k]) { $r.problems += "$k was `"$($first.$k)`" and is now `"$($config[$k])`"" } }
        }
        if ($step -eq 'before-1') { $config | ConvertTo-Json | Set-Content "$dir\original.json" }

        if ($did) {
            Say "Saved by WinRust's programs: $((Get-Left) -join ', ')"
            Run-Cli undo | Out-Null
            Start-Sleep 15
            if (-not (Get-ShellExplorer)) { $r.problems += "Windows' own taskbar was not back right after undo" }
            foreach ($p in 'rs', 'rs-launcher', 'topbar', 'reshell', 'rust-explorer', 'rs-shell') { if (Count $p) { $r.problems += "$p still runs after undo" } }
            $first = Get-Content "$dir\original.json" -Raw | ConvertFrom-Json
            if ((Get-AutoHide) -ne $first.'taskbar hides itself') { $r.problems += "right after undo the taskbar's auto-hide is `"$(Get-AutoHide)`", and was `"$($first.'taskbar hides itself')`"" }
            Shot "$step-undone"
        }
        Send "file?name=$step.json" ($r | ConvertTo-Json -Depth 5) | Out-Null
    }

    if ($n + 1 -ge $plan.Count) { Send 'done' '' | Out-Null; exit }
    $next = $plan[$n + 1]
    foreach ($id in @($does[$next] | Where-Object { $_ })) {
        if ($id -like 'swap-*') { Run-Cli swap $id --yes | Out-Null } else { Run-Cli off $id --yes | Out-Null }
    }
    if ($next -eq 'broken-desktop') { Remove-Item "$env:ProgramFiles\topbar\topbar.exe" -Force }
    Set-Content "$dir\step.txt" ($n + 1)
    Restart-Computer -Force
} catch {
    Shot 'failed'
    Send 'fail' "$step`: $_`n$($_.ScriptStackTrace)" | Out-Null
}
