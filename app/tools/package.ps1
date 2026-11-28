# Builds LoopPaper.exe with a built-in wallpaper (video + end image + name) compiled into its resources.
#
#   .\tools\package.ps1                      -> public build with the neutral built-in loop  (..\dist\LoopPaper.exe)
#   .\tools\package.ps1 -Video my.mp4 -Image end.png -Name "My loop" -Out C:\somewhere\LoopPaper.exe
#
# Official releases are built by GitHub Actions (.github/workflows/release.yml) so they can be code-signed.
param(
    [string]$Video = "$PSScriptRoot\..\assets\builtin\video.mp4",
    [string]$Image = "$PSScriptRoot\..\assets\builtin\image.png",
    [string]$Name = "Aurora (built-in)",
    [string]$Out = "$PSScriptRoot\..\..\dist\LoopPaper.exe"
)
$ErrorActionPreference = "Stop"
$root = Resolve-Path "$PSScriptRoot\.."
$env:Path = "$env:USERPROFILE\.cargo\bin;" + $env:Path
$env:LOOPPAPER_VIDEO = (Resolve-Path $Video).Path
$env:LOOPPAPER_IMAGE = (Resolve-Path $Image).Path
$env:LOOPPAPER_NAME = $Name

Push-Location $root
try {
    cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
} finally {
    Pop-Location
    Remove-Item Env:\LOOPPAPER_VIDEO, Env:\LOOPPAPER_IMAGE, Env:\LOOPPAPER_NAME -ErrorAction SilentlyContinue
}

$outDir = Split-Path $Out -Parent
New-Item -ItemType Directory -Force $outDir | Out-Null
$Out = Join-Path (Resolve-Path $outDir) (Split-Path $Out -Leaf)
Copy-Item "$root\target\release\LoopPaper.exe" $Out -Force

"Packaged $Out ({0:N1} MB, built-in '{1}')" -f ((Get-Item $Out).Length / 1MB), $Name
"SHA-256: " + (Get-FileHash $Out -Algorithm SHA256).Hash
