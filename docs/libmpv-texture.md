# 纹理引擎测试版（0.7.0-beta.11）

本分支是壹Emby 的纹理引擎支线：Electron 45.8.2 + electron-libmpv，
画面以共享纹理进入界面层，DOM 控件与弹幕可直接叠加；旧的子窗口
（兼容）引擎保留为回退，纹理启动失败会自动回退并中文提示，不静默。

- 版本标识 0.7.0-beta.11，自动更新通道禁用，不影响正式版。
- 设置 → 视频 → 播放引擎：纹理引擎（测试）/ 兼容引擎，下次播放生效。
- 设置 → 视频 → HDR 输出：纹理引擎以 HDR 管线输出，需显示器开启 HDR；
  初始化失败自动降级 SDR 并提示。
- 播放页顶栏引擎徽标悬停可见诊断：backend、sharedTexture、hdrSupported、
  hwdec、帧率、丢帧、已绘制帧数、候选形态、Anime4K 状态。
- 配置目录与正式版共用，服务器与设置直接沿用；正式版忽略新增字段。

## beta.6（2026-12-26）

- 网速/缓冲恒 0：libmpv 字符串格式属性是人读值（cache-speed=
  "1.494 MiB/s"），parseFloat 失真。数值属性改 node 原始格式，
  字符串兜底认 KiB/MiB/时间格式；缓冲退 demuxer-cache-time-pos，
  速度退 demuxer-cache-state 字节差分。主日志 10 秒一行
  `[texture] rate ...` 留证据，徽标悬停带 cache-speed/buffer 原始值。
- 徽标时有时无：速率徽标缓冲时不再隐藏、无数据占位常驻；
  引擎徽标诊断段常驻占位，不随 diag 到达闪现。
- 切集诊断重置：前端清 textureDiag 并丢弃旧代迟到 diag；
  主进程速率采样/派生值随切集与换候选清零。

- 章节/演职员图空白 + 图片链全查：FallbackImg 近视口 IO+700ms
  兜底挂图（横滚原生 lazy 不触发整排空白）、同候选退避重试 3 次
  再切档/占位（代理冷缓存并发瞬断一次失败永久占位）；PosterCard
  同步三次重试；演职员首 14、分集首 8 eager；reveal 兜底随
  异步栏目重复排。封面/背景/Logo/hero/分类/队列图同走此链。
- 搜索漏服：后端分 Movie,Series / Episode 两轮各 Limit=100 合并
  （单集挤占 60 限额会把整服剧集/电影挤没）；前端每次搜索刷新
  服务器列表；跨服重复不再隐藏整组，标注「其他服务器也有」，
  每台服结果完整保留。其他版本链核查无误（并行 9s 截止、空壳
  过滤、TMDB 优先、失败标注）。

- 封面动画优化：错峰延迟 48ms×14→22ms×10、入场 .55s→.38s、
  hover 放大 1.11→1.055、hero Ken Burns 幅度收小、封面容器
  contain 隔离重绘，只动 transform/opacity。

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

## beta.4（2026-12-25）

- 继续观看统一封面优先：后端 ItemDto 新增 cover_url（单集=剧集海报，
  其余=自身海报；poster_url 单集仍为剧照供分集列表/队列用）。
  首页继续观看宽卡 backdrop→封面→剧照，继续观看页窄卡
  封面→backdrop→剧照，剧照只作最后兜底，不再混排。
- 继续观看多服聚合：首页仅继续观看行与继续观看页聚合所有已登录
  服务器（其余栏目仍单服），按最近播放排序，同剧/电影去重保留
  最近一条，卡片标注来源服务器，点击切到所属服进详情；单服
  失败/超时跳过并标注，不整页报错。移除记录在所属服执行。
- DuckLog 补齐：聚合条目按所属服解析剧集后对照 DuckLog 已看，
  领先时标注「已看到 SxxExx · 下一集」，只进不退、不写回 Emby；
  未登录/拉取失败静默降级纯 Emby 聚合。
