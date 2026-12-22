# Third-party components
- Anime4K shaders v4.0.1 by bloc97 — MIT License (https://github.com/bloc97/Anime4K), bundled in src-tauri/resources/shaders/.
- mpv Windows build by shinchiro/mpv-winbuild-cmake (20261210) — mpv is GPL/LGPL; bundled as separate mpv.exe process in release packages, not linked into this app. Source: https://github.com/mpv-player/mpv
- Noto Sans SC (思源黑体) variable font, subset woff2 (wght 400-700, GB2312 + Big5 common + kana) — SIL Open Font License 1.1. Source: https://github.com/google/fonts/tree/main/ofl/notosanssc (subset generated locally with fontTools; license at frontend/src/assets/fonts/OFL.txt).
- Noto Serif SC (思源宋体) 600, subset woff2 (same charset) — SIL Open Font License 1.1. Source: https://github.com/google/fonts/tree/main/ofl/notoserifsc (subset generated locally with fontTools; same OFL.txt).
- thumbfast by po5 — Mozilla Public License 2.0 (https://github.com/po5/thumbfast), bundled unmodified in src-tauri/resources/mpv-scripts/thumbfast.lua with its LICENSE; MPL-2.0 is GPL-3.0 compatible, file-level copyleft retained.
- Danmaku by weizhenye — MIT License (https://github.com/weizhenye/Danmaku), npm `danmaku` DOM engine.
- lru-cache by Isaac Z. Schlueter — BlueOak-1.0.0 (https://github.com/isaacs/node-lru-cache), npm `lru-cache`.
- Tauri official plugins (single-instance / dialog / notification / updater) — MIT OR Apache-2.0 (https://github.com/tauri-apps/plugins-workspace).
- uosc evaluated and NOT bundled: it is a full mpv-internal OSC UI that conflicts with this app's DOM player controls (mouse handling over the embedded mpv child window); thumbfast alone covers timeline previews.
