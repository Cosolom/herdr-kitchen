# Rebuild kitchen and restart the bus and the board without losing the agents.
#
#   1. build the release aside (target\reload) while the old kitchen keeps working, and stage
#      it next to the installed exe;
#   2. `kitchen shutdown --maintenance` closes the recorded bus and board panes;
#   3. swap the installed exe (renaming a running exe is allowed on Windows);
#   4. `kitchen ensure --after-maintenance --wait` starts them again from the new exe;
#   5. `kitchen install-skills` refreshes the kitchen skills in every tenant.
#
# The chef, the sous and the cooks keep their panes and sessions. A failed build changes
# nothing. There is no rollback after the swap: the new exe migrates the ledger on first open.
#
# The Herdr session and the kitchen home come from the environment, like any kitchen command.
# Every step prints `step <name>: ok|failed (<code>)`; the last line is `reload: ok` or
# `reload: failed at <step>`. Everything also goes to <Root>\target\reload.log.
param(
    [string] $Root,
    [string] $InstallDir,
    [string] $BuildDir,
    [int] $Wait = 60
)

$ErrorActionPreference = 'Continue'
$utf8 = New-Object System.Text.UTF8Encoding($false)
[Console]::OutputEncoding = $utf8
$OutputEncoding = $utf8

if (-not $Root) {
    $Root = $env:HERDR_PLUGIN_ROOT
    if (-not $Root) { $Root = Split-Path -Parent $PSScriptRoot }
}
# Herdr reports a verbatim path (\\?\C:\...); strip the prefix, but keep \\?\UNC\ shares.
if ($Root.StartsWith('\\?\UNC\')) { $Root = '\\' + $Root.Substring(8) }
elseif ($Root.StartsWith('\\?\')) { $Root = $Root.Substring(4) }
if (-not $InstallDir) { $InstallDir = Join-Path $Root 'target\release' }
if (-not $BuildDir) { $BuildDir = Join-Path $Root 'target\reload' }

$installed = Join-Path $InstallDir 'kitchen.exe'
$built = Join-Path $BuildDir 'release\kitchen.exe'
$targetDir = Join-Path $Root 'target'
$log = Join-Path $targetDir 'reload.log'
New-Item -ItemType Directory -Force $targetDir | Out-Null
$script:logging = $false # the log belongs to whoever holds the lock

# Output goes to the host and the log, never into a function's return value.
function Say([string] $line) {
    Write-Host $line
    if ($script:logging) { Add-Content -Path $log -Value $line -Encoding utf8 }
}

# Run a native command, echo its output (stderr too), return its exit code. A command that
# cannot start returns 127 ($LASTEXITCODE would still hold the previous command's code).
function Invoke-Native([string] $exe, [string[]] $a) {
    if (-not (Get-Command $exe -ErrorAction SilentlyContinue)) { Say "cannot run $exe"; return 127 }
    $global:LASTEXITCODE = 127
    try { & $exe @a 2>&1 | ForEach-Object { Say "$_" } }
    catch { Say "cannot run ${exe}: $($_.Exception.Message)"; return 127 }
    return $global:LASTEXITCODE
}

function Step([string] $name, [int] $code) {
    if ($code -eq 0) { Say "step ${name}: ok" } else { Say "step ${name}: failed ($code)" }
}

function Finish([string] $failedAt) {
    if ($failedAt) { $msg = "reload: failed at $failedAt" } else { $msg = 'reload: ok' }
    Say $msg
    # The plugin action has no visible output: show the result as a Herdr notification.
    if (Get-Command herdr -ErrorAction SilentlyContinue) {
        & herdr notification show 'Kitchen reload' --body "$msg (log: $log)" *> $null
    }
    if ($script:lock) { $script:lock.Dispose() }
    if ($failedAt) { exit 1 } else { exit 0 }
}

# Get-FileHash lives in a module Windows PowerShell does not always load: hash with .NET.
function Get-Sha256([string] $path) {
    $sha = [Security.Cryptography.SHA256]::Create()
    $s = [IO.File]::OpenRead($path)
    try { return [BitConverter]::ToString($sha.ComputeHash($s)) } finally { $s.Dispose(); $sha.Dispose() }
}

function Get-Items($obj, [string] $name) {
    # Herdr CLI lists come as {"result": {"<name>": [...]}}, {"<name>": [...]} or a bare array.
    if ($null -eq $obj) { return @() }
    if ($obj.PSObject.Properties.Name -contains 'result') { $obj = $obj.result }
    if ($obj.PSObject.Properties.Name -contains $name) { return $obj.$name }
    return $obj
}

function Read-Herdr([string[]] $a, [string] $name) {
    $text = (& herdr @a) -join "`n"
    if ($LASTEXITCODE -ne 0) { throw "herdr $($a -join ' ') failed" }
    return @(Get-Items ($text | ConvertFrom-Json) $name)
}

# `held` or `free`: the bus lock of this kitchen's state dir, asked through the new exe (it
# opens no ledger). Anything else means the check failed.
function Get-BusLock {
    $r = (& $built bus-lock 2>$null)
    if ($LASTEXITCODE -ne 0) { return 'error' }
    return "$r".Trim()
}

# Fallback for an installed exe without `shutdown` (the first reload): close the single pane
# of the `bus` and `kitchen` tabs of `orcha` (never a tab the author split, never a pane with
# an agent session), once the maintenance marker is in place; then wait for the bus lock.
function Close-ByLabel {
    try {
        $orcha = @(Read-Herdr @('workspace', 'list') 'workspaces' | Where-Object { $_.label -eq 'orcha' })
        if ($orcha.Count -ne 1) { Say "found $($orcha.Count) orcha workspaces"; return 1 }
        $tabs = Read-Herdr @('tab', 'list', '--workspace', $orcha[0].workspace_id) 'tabs'
        $panes = Read-Herdr @('pane', 'list') 'panes'
    } catch {
        Say $_.Exception.Message
        return 1
    }
    $targets = @()
    foreach ($label in @('bus', 'kitchen')) {
        $found = @($tabs | Where-Object { $_.label -eq $label })
        if ($found.Count -gt 1) { Say "more than one '$label' tab in orcha; close them by hand"; return 1 }
        if ($found.Count -eq 0) { continue }
        $inTab = @($panes | Where-Object { $_.tab_id -eq $found[0].tab_id })
        if ($inTab.Count -ne 1) { Say "tab '$label' has $($inTab.Count) panes; close it by hand"; return 1 }
        if ($inTab[0].agent_session) { Say "tab '$label' runs an agent session; close it by hand"; return 1 }
        $targets += $inTab[0].pane_id
    }
    if ((Get-BusLock) -eq 'error') { Say 'cannot check the bus lock'; return 1 }
    # The marker first: without it the new bus would treat interrupted runs as failures.
    $stateDir = (& $built state-dir)
    if ($LASTEXITCODE -ne 0 -or -not $stateDir) { Say 'cannot resolve the state dir'; return 1 }
    try {
        New-Item -ItemType Directory -Force $stateDir -ErrorAction Stop | Out-Null
        Set-Content -Path (Join-Path $stateDir 'maintenance') -Value ([DateTime]::UtcNow.ToString('o')) -NoNewline -Encoding ascii -ErrorAction Stop
    } catch {
        Say "cannot write the maintenance marker: $($_.Exception.Message)"
        return 1
    }
    foreach ($p in $targets) {
        & herdr pane close $p *> $null
        if ($LASTEXITCODE -ne 0) { Say "herdr pane close $p failed"; return 1 }
        $script:closedAny = $true
        Say "closed pane $p"
    }
    $until = (Get-Date).AddSeconds(15)
    while ($true) {
        $state = Get-BusLock
        if ($state -eq 'free') { break }
        if ($state -ne 'held') { Say 'cannot check the bus lock'; return 1 }
        if ((Get-Date) -gt $until) { Say 'the old bus still holds its lock after 15 s'; return 1 }
        Start-Sleep -Milliseconds 200
    }
    return 0
}

# Bring the old kitchen back (and lift the marker once its bus beats) after a failed shutdown
# or swap.
function Restart-Old {
    if (-not (Test-Path $installed)) { return 1 }
    if ($script:hasShutdown) { return Invoke-Native $installed @('ensure', '--after-maintenance', '--wait', '30') }
    return Invoke-Native $installed @('ensure')
}

# 1. Lock: one reload at a time.
$script:lock = $null
try {
    $script:lock = [IO.File]::Open((Join-Path $targetDir 'reload.lock'), 'OpenOrCreate', 'ReadWrite', 'None')
} catch {
    Say "another reload is running ($($_.Exception.Message))"
    Step 'lock' 1
    Finish 'lock'
}
Set-Content -Path $log -Value "reload $(Get-Date -Format s) root=$Root install=$InstallDir build=$BuildDir" -Encoding utf8
$script:logging = $true
Step 'lock' 0

# 2. Preflight: cargo on PATH (an action's PATH may lack the user's cargo dir).
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    $cargoBin = Join-Path $env:USERPROFILE '.cargo\bin'
    if (Test-Path (Join-Path $cargoBin 'cargo.exe')) { $env:PATH = "$cargoBin;$env:PATH" }
}
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    Say 'cargo not found on PATH'
    Step 'cargo' 1
    Finish 'cargo'
}
Step 'cargo' 0

# 3. Build aside; nothing is touched until the new exe answers. Each build gets the next
#    number (the version's fourth part: 0.2.0.<n>); a failed build does not use one up.
$buildFile = Join-Path $targetDir 'build-number'
$last = 0
if (Test-Path $buildFile) { [void][int]::TryParse((Get-Content $buildFile -Raw).Trim(), [ref]$last) }
$env:KITCHEN_BUILD = "$($last + 1)"
Push-Location $Root
$code = Invoke-Native 'cargo' @('build', '--release', '--target-dir', $BuildDir)
Pop-Location
Step 'build' $code
if ($code -ne 0) { Finish 'build' }
Set-Content -Path $buildFile -Value $env:KITCHEN_BUILD -NoNewline -Encoding ascii
if (Test-Path $built) { $code = Invoke-Native $built @('--version') } else { $code = 127 }
Step 'smoke' $code
if ($code -ne 0) { Finish 'smoke' }

# 4. Stage the new exe next to the installed one, still before anything stops.
$newCopy = "$installed.new"
try {
    New-Item -ItemType Directory -Force $InstallDir -ErrorAction Stop | Out-Null
    Copy-Item -Force $built $newCopy -ErrorAction Stop
    if ((Get-Sha256 $built) -ne (Get-Sha256 $newCopy)) { throw 'the copy differs from the build' }
    $code = 0
} catch {
    Say "cannot stage ${newCopy}: $($_.Exception.Message)"
    $code = 1
}
Step 'stage' $code
if ($code -ne 0) { Finish 'stage' }

# 5. Shutdown. An installed exe that predates `shutdown` gets the one-time fallback.
$hasInstalled = Test-Path $installed
$script:hasShutdown = $false
$script:closedAny = $false
if ($hasInstalled) {
    & $installed shutdown --help *> $null
    $script:hasShutdown = ($LASTEXITCODE -eq 0)
}
if ($script:hasShutdown) {
    $code = Invoke-Native $installed @('shutdown', '--maintenance')
    # A refusal before closing anything lifts its own marker and needs no restart; a later
    # failure (the bus did not exit) may have closed panes.
    $script:closedAny = ($code -ne 0)
} elseif ($hasInstalled) {
    Say 'the installed exe has no `shutdown`: closing the bus and board panes by tab label (one time)'
    $code = Close-ByLabel
} else {
    $code = 0
}
Step 'shutdown' $code
if ($code -ne 0) {
    if ($script:closedAny) { Step 'restart-old' (Restart-Old) }
    Finish 'shutdown'
}

# 6. Swap: rename the old exe away, then the new one in. If the second rename fails, the old
#    exe goes straight back, so the installed path is never empty for long. Retry for 60 s on
#    sharing errors (a hook may be starting the exe this very moment).
$deadline = (Get-Date).AddSeconds(60)
$swapped = $false
$lastError = ''
while (-not $swapped) {
    $old = $null
    try {
        if (Test-Path $installed) {
            $old = "$installed.old"
            if (Test-Path $old) {
                # An old exe may still run (a board started by hand): keep it, use a new name.
                try { Remove-Item -Force $old -ErrorAction Stop }
                catch { $old = "$installed.old-$(Get-Date -Format yyyyMMddHHmmss)" }
            }
            Move-Item -Force $installed $old -ErrorAction Stop
        }
        try { Move-Item $newCopy $installed -ErrorAction Stop }
        catch {
            if ($old -and -not (Test-Path $installed)) { Move-Item $old $installed -ErrorAction SilentlyContinue }
            throw
        }
        $swapped = $true
    } catch {
        $lastError = $_.Exception.Message
        if ((Get-Date) -gt $deadline) { break }
        Start-Sleep -Milliseconds 500
    }
}
if (-not $swapped) {
    Say "swap timed out: $lastError"
    Get-Process kitchen -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $installed } |
        ForEach-Object { Say "held by pid $($_.Id)" }
    Step 'swap' 1
    Step 'restart-old' (Restart-Old)
    Finish 'swap'
}
Step 'swap' 0

# 7. Start from the new exe and wait for the bus. No rollback past this point.
$code = Invoke-Native $installed @('ensure', '--after-maintenance', '--wait', "$Wait")
Step 'start' $code
if ($code -ne 0) {
    Say 'the new exe stays installed (the ledger may be migrated); fix the cause, then run: kitchen ensure --after-maintenance'
    Finish 'start'
}

# 8. Refresh the kitchen skills in every tenant from the new exe: the skills are built into
#    it, and a sous reading an older skill misses the new commands. The kitchen is up either way.
$code = Invoke-Native $installed @('install-skills')
Step 'skills' $code
if ($code -ne 0) {
    Say 'the kitchen runs; refresh the skills by hand: kitchen install-skills'
    Finish 'skills'
}
Finish ''
