# Prepare a Windows test host for the test coordinator: the build and test tools, Rex and Tailscale.
#
# The coordinator ships everything else. Without -Apply this only checks and prints what it would
# change. It installs per-user packages itself and prints the command for anything that needs an
# administrator or a sign-in.
param([switch]$Apply)

$RexPort = 7297
$MinimumPython = [version]'3.10'
$RunKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$RexTask = 'Rex Server at sign-in'
# A server started before Tailscale has its address fails to bind the tailnet listener and exits,
# so the sign-in task tries again this often, this many times.
$RexStartAttempts = 30
$RexStartIntervalSeconds = 10
# Normal priority, as a program started at sign-in gets.
$RexTaskPriority = 4
# Where the Rex installers put rex.exe: per user, then for the whole machine.
$RexCandidates = @("$env:LOCALAPPDATA\Programs\Rex Server\rex.exe", "$env:ProgramFiles\Rex Server\rex.exe")
$VsWhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"

$script:Pending = 0
function Ok($What) { "ok: $What" }
function Owner($What) { "for you to run: $What"; $script:Pending = 1 }
# Run $Action with -Apply, stopping if its command fails, otherwise say it would.
function Change($Description, [scriptblock]$Action) {
    if (-not $Apply) { "would change: $Description"; $script:Pending = 1; return }
    "changing: $Description"
    # Cmdlets leave the last native command's exit status behind, so start from success.
    $global:LASTEXITCODE = 0
    & $Action
    if ($LASTEXITCODE) { "failed: $Description (exit status $LASTEXITCODE)"; exit 1 }
}
function Found($Command, $Paths) {
    if (Get-Command $Command -ErrorAction SilentlyContinue) { return $true }
    return [bool]($Paths | Where-Object { Test-Path $_ })
}
function WingetCommand($Id) { "winget install --exact --id $Id --accept-package-agreements --accept-source-agreements" }
function InstallForUser($Id) {
    winget install --exact --id $Id --scope user --accept-package-agreements --accept-source-agreements
}

if (-not (Get-Command winget -ErrorAction SilentlyContinue)) {
    Owner 'install App Installer (winget) from the Microsoft Store'
    exit 1
}
Ok 'winget'

# Machine-wide installers ask an administrator to approve.
$machine = @(
    @{ Name = 'Git'; Command = 'git'; Paths = @("$env:ProgramFiles\Git\cmd\git.exe"); Id = 'Git.Git' },
    @{ Name = 'LLVM (clang-cl)'; Command = 'clang-cl'; Paths = @("$env:ProgramFiles\LLVM\bin\clang-cl.exe"); Id = 'LLVM.LLVM' },
    @{ Name = 'CMake'; Command = 'cmake'; Paths = @("$env:ProgramFiles\CMake\bin\cmake.exe"); Id = 'Kitware.CMake' }
)
foreach ($tool in $machine) {
    if (Found $tool.Command $tool.Paths) { Ok $tool.Name } else { Owner (WingetCommand $tool.Id) }
}
$cpp = if (Test-Path $VsWhere) {
    & $VsWhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
}
if ($cpp) {
    Ok 'Visual Studio C++ build tools'
} else {
    Owner 'winget install --exact --id Microsoft.VisualStudio.2022.BuildTools --override "--quiet --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"'
}

$pythons = @(Get-ChildItem "$env:LOCALAPPDATA\Programs\Python\Python3*\python.exe", "$env:ProgramFiles\Python3*\python.exe" -ErrorAction SilentlyContinue)
# Windows PowerShell drops double quotes from native arguments, so the check uses none.
$python = $pythons | Where-Object {
    & $_.FullName -c "import sys; sys.exit(sys.version_info < ($($MinimumPython.Major), $($MinimumPython.Minor)))"
    $LASTEXITCODE -eq 0
} | Select-Object -First 1
if ($python) { Ok "Python at $($python.FullName)" } else {
    Change 'install Python 3.12 for this user' { InstallForUser 'Python.Python.3.12' }
}
# The coordinator starts `python` from the command wrapper's PATH, which extends this one. The
# Microsoft Store's python.exe is a stub that opens the Store instead of running anything.
$onPath = (Get-Command python -ErrorAction SilentlyContinue).Source
if ($onPath -like '*\Microsoft\WindowsApps\*') {
    Owner "put a real Python before the Microsoft Store stub $onPath on PATH, in the host's command wrapper or the user PATH, or turn off its App execution alias in Settings"
} elseif ($onPath) {
    Ok "python on PATH is $onPath"
} else {
    Owner 'put Python on PATH, in the host''s command wrapper or the user PATH'
}
$exiftool = @("$env:LOCALAPPDATA\Programs\ExifTool\exiftool.exe", "$env:ProgramFiles\ExifTool\exiftool.exe")
if (Found 'exiftool' $exiftool) { Ok 'ExifTool' } else {
    Change 'install ExifTool for this user' { InstallForUser 'OliverBetz.ExifTool' }
}
$rustup = "$env:USERPROFILE\.cargo\bin\rustup.exe"
if (Test-Path $rustup) { Ok 'rustup' } else {
    Change 'install rustup for this user' { InstallForUser 'Rustlang.Rustup' }
}
if ((Test-Path $rustup) -and (& $rustup toolchain list | Select-String '^stable-')) { Ok 'the stable Rust toolchain' } else {
    Change 'rustup toolchain install stable' { & $rustup toolchain install stable }
}

