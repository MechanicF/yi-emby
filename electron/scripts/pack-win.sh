#!/bin/bash
# 壹Emby Windows 打包（构建机执行）：win-unpacked 已由 electron-builder
# --win --dir 产出（rcedit 写主 exe 图标）。本脚本做 NSIS 安装包
# （MUI_ICON 写安装/卸载图标，0.6.3 前手写 nsi 缺失致默认图标）、
# portable zip、latest.yml、增量 manifest（Ed25519 签名，私钥在构建机）。
set -e
VER=$(node -p "require('./package.json').version")
cd "$(dirname "$0")/.."
# no-undef 硬门（0.6.22）：未定义变量 node --check 查不出、真机必崩，
# 打包前全 electron/src 作用域检查，失败即停不许出包。
node scripts/check-no-undef.cjs src
DIST=dist-electron
ICO="$(pwd)/../src-tauri/icons/icon.ico"
test -f "$ICO"
find "$DIST/win-unpacked/locales" -type f ! -name 'zh-CN.pak' ! -name 'en-US.pak' -delete
# app-update.yml：electron-updater 全量通道的配置。手动 NSIS 打包绕过
# electron-builder 的 publish 流程时它不会自动生成（0.6.11 真机 ENOENT
# 根因），这里强制补齐并断言，缺了直接打包失败不许出包。
if [ ! -f "$DIST/win-unpacked/resources/app-update.yml" ]; then
  cp app-update.yml "$DIST/win-unpacked/resources/app-update.yml"
fi
test -f "$DIST/win-unpacked/resources/app-update.yml"
grep -Eq '^provider:[[:space:]]*github' "$DIST/win-unpacked/resources/app-update.yml"
grep -Eq '^owner:[[:space:]]*MechanicF' "$DIST/win-unpacked/resources/app-update.yml"
grep -Eq '^repo:[[:space:]]*yi-emby' "$DIST/win-unpacked/resources/app-update.yml"
echo "resources 清单:"; ls "$DIST/win-unpacked/resources"
cat > "$DIST/installer.nsi" <<NSI
Unicode True
!include "MUI2.nsh"
Name "壹Emby"
OutFile "YiEmby_${VER}_x64-setup.exe"
InstallDir "\$LOCALAPPDATA\\Programs\\YiEmby"
RequestExecutionLevel user
SetCompressor /SOLID lzma
!define MUI_ICON "$ICO"
!define MUI_UNICON "$ICO"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"
Section "Install"
  SetOutPath "\$INSTDIR"
  File /r "win-unpacked\\*.*"
  CreateShortcut "\$DESKTOP\\壹Emby.lnk" "\$INSTDIR\\壹Emby.exe" "" "\$INSTDIR\\壹Emby.exe" 0
  CreateDirectory "\$SMPROGRAMS\\壹Emby"
  CreateShortcut "\$SMPROGRAMS\\壹Emby\\壹Emby.lnk" "\$INSTDIR\\壹Emby.exe" "" "\$INSTDIR\\壹Emby.exe" 0
  WriteUninstaller "\$INSTDIR\\Uninstall.exe"
  WriteRegStr HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\YiEmby" "DisplayName" "壹Emby"
  WriteRegStr HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\YiEmby" "DisplayIcon" "\$INSTDIR\\壹Emby.exe"
  WriteRegStr HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\YiEmby" "UninstallString" "\$INSTDIR\\Uninstall.exe"
  WriteRegStr HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\YiEmby" "DisplayVersion" "${VER}"
SectionEnd
Section "Uninstall"
  RMDir /r "\$INSTDIR"
  Delete "\$DESKTOP\\壹Emby.lnk"
  RMDir /r "\$SMPROGRAMS\\壹Emby"
  DeleteRegKey HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\YiEmby"
SectionEnd
NSI
(cd "$DIST" && makensis -V2 installer.nsi)
rm -rf /tmp/yi-electron-portable && mkdir -p /tmp/yi-electron-portable
cp -r "$DIST/win-unpacked/." /tmp/yi-electron-portable/
(cd /tmp && rm -f "YiEmby_${VER}_portable.zip" && 7z a -tzip -mx=5 "YiEmby_${VER}_portable.zip" yi-electron-portable >/dev/null)
cp "/tmp/YiEmby_${VER}_portable.zip" "$DIST/"
VER="$VER" python3 - <<'PY'
import hashlib, base64, datetime, os, json, subprocess
ver = os.environ["VER"]
dist = "dist-electron"
p = f"{dist}/YiEmby_{ver}_x64-setup.exe"
data = open(p, "rb").read()
sha = base64.b64encode(hashlib.sha512(data).digest()).decode()
open(f"{dist}/latest.yml", "w").write(
    f"version: {ver}\nfiles:\n  - url: YiEmby_{ver}_x64-setup.exe\n"
    f"    sha512: {sha}\n    size: {len(data)}\npath: YiEmby_{ver}_x64-setup.exe\n"
    f"sha512: {sha}\nreleaseDate: '{datetime.datetime.utcnow().isoformat()}Z'\n")
# 增量 manifest：app.asar + sidecar，私钥只在构建机
files = []
# app-update.yml 一并进增量清单：旧版安装目录缺这个文件，增量更新时
# 顺带补上，全量回退通道才有配置可用。
for name, src in [("app.asar", f"{dist}/win-unpacked/resources/app.asar"),
                  ("yiemby-sidecar.exe", f"{dist}/win-unpacked/resources/yiemby-sidecar.exe"),
                  ("libmpv-2.dll", f"{dist}/win-unpacked/resources/libmpv-2.dll"),
                  ("app-update.yml", f"{dist}/win-unpacked/resources/app-update.yml")]:
    d = open(src, "rb").read()
    open(f"{dist}/{name}", "wb").write(d)
    files.append({"path": name,
                  "url": f"https://github.com/MechanicF/yi-emby/releases/download/v{ver}/{name}",
                  "sha256": hashlib.sha256(d).hexdigest(), "size": len(d)})
# 0.7.0 升级了 Electron 运行时与播放内核：清单带 requiresFull 标记，
# 0.6.x 旧版 canonical 不含标记字段必然验签失败、自然回退完整安装包
# 并常驻中文原因，绝不假增量装坏旧运行时；0.7.0 起新版识别标记。
# minDeltaFrom=0.7.0 表示 0.7.0 之后版本可正常增量。
extra = {"requiresFull": True, "minDeltaFrom": "0.7.0", "electron": "45"}
canon = json.dumps({"version": ver, "files": files, **extra}, separators=(",", ":"))
# 与 hot-update.js canonical 一致：字段顺序 version/files/requiresFull/minDeltaFrom/electron
open("/tmp/yi-manifest-canon.json", "w").write(canon)
sig = subprocess.run(["openssl", "pkeyutl", "-sign", "-inkey",
                      os.path.expanduser("~/.config/yi-emby/update-signing.pem"),
                      "-rawin", "-in", "/tmp/yi-manifest-canon.json"],
                     capture_output=True, check=True).stdout
json.dump({"version": ver, "files": files, **extra,
           "signature": base64.b64encode(sig).decode()},
          open(f"{dist}/manifest.json", "w"), indent=2)
print("manifest", ver, [f["size"] for f in files])
PY
ls -la "$DIST/YiEmby_${VER}_x64-setup.exe" "$DIST/YiEmby_${VER}_portable.zip" "$DIST/latest.yml" "$DIST/manifest.json" "$DIST/app-update.yml"
sha256sum "$DIST/YiEmby_${VER}_x64-setup.exe" "$DIST/YiEmby_${VER}_portable.zip"
