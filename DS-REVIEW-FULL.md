# 全量 DS review（2026-12-22，deepseek-v4-pro-0813）

四批覆盖全部代码（Rust emby/mpv、Rust commands/config/ducklog/util/lib/state/anime4k、
前端 Player/Home/Settings/Detail、前端其余视图/组件/store/styles），
总 tokens 约 303k（64,903 + 79,166 + 62,025 + 103,793；fe-rest 首发推理吃满无正文，
精简重发）。原始报告存档于构建机 /tmp/ds-*.txt，结论与处置如下。

## P1（已修）
1. commands play candidates[0] 空候选越界 panic → 空检查返回人话错误。
2. stop_player 停播清播放缓存无路径防护（自定义目录可误删）→
   ensure_safe_cache_dir 统一校验（根/过浅/系统/文档桌面下载等拒绝），
   clear_cache 同步改用。

## P2（已修）
- request_no_body / get_json_req 非 2xx 状态检查（ureq 本走 Err 分支，补保险，
  Latest 降级 detail 不再丢响应体）。
- 登录/探测短超时（12s/8s），多候选不再分钟级挂起。
- mpv end-file 后 stderr HTTP 码等待 800ms→2s，候选链重试不漏。
- PlayerView previewHasImg 被 api.isMock 短路，真实环境 Trickplay 预览永不显示 → 去短路。
- HomeView 切服 tmdbItems 残留 → load 开头清空。
- DetailView load 竞态（快速切条目旧响应覆盖）→ generation+itemId 守卫。
- LibraryView 虚拟滚动 topSpacer 正反馈 → scrollTop 只取容器偏移。
- store.navigate 滚 window 而非 .main 滚动容器 → 滚 .main。
- SearchView 聚合搜索切服后 views/计数/homeCache 残留 → 全清+epoch++。

## P2（核实后不改/说明）
- mpv loadfile 发送失败未返回错误：管道已断时 ipc_reader_loop EOF 会
  finalize 并发 player-error，前端有明确报错，不误报成功。
- clear_cache 路径检查「可绕过」：已加强（见 P1-2），自定义目录本就是
  用户显式选择，拒绝系统/文档类目录后风险可控。
- config play_cache_dir/screenshot_dir 设置时校验：清理时校验已覆盖误删面；
  写入面为用户自选目录，不拦。

## P3（部分顺修/记录）
- bifUrls revoke、player-ended leaving 守卫经核实已有；loadStuckTimer
  卸载清理已有路径。upcoming 熔断表只增不减、Mutex poison、截图轮询占
  阻塞线程、ducklog 回调单次 read、CSP null（Electron 版 contextIsolation
  +导航白名单）记录在案，未在本轮动。

## 同轮落地：本地图片代理（设置摆设清零）
海报/backdrop/logo/章节/TMDB 图改写 127.0.0.1 本地代理，ureq 拉取走
全局代理+忽略SSL，磁盘缓存 cache/images，上限 MB 按 mtime 淘汰、
更新间隔天过期重拉、拉取失败回退旧缓存。图片 api_key 不再进 WebView
网络层，改代理图片即时生效（不再依赖 WebView2 重启注入）。
副字幕样式仍为 mpv 无独立样式（界面已明示跟随主字幕）。

## 同轮落地：Electron 迁移（Simon 拍板）
Vue 界面复用；Rust 后端以 sidecar 形式保留（fake tauri shim crate +
proc-macro 桩 + JSON lines dispatch 38 命令，全部业务逻辑零改动复用），
Electron 主进程管窗口/单实例/系统代理/electron-updater。
数据目录与 Tauri 版共用（%APPDATA%/lol.1e.nepemby），config 无缝迁移。
