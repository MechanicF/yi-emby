# 壹Emby (YiEmby)

一款为 Windows 打造的纯 Emby 桌面播放器：界面轻快、播放强劲，开箱即用。

不绑定任何服务器——填上你自己的 Emby 地址和账号就能看；每个服务器的媒体库分类
按它自己的结构生成，多台服务器随时切换。

![license](https://img.shields.io/badge/license-GPL--3.0-blue)
![platform](https://img.shields.io/badge/platform-Windows%2010%2F11-lightgrey)

## 下载安装

到 [Releases](https://github.com/MechanicF/yi-emby/releases) 下载最新版：

- **安装版** `壹Emby_x.y.z_x64-setup.exe`：双击安装，支持应用内自动更新
  （启动时静默检查，也可在「设置 → 软件更新」手动检查，签名校验后下载安装并自动重启）。
- **便携版** `壹Emby_x.y.z_portable.zip`：解压即用，不写注册表。

> 安装包暂未做代码签名，Windows SmartScreen 提示时点「更多信息 → 仍要运行」即可。

## 功能一览

- **多服务器**：保存/切换多台 Emby，自动探测地址路径、自动获取服务器名称；
  分类按每台服务器自己的媒体库生成，媒体库页卡片网格一目了然。
- **首页**：沉浸式顶栏 + 大图轮播「继续观看」，栏目可编辑排序；
  继续观看、收藏、最新入库、即将播出各自独立加载，慢服务器也不拖垮整页。
- **继续观看独立页**：全部在看内容网格展示，带进度条，可移除记录。
- **详情页**：真实评分、资源徽标（分辨率/编码/码率/体积）、多版本选择、
  音轨与双字幕预选、季集列表、章节跳转。
- **强劲播放**（内置 mpv）：直放优先，流地址自动适配不同服务器形态；
  音轨/主副双字幕切换、倍速、断点续播、进度回传 Emby、自动下一集与播放队列、
  实时加载速率与缓冲显示、时轴缩略图（thumbfast 实时生成，不依赖服务器）、
  跳片头（有章节标记时）、一键截图。
- **Anime4K 超分**：官方 v4 模式 A/B/C 与 A+A/B+B/C+A，各 Fast/HQ 两档，
  Restore/增强（Darken+Thin）开关，手动选择会被记住；播放中按 `A` 键循环切换。
- **DuckLog 观看记录**：设置里点登录完成授权，播放进度自动同步到 DuckLog。
- **弹幕**：按片名与集数自动匹配弹幕（繁简/别名/季集解析、候选评分排序、
  空源自动换源，播放页弹幕菜单可看候选并手动换源），透明度/字号/速度可调；
  可在设置中填写自定义弹幕接口地址（弹弹play 兼容协议），留空使用内置默认。
- **本地代理**：支持 http / socks5（可带账号密码），接口与播放流经代理，
  保存即时生效；海报图由界面直接加载。
- **L 冷灰主题**：冷灰浅色为默认观感（白卡 + 蓝点缀），深色可切换，
  播放页始终影院黑；沉浸式标题栏与界面融为一体。
- **大库流畅滚动**：媒体库网格虚拟滚动（万级条目只渲染可见行，
  设置里可关回普通网格）；收藏/搜索等列表增删有平滑过渡
  （尊重系统「减少动态效果」，设置里可关）。
- **热更新**：应用内检查更新，签名校验，下载安装后自动重启。

## 截图

见 Releases 页面附带截图（首页 / 媒体库 / 详情 / 播放页）。

## 使用说明

1. **添加服务器**：首次启动点「添加服务器」，填服务器地址
   （如 `https://emby.example.com:8920`，带不带 `/emby` 后缀都可以）、用户名、密码。
   密码只用于登录验证，不落盘保存。
2. **DuckLog**：「设置 → DuckLog 观看记录」点登录，在系统浏览器完成授权即可，
   无需填写任何密钥。
3. **弹幕**：「设置 → 弹幕」打开开关即可自动匹配；想用自己的弹幕服务，
   在自定义地址里填入弹弹play 兼容接口地址。
4. **代理**：「设置 → 本地代理」填 `http://127.0.0.1:7890` 或
   `socks5://127.0.0.1:1080` 形式的地址，可先点「测试连接」确认可用。
5. **Anime4K**：详情页或播放页选择档位；动漫建议「自动」或「高质量」，
   真人影片建议关闭。播放中按 `A` 切换。

常用快捷键：空格/`K` 暂停，`←`/`→` 快退/快进（Shift 大步），
`↑`/`↓` 音量，`F` 全屏，`A` Anime4K，`Esc` 返回。

## 已知限制

- 仅 Windows 10/11（x64）；暂无 macOS / Linux / 移动端版本。
- 不支持离线下载、直播电视、音乐库、一起看；仅支持 Emby（不含 Jellyfin/Plex）。
- 登录令牌与代理密码目前明文存于应用配置目录，后续版本将接入系统加密存储。
- 海报/背景图由界面直接加载，不经过本地代理。
- 个别服务器对客户端有额外限制时，个别功能（如时轴缩略图、章节图）可能不可用，
  界面会自动降级隐藏。

## 从源码构建

前置：Node 20+、Rust stable、Tauri 2 CLI。目标平台
`x86_64-pc-windows-msvc`（Windows 上直接构建，或 Linux 上用 cargo-xwin 交叉编译）。

```bash
cd frontend && npm install && npm run build
cd .. && cargo tauri build --target x86_64-pc-windows-msvc --bundles nsis
# Linux 交叉编译加：--runner cargo-xwin
```

二进制资源不随仓库分发，构建前自行放置（缺失时功能降级但可构建）：

- `src-tauri/resources/mpv/`：mpv Windows 版（mpv.exe 等）
- `frontend/src/assets/fonts/`：思源黑体/宋体子集 woff2（缺失回退系统字体）
- `src-tauri/icons/`：应用图标 png/ico

Anime4K shaders 已随仓提供（MIT，见 THIRD-PARTY.md）。

## 致谢

- [mpv](https://mpv.io/) — 播放核心
- [Anime4K](https://github.com/bloc97/Anime4K) — 实时超分 shader
- [Tauri](https://tauri.app/) / [Vue](https://vuejs.org/) — 应用框架与界面
- [DuckLog](https://ducklog.feifeiduck.cn) — 观看记录同步
- 思源字体（Noto Sans/Serif SC，SIL OFL）
- [thumbfast](https://github.com/po5/thumbfast)（MPL-2.0）— 时轴缩略图
- [Danmaku](https://github.com/weizhenye/Danmaku)（MIT）— 弹幕渲染引擎
- [lru-cache](https://github.com/isaacs/node-lru-cache)（BlueOak-1.0.0）— 海报图片缓存
- Tauri 官方插件 single-instance / dialog / notification / updater（MIT/Apache-2.0）

第三方组件与许可证详见 [THIRD-PARTY.md](THIRD-PARTY.md)。

## 许可证

[GPL-3.0](LICENSE)。欢迎提 Issue 反馈问题与建议，测试愉快！