- 跨服封面补齐：保留条目缺封面/backdrop 时从被去重的同资源
  条目借图（只借 URL，所属服不变），不额外发全服搜索。
- 无声修复：选轨序数翻译（Emby 绝对流序号 -> mpv aid/sid 同类序数，
  此前音频不在流 1 的文件会选到不存在的轨道）；纹理音频默认不直通、
  解码 downmix、音量显式初值；诊断徽标/日志新增 aid/编码/声道/ao/音量。
- 弹幕匹配无渲染：已出首帧后 phase 迟到不再冻结弹幕时钟；匹配后
  渲染自检（日志记匹配/保留/已渲染/时钟/冻结），应有弹幕却渲染
  0 条时自愈重建一次；弹幕弹窗显示渲染条数与时钟。
- 暂停反馈：图标按意图即时翻转（不再等快照看似无反应）；看门狗
  快照链活着时先重发命令（限 2 次）再考虑重建，不误判丢位置。

## beta.5（2026-12-26 真机反馈）

- 控件无效：纹理引擎菜单改 DOM 直叠（视频是 canvas，不需要独立
  浮层窗）；浮层窗只留兼容(wid)引擎，纹理模式强制隐藏残留浮层，
  截图/队列/全屏点击先关菜单。全屏走主进程窗口全屏。
- 底栏收紧：进度条贴近控件行（seek 28px + controls 46px）。
- 预加载进度条：进度条新增已缓冲段（当前位置 + buffer_sec）。
- 引擎徽标完整显示，不再省略号截断。
- 继续观看封面：懒加载 IO 700ms 兜底强制挂图、缓存图 complete
  复核、继续观看页首屏 12 张 eager、首页预载封面优先。

## beta.8（2026-12-26 真机反馈）

- 封面仍空白：beta.7 日志会话内图片代理几乎无新请求，请求没到
  sidecar。图片改走 yiemby-img:// 自定义协议由主进程转发到本地
  图片代理（只允许 127.0.0.1 回环），渲染层不再直连随机端口
  HTTP；session 系统代理加 proxyBypassRules 本地绕过。主日志
  [imgproto] 记转发成功/失败累计，imgdiag 记破图 src 协议/主机。
- 网速第二集消失：纹理模式速率徽标以 diag 为准，快照
  cache_speed 不再参与（恒 0 时 EMA 被拉没）；diag 代次守卫改
  为仅拒绝比当前 diag 更旧的包，代次重置不误杀。

## beta.9（2026-12-26 真机反馈）

- 封面仍空白根因实锤：beta.8 的 yiemby-img://127.0.0.1:<端口>/img
  被 Chromium 规范化时吃掉端口，主进程 handler 收到无端口 URL
  直接 400，图片代理零请求（真机日志 + NC Electron 45 最小复现
  双证）。改端口进路径 yiemby-img://img/<端口>/img?u=...，复现
  脚本同款验证 handler 命中、转发 200、图片 load 成功。
- 徽标：hwdec-current 为 no/空时退请求 hwdec；帧率属性全空时
  退实测绘制帧率（diag.frames 差分）；缓冲已满/全片已缓存时
  速率徽标如实标「缓冲已满 Ns / 已全片缓存」，不再显 0 B/s
  像故障。

## 间距刻度（beta.11，2026-12-26）
- 全站间距吸附 4/8/16/24/32/48/64（组内 4/8、组间 16、区块 24/32、页面 48/64），
  tokens --sp-1..7。关系优先：标题贴内容 < 卡片间距 16 < 区块间距 48；
  设置块外边距 18→24 修正外<内倒挂。例外：徽标/分段 1-3px 光学内距、左栏偏移。
- 官网同步吸附并已部署（备份 HS emby-site.bak-20261226-prespacing.tgz）。
