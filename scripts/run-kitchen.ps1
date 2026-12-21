# Run the kitchen binary from the plugin root with the given arguments.
#
# Herdr cannot spawn a manifest's relative command on Windows (it resolves it
# against its own directory), so every Windows manifest entry goes through this
# script, which locates the plugin root and runs target\release\kitchen.exe by
# absolute path.
param([Parameter(ValueFromRemainingArguments = $true)] [string[]] $KitchenArgs)

$ErrorActionPreference = 'Stop'
$utf8 = New-Object System.Text.UTF8Encoding($false)
[Console]::OutputEncoding = $utf8
$OutputEncoding = $utf8

$root = $env:HERDR_PLUGIN_ROOT
if (-not $root) { $root = Split-Path -Parent $PSScriptRoot }
# Herdr reports a verbatim path (\\?\C:\...); strip the prefix.
$root = $root.TrimStart([char]92, [char]63)

$exe = Join-Path $root 'target\release\kitchen.exe'
if (-not (Test-Path $exe)) {
    Write-Error "kitchen.exe not found at $exe; run 'cargo build --release' in $root"
    exit 1
}
& $exe @KitchenArgs
exit $LASTEXITCODE
