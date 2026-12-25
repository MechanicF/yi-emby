# 纹理引擎测试版（0.7.0-beta.1）

本分支是壹Emby 的纹理引擎支线：Electron 45.8.2 + electron-libmpv，
画面以共享纹理进入界面层，DOM 控件与弹幕可直接叠加；旧的子窗口
（兼容）引擎保留为回退，纹理启动失败会自动回退并中文提示，不静默。

- 版本标识 0.7.0-beta.1，自动更新通道禁用，不影响正式版。
- 设置 → 视频 → 播放引擎：纹理引擎（测试）/ 兼容引擎，下次播放生效。
- 设置 → 视频 → HDR 输出：纹理引擎以 HDR 管线输出，需显示器开启 HDR；
  初始化失败自动降级 SDR 并提示。
- 播放页顶栏引擎徽标悬停可见诊断：backend、sharedTexture、hdrSupported、
  hwdec、帧率、丢帧、已绘制帧数、候选形态、Anime4K 状态。
- 配置目录与正式版共用，服务器与设置直接沿用；正式版忽略新增字段。

## Windows 出包

`.github/workflows/libmpv-texture-windows.yml.txt` 去掉 `.txt` 后提交到
本分支即可启用 GitHub Actions 出包（windows-latest，产物 NSIS + portable，
保留 14 天），也可手动 workflow_dispatch 触发。构建脚本
`electron/scripts/ci-build-windows.ps1`：前端构建、sidecar cargo test+build、
下载钉死版 libmpv-2.dll 与 mpv 套件、electron-libmpv 原生 rebuild、
check-no-undef 硬门、electron-builder 打包并断言 dll/mpv.exe 在包内。

## 真机验证顺序

1. 播放任意片，顶栏徽标确认纹理引擎；悬停看 backend=wgl-d3d11、
   sharedTexture=true、hwdec 非 no、帧率与丢帧。
2. 暂停连点、seek、全屏、切窗/最小化恢复，控件不消失。
3. HDR10 内容 + 显示器开 HDR，确认 hdrSupported 与实际输出。
4. Anime4K 高质量档看帧率与丢帧；150% DPI 看画面与控件对齐。
5. 设置切兼容引擎重播对比；再切回纹理。
6. 弹幕、主/副字幕、截图（P 键）、倍速、音轨切换。