$rex = $RexCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $rex) { $rex = (Get-Command rex -ErrorAction SilentlyContinue).Source }
if ($rex) { Ok "Rex at $rex" } else {
    Owner 'install the Rex server (adding its winget source needs an administrator): https://www.superlogical.com/rex/docs/windows/installation'
}

$tailscale = "$env:ProgramFiles\Tailscale\tailscale.exe"
if (-not (Test-Path $tailscale)) {
    Owner "$(WingetCommand 'Tailscale.Tailscale'), then sign in from its tray icon"
} else {
    & $tailscale status *> $null
    if ($LASTEXITCODE -eq 0) { Ok 'Tailscale is up' } else {
    Owner "sign in to Tailscale: & '$tailscale' up" }
}

# The Rex server starts at sign-in, in the desktop session that GPU and GUI tests need, and listens
# on the tailnet so the coordinator reaches it through Tailscale identity. A scheduled task starts it
# rather than the Run entry that `rex server install --user` writes, because a Run entry runs once
# and is often too early for the tailnet address.
if ($rex) {
    $startCommand = "& '$rex' server start --extra-listen tailnet://:$RexPort"
    $loop = "for (`$i = 0; `$i -lt $RexStartAttempts; `$i++) { $startCommand; if (`$LASTEXITCODE -eq 0) { break }; Start-Sleep $RexStartIntervalSeconds }"
    $arguments = "-NoProfile -WindowStyle Hidden -Command `"$loop`""
    $task = Get-ScheduledTask -TaskName $RexTask -ErrorAction SilentlyContinue
    # Task Scheduler's default priority is below normal, and the server and every test it starts would inherit it.
    if ($task -and $task.State -ne 'Disabled' -and $task.Actions[0].Arguments -eq $arguments -and $task.Settings.Priority -eq $RexTaskPriority) {
        Ok 'the Rex server starts at sign-in with the tailnet listener, retrying until Tailscale is up'
    } else {
        Change 'start the Rex server at sign-in with the tailnet listener, retrying until Tailscale is up' {
            $action = New-ScheduledTaskAction -Execute 'powershell.exe' -Argument $arguments
            # The account's own name: over SSH, USERDOMAIN can name the workgroup instead.
            $user = [Security.Principal.WindowsIdentity]::GetCurrent().Name
            $trigger = New-ScheduledTaskTrigger -AtLogOn -User $user
            $principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive
            $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit 0 -Priority $RexTaskPriority
            Register-ScheduledTask -TaskName $RexTask -Action $action -Trigger $trigger -Principal $principal -Settings $settings -Force -ErrorAction Stop | Out-Null
        }
    }
    if ((Get-ItemProperty $RunKey -ErrorAction SilentlyContinue).'Rex Server') {
        Change 'remove the Run entry that starts the Rex server once at sign-in' { Remove-ItemProperty $RunKey -Name 'Rex Server' -ErrorAction Stop }
    }
    # Session 0 is outside the desktop, where a server started over SSH would run.
    if (Get-Process rex -ErrorAction SilentlyContinue | Where-Object SessionId -ne 0) {
        Ok 'a Rex server runs in the desktop session'
    } else {
        Owner "sign out and in again, or run the sign-in task: Start-ScheduledTask -TaskName '$RexTask'"
    }
}

if ($script:Pending -eq 0) { 'nothing to change' }
exit $script:Pending
