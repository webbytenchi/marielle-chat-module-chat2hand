$ErrorActionPreference = "Stop"

$repo = Split-Path -Parent $PSScriptRoot
$sourceExe = Join-Path $repo "target\release\chat2hand.exe"
$stageDir = Join-Path $repo "dist\marielle-chat-module-chat2hand"
$stageBinDir = Join-Path $stageDir "bin\windows-x86_64"
$moduleVersion = (Get-Content (Join-Path $repo "module.json") -Raw | ConvertFrom-Json).version
$zipPath = Join-Path $repo ("dist\marielle-chat-module-chat2hand-v{0}.zip" -f $moduleVersion)

Write-Host "Building Chat2Hand module (release)..."
Push-Location $repo
try {
    cargo test
    cargo build --release
} finally {
    Pop-Location
}

if (-not (Test-Path $sourceExe)) {
    throw "Build completed but executable was not found: $sourceExe"
}

if (Test-Path $stageDir) {
    Remove-Item -Recurse -Force $stageDir
}
New-Item -ItemType Directory -Force -Path $stageBinDir | Out-Null

Copy-Item -Force (Join-Path $repo "module.json") (Join-Path $stageDir "module.json")
Copy-Item -Force (Join-Path $repo "bootstrap.md") (Join-Path $stageDir "bootstrap.md")
Copy-Item -Force $sourceExe (Join-Path $stageBinDir "chat2hand.exe")

if (Test-Path $zipPath) {
    Remove-Item -Force $zipPath
}
Compress-Archive -Path (Join-Path $stageDir "*") -DestinationPath $zipPath -CompressionLevel Optimal

$zipHash = (Get-FileHash -Algorithm SHA256 $zipPath).Hash
Write-Host ""
Write-Host "Validation ZIP:"
Write-Host "  $zipPath"
Write-Host "  SHA256: $zipHash"
