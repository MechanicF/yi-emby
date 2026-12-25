$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

# 1) libmpv-2.dll: pinned direct asset URL (no GitHub API call -> no unauth rate limit)
$asset = 'mpv-dev-x86_64-20261210-git-afd386480c.7z'
$url = "https://github.com/shinchiro/mpv-winbuild-cmake/releases/download/20261210/$asset"
Write-Host "Downloading $url"
curl.exe -fL --retry 3 -o mpv-dev.7z $url
if ($LASTEXITCODE -ne 0) { throw "curl download failed: $LASTEXITCODE" }
Get-Item mpv-dev.7z | Select-Object Name, Length

$sevenZip = (Get-Command 7z -ErrorAction SilentlyContinue).Source
if (-not $sevenZip) { $sevenZip = 'C:\Program Files\7-Zip\7z.exe' }
if (-not (Test-Path $sevenZip)) { throw '7z not found' }
Write-Host "7z: $sevenZip"
& $sevenZip x mpv-dev.7z -ompv-dev -y | Out-Null
if ($LASTEXITCODE -ne 0) { throw "7z extract failed: $LASTEXITCODE" }
$dll = Get-ChildItem -Path mpv-dev -Filter 'libmpv-2.dll' -Recurse | Select-Object -First 1
if (-not $dll) { throw 'libmpv-2.dll not found in archive' }
Copy-Item $dll.FullName .\libmpv-2.dll -Force
Get-Item .\libmpv-2.dll | Select-Object Name, Length

# 2) deps + native rebuild for Electron 45.8.2
npm install --no-audit --no-fund
if ($LASTEXITCODE -ne 0) { throw "npm install failed: $LASTEXITCODE" }
if (-not (Test-Path 'node_modules\electron\dist\electron.exe')) {
  Write-Host 'electron dist missing, running install.js explicitly...'
  node node_modules/electron/install.js
  if ($LASTEXITCODE -ne 0) { throw "electron install.js failed: $LASTEXITCODE" }
}
if (-not (Test-Path 'node_modules\electron\dist\electron.exe')) { throw 'electron dist still missing after install.js' }
Get-Item node_modules\electron\dist\electron.exe | Select-Object Name, Length
npx @electron/rebuild -f -w electron-libmpv --version 45.8.2
if ($LASTEXITCODE -ne 0) { throw "electron-rebuild failed: $LASTEXITCODE" }
Get-ChildItem node_modules\electron-libmpv\build\Release

# 3) package portable zip
$dist = 'dist\YiEmbyLibmpvProto'
if (-not (Test-Path 'node_modules\electron\dist\electron.exe')) { throw 'electron dist missing: node_modules/electron/dist/electron.exe' }
if (-not (Get-ChildItem 'node_modules\electron-libmpv\build\Release\*.node' -ErrorAction SilentlyContinue)) { throw 'native .node missing' }
New-Item -ItemType Directory -Force -Path $dist | Out-Null
Write-Host 'copying electron dist...'
robocopy node_modules\electron\dist $dist /E /NFL /NDL /NJH /NJS | Out-Null
if ($LASTEXITCODE -ge 8) { throw "robocopy electron dist failed: $LASTEXITCODE" }
$global:LASTEXITCODE = 0
Rename-Item "$dist\electron.exe" 'YiEmbyLibmpvProto.exe'
New-Item -ItemType Directory -Force -Path "$dist\resources\app\node_modules\electron-libmpv\build\Release" | Out-Null
Write-Host 'copying app files...'
Copy-Item main.js, renderer.js, index.html, package.json "$dist\resources\app\"
Copy-Item -Recurse -Force shaders "$dist\resources\app\shaders"
Copy-Item node_modules\electron-libmpv\index.js, node_modules\electron-libmpv\package.json "$dist\resources\app\node_modules\electron-libmpv\"
Copy-Item node_modules\electron-libmpv\build\Release\*.node "$dist\resources\app\node_modules\electron-libmpv\build\Release\"
Copy-Item .\libmpv-2.dll "$dist\libmpv-2.dll"
@"
YiEmby libmpv prototype (Electron 45.8.2)
libmpv asset: $asset
electron-libmpv: github:REVENGE977/electron-libmpv
"@ | Out-File -FilePath "$dist\BUILD-INFO.txt" -Encoding utf8
if (Test-Path 'YiEmbyLibmpvProto-win-x64.zip') { Remove-Item 'YiEmbyLibmpvProto-win-x64.zip' }
Compress-Archive -Path $dist -DestinationPath 'YiEmbyLibmpvProto-win-x64.zip'
Get-Item YiEmbyLibmpvProto-win-x64.zip | Select-Object Name, Length
Write-Host 'CI_BUILD_OK'
