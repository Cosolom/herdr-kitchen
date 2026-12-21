# fetch-or-build.ps1 — herdr [[build]] step for kitchen on Windows.
#
# Fast path: download the prebuilt kitchen.exe for this source's version from the GitHub
# release, verify its SHA-256 and install it at target\release\kitchen.exe.
# On any miss (no release for this version, network error, checksum mismatch) build from
# source with cargo instead.
#
# Overrides (tests, forks): KITCHEN_RELEASE_BASE (release download base URL; skips `gh`),
# KITCHEN_FETCH_VERSION (the release to fetch instead of Cargo.toml's version).
$ErrorActionPreference = 'Stop'
$repo = 'Cosolom/herdr-kitchen'
$root = Split-Path -Parent $PSScriptRoot
$out = Join-Path $root 'target\release\kitchen.exe'
$base = if ($env:KITCHEN_RELEASE_BASE) { $env:KITCHEN_RELEASE_BASE } else { "https://github.com/$repo/releases/download" }

function Build-FromSource([string]$why) {
    Write-Host "kitchen: $why; building from source."
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        Write-Error 'kitchen: no prebuilt binary and cargo was not found; install Rust from https://rustup.rs'
        exit 1
    }
    Push-Location $root
    try { cargo build --release; exit $LASTEXITCODE } finally { Pop-Location }
}

$line = Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
if (-not $line) { Build-FromSource 'cannot read the version from Cargo.toml' }
$version = if ($env:KITCHEN_FETCH_VERSION) { $env:KITCHEN_FETCH_VERSION } else { $line.Matches[0].Groups[1].Value }
$asset = "kitchen-$version-x86_64-pc-windows-msvc.exe"
$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("kitchen-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
    $exe = Join-Path $tmp 'kitchen.exe'
    $sum = Join-Path $tmp 'kitchen.sha256'
    # A private repo's assets need auth: a logged-in `gh` first, then a plain URL.
    $viaGh = $false
    if (-not $env:KITCHEN_RELEASE_BASE -and (Get-Command gh -ErrorAction SilentlyContinue)) {
        & gh auth status *> $null
        if ($LASTEXITCODE -eq 0) {
            & gh release download "v$version" -R $repo -p $asset -p "$asset.sha256" -D $tmp *> $null
            if ($LASTEXITCODE -eq 0) {
                Move-Item -Force (Join-Path $tmp $asset) $exe
                Move-Item -Force (Join-Path $tmp "$asset.sha256") $sum
                $viaGh = $true
            }
        }
    }
    if (-not $viaGh) {
        try {
            Invoke-WebRequest -UseBasicParsing -Uri "$base/v$version/$asset" -OutFile $exe
            Invoke-WebRequest -UseBasicParsing -Uri "$base/v$version/$asset.sha256" -OutFile $sum
        } catch {
            Build-FromSource "no release asset $asset"
        }
    }
    $want = ((Get-Content $sum -Raw).Trim() -split '\s+')[0].ToLower()
    $got = (Get-FileHash -Algorithm SHA256 $exe).Hash.ToLower()
    if ($want -ne $got) { Build-FromSource "checksum mismatch for $asset" }
    New-Item -ItemType Directory -Force -Path (Split-Path $out) | Out-Null
    Move-Item -Force $exe $out
    Write-Host "kitchen: installed prebuilt $asset"
} finally {
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}
