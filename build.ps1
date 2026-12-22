<#
.SYNOPSIS
    Build RiftCue (Rust), embed icon/version resources, and package
    the portable ZIP and the Inno Setup installer.

.DESCRIPTION
    Outputs (in ..\dist):
      RiftCue-3.4.0-portable\        portable folder (exe + portable.txt + docs)
      RiftCue-3.4.0-portable.zip     zipped portable folder
      RiftCue-3.4.0-setup.exe        per-user installer (if Inno Setup 6 is installed)

.PARAMETER SkipInstaller
    Only build the exe and portable package.

.PARAMETER SkipBuild
    Reuse the existing target\release\RiftCue.exe (skip cargo build).
#>
param(
    [switch]$SkipInstaller,
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"
$root = $PSScriptRoot                     # ...\riftcue\rust
$repo = $root          # ...\riftcue
$dist = Join-Path $repo "dist"
$version = "3.4.0"
$exe = Join-Path $root "target\release\RiftCue.exe"

$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"

Push-Location $root
try {
    if (-not $SkipBuild) {
        Write-Host "== cargo build --release --locked =="
        cargo build --release --locked
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" }
    }
    if (-not (Test-Path $exe)) { throw "missing $exe" }

    Write-Host "== embed icon + version resources =="
    if ($SkipBuild) {
        python (Join-Path $root "tools\embed_resources.py") --check $exe
        if ($LASTEXITCODE -ne 0) { throw "existing exe has no resources; run without -SkipBuild" }
    } else {
        python (Join-Path $root "tools\embed_resources.py") $exe
        if ($LASTEXITCODE -ne 0) { throw "embed_resources failed ($LASTEXITCODE)" }
    }

    # Fingerprint of the shipped exe (reported in dist\BUILD-INFO.txt).
    $sha = (Get-FileHash $exe -Algorithm SHA256).Hash
    $size = (Get-Item $exe).Length

    Write-Host "== portable package =="
    $portable = Join-Path $dist "RiftCue-$version-portable"
    if (Test-Path $portable) { throw "Use a clean build directory to preserve existing portable settings." }
    New-Item -ItemType Directory -Path $portable -Force | Out-Null
    Copy-Item $exe (Join-Path $portable "RiftCue.exe")
    Copy-Item (Join-Path $root "assets\README-portable.txt") (Join-Path $portable "README.txt")
    Copy-Item (Join-Path $repo "README.md") (Join-Path $portable "README.md")
    Copy-Item (Join-Path $root "LICENSE") (Join-Path $portable "LICENSE")
    Set-Content -Path (Join-Path $portable "portable.txt") -Encoding ASCII -Value @(
        "RiftCue $version - portable mode marker.",
        "While this file sits next to RiftCue.exe, config.json is stored in this folder."
    )
    $zip = Join-Path $dist "RiftCue-$version-portable.zip"
    if (Test-Path $zip) { Remove-Item $zip -Force }
    Compress-Archive -Path (Join-Path $portable "*") -DestinationPath $zip -CompressionLevel Optimal
    Write-Host "portable folder: $portable"
    Write-Host "portable zip   : $zip"

    if (-not $SkipInstaller) {
        $iscc = @(
            (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6\ISCC.exe"),
            "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
            "C:\Program Files\Inno Setup 6\ISCC.exe"
        ) | Where-Object { Test-Path $_ } | Select-Object -First 1
        if ($iscc) {
            Write-Host "== Inno Setup ==`n   $iscc"
            & $iscc "/Qp" (Join-Path $root "installer\riftcue.iss")
            if ($LASTEXITCODE -ne 0) { throw "ISCC failed ($LASTEXITCODE)" }
        } else {
            Write-Warning "ISCC.exe not found - skipping installer (install with: winget install JRSoftware.InnoSetup)"
        }
    }

    Write-Host "== BUILD-INFO.txt =="
    $info = @(
        "RiftCue $version",
        "Built: $(Get-Date -Format 'yyyy-MM-dd HH:mm:ss')",
        "RiftCue.exe size: $size bytes",
        "RiftCue.exe SHA256: $sha"
    )
    Set-Content -Path (Join-Path $dist "BUILD-INFO.txt") -Value $info -Encoding UTF8
    $info | ForEach-Object { Write-Host "  $_" }
} finally {
    Pop-Location
}
