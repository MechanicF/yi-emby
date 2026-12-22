# DS 轮子评估 — 壹Emby 候选现成库

- 模型：deepseek-v4-pro-0813（蚂蚁数科 DTMaaS）
- 日期：2026-12-23
- usage：prompt 871 / completion 16100（reasoning 13747）/ total 16971 tokens，耗时 235.4s，finish_reason=stop，未截断
- 背景：0.6.2 真机 bug 集中在状态切换（切服图片不出、返回首页空白、暂停卡死、弹幕错源、菜单错位闪烁、图标未嵌入），可用性优先。候选清单与我方排序见 prompt 原文（Pinia 第一）。

---

先给结论：**我反对把 Pinia 排在本轮第一。**  
当前是修 bug 版，最大问题不是“没有状态库”，而是状态路径不可观测、IPC/浮层/图片加载等边界逻辑没有可靠约束。**先上日志、schema 校验和局部 VueUse，状态重构单独排期。**

---

## 1. 逐项评级与许可证核查

| # | 候选 | 评级 | 许可证 / GPL-3.0 | 结论理由 |
|---|---|---|---|---|
| 1 | **Pinia** | **可选** | MIT，兼容 | 状态收敛方向正确，但当前阶段迁移散状态风险高，不等于自动修复“返回首页空白/暂停恢复卡死”。应单独一个版本做。 |
| 2 | **VueUse** | **必引** | MIT，兼容 | 低风险、可 tree-shaking。`useDebounceFn`、`useIntersectionObserver`、`useImage`、`useEventListener` 正好覆盖图片加载、菜单失位、防抖等 bug 路径。只按需引入，不全量替换。 |
| 3 | **TanStack Virtual** | **可选** | MIT，兼容 | 媒体库大列表才需要。你当前媒体库规模如果不是几千条 DOM，不应现在上。 |
| 4 | **ThumbHash** | **可选** | MIT，兼容 | 海报占位对观感有提升，但不解决当前状态类 bug。轻量，适合后续 UI 版本。 |
| 5 | **sharp** | **不引** | Apache-2.0；但捆绑 libvips LGPL-2.1+，动态链接兼容 | 架构上你已经用 Rust sidecar，图片代理/缩放更应放在 Rust 侧或 Electron `nativeImage`，不要为转 WebP 引入一个 Node 原生依赖，增加安装包 15–30MB 和重打包成本。 |
| 6 | **node-vibrant** | **不引** | 通常 MIT，兼容；但维护差 | 取色做氛围光不是当前 bug 重点；依赖较重且版本偏旧/alpha，收益低。 |
| 7 | **Fuse.js** | **可选** | Apache-2.0，与 GPL-3.0 兼容 | 本地模糊搜索有价值，但不紧急。许可证无问题。 |
| 8 | **pinyin-pro** | **可选** | MIT，兼容 | 中文用户拼音搜索友好，但不解决当前稳定性。可作为搜索增强后续做。 |
| 9 | **ass-compiler** | **不引** | 常见 MIT，但需核对具体版本 | 维护度差，API 不稳。弹幕转 ASS 用自研小型序列化器更可控，不建议引入。 |
| 10 | **subtitle** | **不引** | 常见 MIT，兼容 | SRT 解析本身很简单；mpv 本身也能处理 SRT。当前没有理由为解析 SRT 引入一个低维护依赖。 |
| 11 | **opencc-js** | **可选** | MIT/ISC 类，兼容 | 繁简转换对港台用户有用，但词典体积不小，且不是稳定性瓶颈。 |
| 12 | **iconv-lite** | **可选** | MIT，兼容 | 只有 Node 侧解析外挂字幕时需要。若直接交给 mpv，mpv 也有编码处理能力。 |
| 13 | **electron-log** | **必引** | MIT，兼容 | 当前最该引入。主进程/preload/渲染层统一日志，轮转、分级、可收集，是修那批状态路径 bug 的诊断基础。 |
| 14 | **electron-window-state** | **可选** | MIT，兼容 | 能记住窗口位置大小，但 150% DPI/多显示器场景必须做边界校验，否则会恢复成屏幕外。非当前重点。 |
| 15 | **electron-context-menu** | **不引** | MIT，兼容 | 你已有 Reka UI/shadcn-vue 自定义 UI，原生日志右键菜单容易和 UI 风格冲突，价值不高。 |
| 16 | **Electron 内置 powerSaveBlocker / globalShortcut / crashReporter** | **必引 / 可选 / 可选** | Electron 内置，兼容 | `powerSaveBlocker` 播放防息屏应直接上，风险低。`globalShortcut` 等播放状态稳定后再接。`crashReporter` 需要上报服务端，否则本地价值有限。 |
| 17 | **mpv 脚本：SponsorBlock / 自动字幕下载** | **不引** | 取决于脚本；但主要不是许可问题 | SponsorBlock 依赖网络、元数据匹配，容易弄脏播放器状态机。自动字幕依赖第三方服务条款和可用性，不宜内置。mpv 脚本越多，`--wid` 嵌入模型越难排障。 |

### GPL-3.0 红旗小结

