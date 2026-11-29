# Builds the Microsoft Store package: ..\dist\LoopPaper_<version>_x64.msix
#
#   .\tools\msix.ps1              build the .msix for uploading to Partner Center
#   .\tools\msix.ps1 -Register    also install it on this PC for testing (needs Developer Mode)
#   .\tools\msix.ps1 -Unregister  remove the test install
#
# Identity values come from store\identity.json (copy them from Partner Center > Product identity).
# The Store signs the package itself, so it is uploaded unsigned.
param([switch]$Register, [switch]$Unregister)
$ErrorActionPreference = "Stop"
$root = Resolve-Path "$PSScriptRoot\.."
$id = Get-Content "$root\store\identity.json" -Raw | ConvertFrom-Json

if ($Unregister) {
    Get-AppxPackage -Name $id.identityName | Remove-AppxPackage
    "Removed $($id.identityName)"
    return
}

$sdk = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\bin" -Directory | Where-Object Name -match '^10\.' | Sort-Object Name -Descending |
    ForEach-Object { Join-Path $_.FullName "x64" } | Where-Object { Test-Path (Join-Path $_ "makeappx.exe") } | Select-Object -First 1
if (-not $sdk) { throw "Windows SDK (makeappx.exe) not found" }

$env:Path = "$env:USERPROFILE\.cargo\bin;" + $env:Path
Push-Location $root
try {
    cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }
} finally { Pop-Location }

$cargoVersion = (Select-String -Path "$root\Cargo.toml" -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
$version = "$cargoVersion.0"   # the Store requires the 4th number to be 0

if (-not (Test-Path "$root\store\Assets\Square44x44Logo.scale-100.png")) { & "$PSScriptRoot\make_tiles.ps1" | Out-Null }

# One folder per version, so a test install (-Register runs from this folder) never blocks the next build.
$layout = "$root\target\msix\layout-$version"
Remove-Item $layout -Recurse -Force -ErrorAction SilentlyContinue
if (Test-Path "$layout\LoopPaper.exe") { throw "$layout is in use (a test install of this version is running). Run -Unregister first." }
New-Item -ItemType Directory -Force "$layout\Assets" | Out-Null
Copy-Item "$root\target\release\LoopPaper.exe" $layout
Copy-Item "$root\store\Assets\*.png" "$layout\Assets"
$manifest = (Get-Content "$root\store\AppxManifest.xml" -Raw).
    Replace('{{IDENTITY_NAME}}', $id.identityName).
    Replace('{{PUBLISHER}}', [Security.SecurityElement]::Escape($id.publisher)).
    Replace('{{PUBLISHER_DISPLAY_NAME}}', [Security.SecurityElement]::Escape($id.publisherDisplayName)).
    Replace('{{VERSION}}', $version)
[IO.File]::WriteAllText("$layout\AppxManifest.xml", $manifest, (New-Object Text.UTF8Encoding $false))

# Resource index so Windows picks the right image size for each place (taskbar, Start, Store).
$pri = "$root\target\msix"
& "$sdk\makepri.exe" createconfig /cf "$pri\priconfig.xml" /dq en-US /o | Out-Null
& "$sdk\makepri.exe" new /pr $layout /cf "$pri\priconfig.xml" /mn "$layout\AppxManifest.xml" /of "$layout\resources.pri" /o | Out-Null
if ($LASTEXITCODE -ne 0) { throw "makepri failed" }

$dist = Join-Path (Resolve-Path "$root\..") "dist"
New-Item -ItemType Directory -Force $dist | Out-Null
$msix = Join-Path $dist "LoopPaper_${version}_x64.msix"
& "$sdk\makeappx.exe" pack /d $layout /p $msix /o | Out-Null
if ($LASTEXITCODE -ne 0) { throw "makeappx failed" }
"Built $msix ({0:N1} MB), identity $($id.identityName), version $version" -f ((Get-Item $msix).Length / 1MB)

if ($Register) {
    Get-AppxPackage -Name $id.identityName | Remove-AppxPackage -ErrorAction SilentlyContinue
    Add-AppxPackage -Register "$layout\AppxManifest.xml"
    "Installed for testing: " + (Get-AppxPackage -Name $id.identityName).PackageFullName
}
