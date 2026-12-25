# 纹理引擎测试版（0.7.0-beta.3）

本分支是壹Emby 的纹理引擎支线：Electron 45.8.2 + electron-libmpv，
画面以共享纹理进入界面层，DOM 控件与弹幕可直接叠加；旧的子窗口
（兼容）引擎保留为回退，纹理启动失败会自动回退并中文提示，不静默。

- 版本标识 0.7.0-beta.3，自动更新通道禁用，不影响正式版。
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

## 弹幕防遮挡 + 缓冲同步（2026-12-25）

借鉴 NipaPlay 体验清单（自研实现，未抄代码），设置 → 弹幕两个开关，缺省开，播放页弹幕菜单可即时切换：

- **防遮挡**：纹理/DOM 弹幕令牌桶抽稀 + 同屏并发上限（滚动 24、顶/底各 6，与 ASS 路径同口径）；弹幕层底部留 14% 字幕/控制条安全区、顶部留 2%；菜单打开时弹幕变淡。兼容（wid/ASS）路径底部弹幕抬到字幕区之上。
- **缓冲同步**：缓冲/加载/seek/结束时弹幕时钟冻结，与画面同停同走；恢复时不追赶爆发、时钟贴回进度；冻结期间进度快照不拖动弹幕时钟（大跳变 seek 除外）。关掉则只随暂停冻结。

## 真机结论（2026-12-25）

Simon 真机纹理引擎播放没问题，体感比之前（wid 子窗）强。beta.2 起版本号随包递增，避免新包同名混淆。

## beta.3 修复（2026-12-25 真机日志定位）

- 加载层误报：续播 seek 时 file-loaded 迟到约 16s、帧与字幕先出。
  前端以已绘制帧/进度推进/首帧多路证据清加载层；主进程首帧即推
  诊断、诊断独立定时、property-change 直转；状态机进度推进即
  判定已加载并清缓冲。
- 诊断徽标无数据：hwdec-current/estimated-vf-fps 在 render API
  下可为空，徽标退到请求 hwdec 与 container/display fps。
- 详情封面/章节图：图片代理日志正常（拉取成功），问题在渲染层
  缓存图 complete 后 fade 未解除、章节横滚容器 lazy 不触发；
  FallbackImg 补 complete 核查，章节图改 eager。
- 日志路径：sidecar `%APPDATA%\lol.1e.nepemby\logs\yiemby.log`；
  Electron 主进程 `%APPDATA%\壹Emby\logs\main.log`（纹理诊断/
  file-loaded 补发/轮询异常在此）。
