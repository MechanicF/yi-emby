# Fonts (not included in repo)

Release builds embed subset woff2 fonts (not committed as binaries):
- `NotoSansSC-subset.woff2` — Noto Sans SC variable, wght 400-700 subset
- `NotoSerifSC-subset.woff2` — Noto Serif SC 600 subset

Both SIL Open Font License 1.1 (see OFL.txt). Generate subsets from
google/fonts with fontTools, or drop any same-named woff2 here.
Without them the UI falls back to system fonts (Microsoft YaHei etc.)
and still builds/runs.