**没有发现直接禁止引入的许可证项。**  
MIT、ISC、BSD、Apache-2.0 都与 GPL-3.0 兼容；Apache-2.0 与 GPL-3.0 兼容，但与 GPL-2.0 不兼容，你的项目是 GPL-3.0，无碍。

真正需要留意的红旗：

- **sharp / libvips**：libvips 是 LGPL-2.1+，兼容，但要求动态链接并保留用户替换 libvips 的权利。Electron 打包时要 `asarUnpack`，附上 LGPL 许可文本和源码获取说明。规避方式：**优先用 Rust sidecar 的 `image`/`webp` 类 crate，或系统 libvips，而不是 Node sharp。**
- **node-vibrant / ass-compiler**：许可基本无害，但维护度差，质量风险比许可风险大。
- **SponsorBlock/自动字幕脚本**：风险不在 GPL，而在第三方服务条款、网络可用性和播放器状态干扰。

---

## 3. 迁移成本与风险

### Pinia：不要在修 bug 版做

Pinia 本身 API 现代、TypeScript 友好，迁移成本中等偏高，主要风险在：

- 现有服务器/播放/弹幕状态可能散落在 composables、组件内 `ref/reactive`、localStorage、IPC 回调里；
- 如果你直接把播放器句柄、mpv 状态、弹幕源都塞进 Pinia，容易出现响应式过度触发或初始化顺序错乱；
- 切服务器、返回首页这类 bug 可能不是“状态丢失”，而是组件 mount/unmount 生命周期与异步请求竞态。Pinia 能改善，但不能替代竞态治理。

**建议**：  
单独开一个“状态收敛版本”。先只建 `serverStore`、`playbackStore`、`danmakuStore`，约束单向依赖：`server → playback → danmaku`。老接口暂时保留为 wrapper，逐步切换。

### VueUse：可以本轮局部替换，但不要全面替换

VueUse 替换手写逻辑风险低，但要逐个做：

- 不要全局把所有 `setTimeout` 替换成 `useDebounceFn`；
- `useIntersectionObserver` 必须注意组件卸载时 cleanup，否则会造成隐藏路由回调；
- 图片加载逻辑替换时保留 race/cancel 语义，否则切服务器图片更容易乱；
- 优先只用它修复当前 bug 路径，不要动无关模块。

---

## 4. 你漏了什么高性价比轮子

以下是我认为比候选清单里多个“锦上添花”更值得看的三项：

1. **zod**  
   - 许可证：MIT，兼容。  
   - 解决：你架构是 Vue/Rust sidecar 走 JSON lines，最容易出现“错包/脏包导致前端状态崩坏”。用 zod 校验每条 IPC 消息，失败时显式报错，避免“返回首页空白”“弹幕拿到 0 条”这类无头 bug。  
   - 性价比极高。

2. **@floating-ui/vue**  
   - 许可证：MIT，兼容。  
   - 解决：菜单浮层错位闪烁。Reka UI 底层可能已有浮动定位，但如果你部分菜单是自己写的，直接上 `@floating-ui/vue` 可以精准修正定位。  
   - 注意：不要和 Reka UI 混用两套定位逻辑。

3. **@vueuse/electron**  
   - 许可证：MIT，兼容。  
   - 解决：把 `ipcRenderer` 变成响应式、可清理的 Vue 工具。暂停/恢复、切界面回播放器卡死这类路径，很多是 IPC 事件监听器泄漏或双绑问题，这个包能减少手写 IPC glue 出错概率。

不建议再引入更多 mpv 脚本；`--wid` 嵌入模式下，mpv 生态脚本越少越好。

---

## 5. 如果只引 3 个

**不限候选清单，我推荐当前修 bug 版只顺序引入这三个：**

### 1）electron-log  
- 验收标准：  
  - 主进程、preload、渲染层都能写同一套轮转日志；  
  - 覆盖服务器切换、路由 home、播放暂停/恢复、弹幕匹配源、菜单打开 5 条状态路径；  
  - 日志脱敏，不记录 token 和完整 URL；  
  - 能从用户环境收集到诊断包。

### 2）zod  
- 验收标准：  
  - 所有 sidecar JSON lines 消息都在边界处校验；  
  - 校验失败会进入统一错误路径，不再以 `as any` 进入业务状态；  
  - 用脏数据/半包数据模拟，不会导致首页空白或播放卡死。

### 3）VueUse core / @vueuse/electron  
- 验收标准：  
  - 菜单防抖、图片懒加载/加载状态、IPC 监听三处切换到 VueUse 后无新增 console 错误；  
  - 组件卸载后无残留 observer/listener；  
  - 切服务器图片、菜单闪烁、暂停恢复路径有明确日志对应。

**如果你严格限定在候选清单内**，则三件是：  
**electron-log → VueUse → Electron powerSaveBlocker。**

---

## 总评

这批轮子里，**真正治病的是 electron-log，以及漏项的 zod / floating-ui；VueUse 是可控且有收益的辅助；Pinia 是治本但需要择期手术；sharp、node-vibrant、TanStack、搜索类多数是锦上添花；ass-compiler、SponsorBlock/自动字幕，以及当前修 bug 版强推 Pinia，属于添乱。**
