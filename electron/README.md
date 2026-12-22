# 壹Emby Electron 版骨架

与现有 Tauri 版并行的 Electron 壳：复用 `../frontend` 的 Vue 前端，Rust 后端
改为独立子进程（sidecar），主进程只做窗口/IPC/进程管理。不改动
`frontend/src` 与 `src-tauri` 的任何代码；前端适配（把 `@tauri-apps/api`
换成 `window.yiemby`）是后续独立一步，见文末。

```
electron/
  package.json          electron + electron-builder 配置
  src/
    main.js             主进程：无边框窗口、单实例、系统代理、窗控 IPC
    preload.js          contextBridge 暴露 window.yiemby
    sidecar.js          Rust sidecar 子进程客户端（JSON Lines）
    window-state.js     窗口位置/大小/最大化状态持久化
  resources/
    yiemby-sidecar.exe  开发期放这里（不入库，见 resources/README.md）
```

## 架构与协议

```
renderer (Vue) ── window.yiemby.invoke/on ──▶ preload ──IPC──▶ main
                                                                  │ stdin/stdout
                                                                  ▼ JSON Lines
                                                        yiemby-sidecar.exe (Rust)
```

### sidecar 协议（stdin/stdout，JSON Lines）

一行一个 JSON 对象，UTF-8，`\n` 结尾。**stdout 只许走协议**，日志一律写
stderr（主进程会转发到控制台并保留尾部用于报错）。

请求（main → sidecar）：

```json
{"id": 1, "cmd": "get_items", "args": {"parentId": "abc", "start": 0, "limit": 60}}
```

响应（sidecar → main，二选一，`id` 与请求对应，可乱序返回）：

```json
{"id": 1, "ok": true, "result": {"items": []}}
{"id": 1, "ok": false, "error": "服务器连接失败: ..."}
```

事件（sidecar → main，任意时刻主动推送）：

```json
{"event": "player-state", "payload": {"paused": false, "positionSec": 12.3}}
```

约定：

- `cmd` 与现有 Tauri command 同名（`list_servers` / `get_home` / `play` /
  `player_cmd` / `set_video_rect` …），`args` 沿用前端现传的 camelCase 键名
  （Tauri v2 本来就是 JS camelCase → Rust snake_case，sidecar 侧用
  `#[serde(rename_all = "camelCase")]` 或手动取键即可）；嵌套结构体
  （如 `settings`）保持现有 serde snake_case 字段不变。
- `result` 形状与现有 Tauri command 返回值一致，前端无需改数据层。
- `error` 为字符串，前端按现有 `throw new Error(...)` 路径处理。
- sidecar 收到 stdin EOF 应自行退出（主进程关窗/退出时先关 stdin，
  1.5s 不退则 kill）。
- sidecar 崩溃时所有 pending invoke 以「sidecar exited …」reject，
  下一次 invoke 自动重启进程；渲染层同时收到 `sidecar-exit` 事件。
- 默认无 invoke 超时（`play` / `ducklog_login` / `install_update` 可能
  合法地跑很久）；需要时设 `YIEMBY_SIDECAR_TIMEOUT_MS`。

### sidecar 启动环境

主进程 spawn sidecar 时注入（cwd = resources 目录）：

| 环境变量 | 含义 |
| --- | --- |
| `YIEMBY_RESOURCES_DIR` | 资源目录，内含 `mpv/`、`shaders/`、`mpv-scripts/`（thumbfast.lua）、`yiemby-sidecar.exe` |
| `YIEMBY_USER_DATA_DIR` | Electron userData 目录，配置/缓存放这里与壳共用一个 profile |
| `YIEMBY_APP_VERSION` | 应用版本（package.json version） |
| `YIEMBY_WINDOW_HANDLE` | 主窗口 HWND 十进制字符串，供 mpv `--wid` 嵌入；窗口重建时主进程重启 sidecar 刷新它 |

### 渲染层 API（preload 暴露）

```js
window.yiemby.invoke(cmd, args?)        // -> Promise<result>，转发 sidecar
const off = window.yiemby.on(event, cb) // cb(payload)，返回取消订阅函数
window.yiemby.window.minimize()
window.yiemby.window.toggleMaximize()   // -> Promise<boolean> 是否已最大化
window.yiemby.window.close()
window.yiemby.window.isMaximized()      // -> Promise<boolean>
window.yiemby.window.getState()         // -> {maximized, fullscreen, focused, bounds, scaleFactor}
window.yiemby.window.getNativeHandle()  // -> HWND 字符串 | null
window.yiemby.window.onStateChanged(cb) // 同 on('window-state', cb)
window.yiemby.platform                  // 'win32'
window.yiemby.versions                  // {electron, chrome, node}
```

扁平别名：`yiemby.minimize / toggleMaximize / closeWindow / isMaximized`。

主进程自身推送的事件（与 sidecar 事件同一通道）：

- `window-state`：最大化/全屏/焦点/尺寸变化，payload 同 `getState()`。
- `sidecar-started`：`{pid, path}`。
- `sidecar-exit`：`{code, signal, expected}`（启动失败时另有 `error`）。

安全姿势：`contextIsolation: true`、`nodeIntegration: false`、
`sandbox: true`；外链一律 `shell.openExternal`，页内导航只放行
`file://` 与 dev server origin；设备权限默认拒绝（仅放行 notifications）。

### 窗口与会话

