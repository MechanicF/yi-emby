# 壹Emby (YiEmby)

纯 Emby Windows PC 播放器：Tauri 2（Rust 核心）+ Vue 3 界面，mpv 内嵌播放，
Anime4K 内置，DuckLog 记录播放历史，弹幕接口可选。
不绑定任何服务器，用户自填 Emby 地址 + 账号，分类按各服务器自己的媒体库生成。

![license](https://img.shields.io/badge/license-GPL--3.0-blue)

## 功能

- 多服务器保存/切换，登录自动探测 `base` 与 `base/emby` 两种路径，自动获取服务器名
- 首页：沉浸顶栏 + Hero 轮播继续观看，Bento 区块可编辑排序；继续观看/最近添加/收藏/即将播出独立降级
- 片库浏览、搜索、详情一屏（真实评分、资源徽标、版本选择、音轨/双字幕/Anime4K 预选、季集、章节）
- mpv `--wid` 内嵌直放优先：流地址候选链自动切换、音轨/主副字幕、倍速、断点续播、
  进度回传 Emby、自动下一集 + 队列、磁盘缓存、实时加载速率、时轴缩略图（Trickplay/BIF）、
  跳片头（有章节标记时）、截图
- Anime4K 关/快速/高质量/自动：按分辨率与动画/真人适配，播放中 A 键切换
- DuckLog：内置公开 client_id，点登录走 OAuth PKCE（回调 127.0.0.1:28822），播放自动 scrobble
- 弹幕：弹弹play 兼容接口（默认 https://dm.1e.lol，可改），按标题+集数自动匹配
- 本地代理：http/socks5（可带账号密码），Emby/DuckLog/弹幕/播放流经代理，改后即时生效；
  海报图由 WebView 直接加载不走代理
- 浅色暖纸白 / 深色影院双主题，原生标题栏颜色跟随主题

## 截图

见仓库 Releases 附带截图（首页/详情/播放页）。

## 构建

前置：Node 20+、Rust stable、Tauri 2 CLI；Windows 目标
`x86_64-pc-windows-msvc`（在 Windows 上直接构建，或 Linux 上用 cargo-xwin 交叉编译）。

```bash
cd frontend && npm install && npm run build
cd .. && cargo tauri build --target x86_64-pc-windows-msvc --bundles nsis
# Linux 交叉编译加：--runner cargo-xwin
```

二进制资源不入库，构建前自行放置（缺失时功能降级但可构建）：

- `src-tauri/resources/mpv/`：mpv Windows 版（mpv.exe 等，见该目录 README）
- `frontend/src/assets/fonts/`：思源黑体/宋体子集 woff2（见该目录 README，缺失回退系统字体）
- `src-tauri/icons/`：应用图标 png/ico

Anime4K shaders 已随仓提供（MIT，见 THIRD-PARTY.md）。

## 已知限制

- Emby/DuckLog token 与代理密码明文存于应用配置目录 config.json（后续接 DPAPI）
- 安装包未签名，SmartScreen 会提示
- 仅 Windows；图片 URL 带 api_key（本地图片代理规划中）

## 许可

GPL-3.0，见 LICENSE。第三方组件见 THIRD-PARTY.md。
