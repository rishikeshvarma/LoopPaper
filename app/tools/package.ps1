# Builds LoopPaper.exe and packs a built-in wallpaper (video + end image + name) inside it.
#
#   .\tools\package.ps1                      -> public build with the neutral built-in loop  (..\dist\LoopPaper.exe)
#   .\tools\package.ps1 -Video my.mp4 -Image end.png -Name "My loop" -Out C:\somewhere\LoopPaper.exe
#
# The packed video/image are appended after the program, so they are never loaded into memory;
# the app just streams them to disk once on first run.
param(
    [string]$Video = "$PSScriptRoot\..\assets\builtin\video.mp4",
    [string]$Image = "$PSScriptRoot\..\assets\builtin\image.png",
    [string]$Name = "Aurora (built-in)",
    [string]$Out = "$PSScriptRoot\..\..\dist\LoopPaper.exe"
)
$ErrorActionPreference = "Stop"
$root = Resolve-Path "$PSScriptRoot\.."
$env:Path = "$env:USERPROFILE\.cargo\bin;" + $env:Path

Push-Location $root
try {
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
} finally { Pop-Location }

$outDir = Split-Path $Out -Parent
New-Item -ItemType Directory -Force $outDir | Out-Null
$Out = Join-Path (Resolve-Path $outDir) (Split-Path $Out -Leaf)
Copy-Item "$root\target\release\LoopPaper.exe" $Out -Force

$v = [IO.File]::ReadAllBytes((Resolve-Path $Video))
$i = [IO.File]::ReadAllBytes((Resolve-Path $Image))
$n = [Text.Encoding]::UTF8.GetBytes($Name)
$fs = [IO.File]::Open($Out, [IO.FileMode]::Append)
try {
    $fs.Write($v, 0, $v.Length)
    $fs.Write($i, 0, $i.Length)
    $fs.Write($n, 0, $n.Length)
    $footer = New-Object byte[] 32
    [Text.Encoding]::ASCII.GetBytes("LOOPPAPR").CopyTo($footer, 0)
    [BitConverter]::GetBytes([uint64]$v.Length).CopyTo($footer, 8)
    [BitConverter]::GetBytes([uint64]$i.Length).CopyTo($footer, 16)
    [BitConverter]::GetBytes([uint64]$n.Length).CopyTo($footer, 24)
    $fs.Write($footer, 0, 32)
} finally { $fs.Close() }

$size = (Get-Item $Out).Length
$hash = (Get-FileHash $Out -Algorithm SHA256).Hash
"Packaged $Out ({0:N1} MB: app {1:N0} KB + video {2:N1} MB + image {3:N0} KB, built-in '{4}')" -f ($size / 1MB), ((Get-Item "$root\target\release\LoopPaper.exe").Length / 1KB), ($v.Length / 1MB), ($i.Length / 1KB), $Name
"SHA-256: $hash"