- 无边框（`frame: false`），1280×800、最小 960×600，底色 `#f6f3ec`
  与 Tauri 版一致防白闪；标题栏拖拽靠前端 CSS
  `-webkit-app-region: drag`，窗控按钮区 `no-drag`（前端适配时加）。
- 单实例锁：二次启动聚焦已有窗口。
- 窗口状态存 `<userData>/window-state.json`（bounds + maximized +
  fullscreen），恢复时校验与任一显示器 workArea 有交集，防开到屏外。
- `session.defaultSession.setProxy({mode: 'system'})`：渲染层流量
  （海报、弹幕 API、更新检查）跟随系统代理。

## 开发运行

前置：Node ≥ 18；前端先构建或起 dev server；sidecar exe 就位。

```powershell
# 1) 前端（二选一）
cd ..\frontend; npm run build          # 产物 frontend/dist，主进程直接加载
# 或 npm run dev                        # http://127.0.0.1:5173

# 2) sidecar：把 Rust 构建产物拷到 electron\resources\yiemby-sidecar.exe
#    或用环境变量指到任意路径（开发期推荐，免拷）：
$env:YIEMBY_SIDECAR_PATH = "C:\path\to\yiemby-sidecar.exe"

# 3) Electron 壳
cd ..\electron
npm install
npm start                              # 加载 ../frontend/dist/index.html
$env:YIEMBY_DEV_SERVER_URL = "http://127.0.0.1:5173"; npm start   # dev server + DevTools
```

环境变量一览：

| 变量 | 作用 |
| --- | --- |
| `YIEMBY_DEV_SERVER_URL` | 前端 dev server 地址（亦认 `VITE_DEV_SERVER_URL` / `ELECTRON_RENDERER_URL`）；设置后自动开 DevTools |
| `YIEMBY_FRONTEND_DIST` | 含 `index.html` 的目录，覆盖默认查找（打包版 asar 内 `frontend/dist`，开发版 `../../frontend/dist`） |
| `YIEMBY_SIDECAR_PATH` | sidecar exe 路径，覆盖默认 `resources/yiemby-sidecar.exe` |
| `YIEMBY_SIDECAR_ARGS` | sidecar 额外 CLI 参数，JSON 数组字符串，如 `'["--verbose"]'` |
| `YIEMBY_SIDECAR_TIMEOUT_MS` | invoke 超时毫秒，缺省 0 = 不超时 |

sidecar 缺失时窗口照常打开、控制台与 `sidecar-exit` 事件报错，
每次 invoke 重试启动——方便先调 UI 再接后端。

## 打包（electron-builder）

```powershell
cd frontend; npm run build; cd ..\electron
# 确认 resources\yiemby-sidecar.exe 已就位（缺失则打包直接失败，防发空包）
npm install
npm run dist          # NSIS 安装包 + portable，产物在 electron\dist-electron\
npm run dist:nsis     # 只出安装包
npm run pack          # 只出解包目录（--dir），快速验证 extraResources
```

`package.json` 的 `build` 配置要点：

- `appId: lol.1e.nepemby`、`productName: 壹Emby`，与 Tauri 版一致
  （同机升级/快捷方式不打架）；版本号与 Tauri 版手动同步。
- Windows x64 双目标：`nsis`（非 oneClick、可改安装目录、桌面/开始菜单
  快捷方式）+ `portable`。
- `files`：`src/**` + `package.json` + `../frontend/dist` 映射为 asar 内
  `frontend/dist`。
- `extraResources`（落到安装目录 `resources/`，即 `process.resourcesPath`）：
  - `resources/yiemby-sidecar.exe` → `yiemby-sidecar.exe`
  - `../src-tauri/resources/mpv` → `mpv/`（mpv.exe 等构建期注入的文件）
  - `../src-tauri/resources/shaders` → `shaders/`（Anime4K）
  - `../src-tauri/resources/mpv-scripts` → `mpv-scripts/`（thumbfast.lua）
- 图标复用 `../src-tauri/icons/icon.ico`。
- 产物目录 `dist-electron/`，不与 Tauri 版 `../dist/` 混。

注意：`src-tauri/resources/mpv/` 目前仓库里只有 README，mpv.exe 是构建机
注入的——Electron 打包前同样要确认 mpv 二进制已放进去，否则包里只有说明文件。
自动更新（electron-updater）未接：现有 Tauri updater 的 `latest.json`
格式不通用，接的时候再单独设计，别顺手混。

## 前端适配清单（后续，不在本骨架内）

`frontend/src` 目前走 `@tauri-apps/api`，切 Electron 时改三处即可：

1. `src/api/client.js`：`isTauri` 判定加 `window.yiemby` 分支，
   `invoke(cmd, args)` → `yiemby.invoke(cmd, args)`，
   `listen(event, handler)` → `yiemby.on(event, (payload) => handler({payload}))`
   （注意 Tauri handler 收 `{payload}`，yiemby 的 cb 直接收 payload）。
2. `src/components/WindowControls.vue`：`getCurrentWindow()` 换
   `yiemby.window`（minimize/toggleMaximize/close/isMaximized +
   `onStateChanged` 刷新最大化图标）；关窗前 `request_close` 流程不变。
3. 标题栏 CSS 加 `-webkit-app-region: drag`，按钮/可交互区 `no-drag`；
   dialog/notification 两个 Tauri 插件的调用点需另找 Electron 等价物
   （主进程 IPC 或纯前端实现）。
