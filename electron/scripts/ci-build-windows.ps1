# 壹Emby Windows 出包（GitHub Actions windows runner）
# 产物：electron/dist-electron/*.exe（NSIS + portable）+ win-unpacked.zip
# （NC 用 pack-win.sh 组正式版七资产：portable zip/latest.yml/签名 manifest）。
$ErrorActionPreference = 'Stop'
$Root = Resolve-Path (Join-Path $PSScriptRoot '..\..')
Set-Location $Root

# 1) 前端
Set-Location (Join-Path $Root 'frontend')
# lockfile 缺跨平台 optional 依赖（esbuild/rollup），npm ci 严格校验会挂，用 install
npm install --no-audit --no-fund
if ($LASTEXITCODE -ne 0) { throw "frontend npm install failed: $LASTEXITCODE" }
npm run build
if ($LASTEXITCODE -ne 0) { throw "frontend build failed: $LASTEXITCODE" }

# 2) Rust sidecar (Windows)
Set-Location (Join-Path $Root 'sidecar')
cargo test --release
if ($LASTEXITCODE -ne 0) { throw "cargo test failed: $LASTEXITCODE" }
cargo build --release
if ($LASTEXITCODE -ne 0) { throw "cargo build failed: $LASTEXITCODE" }
Copy-Item 'target\release\yiemby-sidecar.exe' (Join-Path $Root 'electron\resources\yiemby-sidecar.exe') -Force

# 3) libmpv-2.dll（纹理）+ mpv.exe 套件（wid 回退），钉死版本直链
Set-Location $Root
$rel = '20261210'
$devAsset = 'mpv-dev-x86_64-20261210-git-afd386480c.7z'
$playerAsset = 'mpv-x86_64-20261210-git-afd386480c.7z'
foreach ($asset in @($devAsset, $playerAsset)) {
  $url = "https://github.com/shinchiro/mpv-winbuild-cmake/releases/download/$rel/$asset"
  Write-Host "Downloading $url"
  curl.exe -fL --retry 3 -o $asset $url
  if ($LASTEXITCODE -ne 0) { throw "curl $asset failed: $LASTEXITCODE" }
}
$sevenZip = (Get-Command 7z -ErrorAction SilentlyContinue).Source
if (-not $sevenZip) { $sevenZip = 'C:\Program Files\7-Zip\7z.exe' }
if (-not (Test-Path $sevenZip)) { throw '7z not found' }
& $sevenZip x $devAsset -ompv-dev -y | Out-Null
if ($LASTEXITCODE -ne 0) { throw "7z dev extract failed: $LASTEXITCODE" }
& $sevenZip x $playerAsset -ompv-player -y | Out-Null
if ($LASTEXITCODE -ne 0) { throw "7z player extract failed: $LASTEXITCODE" }
$dll = Get-ChildItem -Path mpv-dev -Filter 'libmpv-2.dll' -Recurse | Select-Object -First 1
if (-not $dll) { throw 'libmpv-2.dll not found' }
Copy-Item $dll.FullName (Join-Path $Root 'electron\resources\libmpv-2.dll') -Force
$mpvExe = Get-ChildItem -Path mpv-player -Filter 'mpv.exe' -Recurse | Select-Object -First 1
if (-not $mpvExe) { throw 'mpv.exe not found' }
$mpvDest = Join-Path $Root 'src-tauri\resources\mpv'
New-Item -ItemType Directory -Force -Path $mpvDest | Out-Null
Copy-Item (Join-Path $mpvExe.Directory.FullName '*') $mpvDest -Recurse -Force
Get-ChildItem $mpvDest | Select-Object Name, Length

# 4) Electron 45.8.2 + electron-libmpv 原生 rebuild + no-undef 硬门
Set-Location (Join-Path $Root 'electron')
npm install --no-audit --no-fund
if ($LASTEXITCODE -ne 0) { throw "electron npm install failed: $LASTEXITCODE" }
if (-not (Test-Path 'node_modules\electron\dist\electron.exe')) {
  node node_modules/electron/install.js
  if ($LASTEXITCODE -ne 0) { throw "electron install.js failed: $LASTEXITCODE" }
}
npx @electron/rebuild -f -w electron-libmpv --version 45.8.2
if ($LASTEXITCODE -ne 0) { throw "electron-rebuild failed: $LASTEXITCODE" }
node scripts/check-no-undef.cjs src
if ($LASTEXITCODE -ne 0) { throw "check-no-undef failed: $LASTEXITCODE" }

# 5) 打包（NSIS + portable；publish 已摘，更新禁用）
npx electron-builder --win nsis portable
if ($LASTEXITCODE -ne 0) { throw "electron-builder failed: $LASTEXITCODE" }
Get-ChildItem 'dist-electron\*.exe' | Select-Object Name, Length
if (-not (Get-ChildItem 'dist-electron\win-unpacked\resources\libmpv-2.dll' -ErrorAction SilentlyContinue)) {
  throw 'libmpv-2.dll missing in win-unpacked/resources'
}
if (-not (Get-ChildItem 'dist-electron\win-unpacked\resources\mpv\mpv.exe' -ErrorAction SilentlyContinue)) {
  throw 'mpv.exe missing in win-unpacked/resources/mpv'
}
Compress-Archive -Path 'dist-electron\win-unpacked\*' -DestinationPath 'dist-electron\win-unpacked.zip' -Force
Get-Item 'dist-electron\win-unpacked.zip' | Select-Object Name, Length
Write-Host 'CI_BUILD_OK'
