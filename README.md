# 壹Emby (YiEmby)

一款为 Windows 打造的 Emby 桌面播放器：多台服务器统一管理，mpv 内嵌播放，
弹幕、Anime4K 超分、观看记录同步开箱即用。

不预置、不绑定任何服务器——填上你自己的 Emby 地址和账号就能看。
每台服务器的媒体库分类按它自己的结构生成；同一部片在多台服务器上都有时，
详情页会列出各服务器的版本规格，由你自己挑想看的那一版。

![license](https://img.shields.io/badge/license-GPL--3.0-blue)
![platform](https://img.shields.io/badge/platform-Windows%2010%2F11-lightgrey)
![release](https://img.shields.io/github/v/release/MechanicF/yi-emby)

## 截图

| 首页 | 详情页（其他服务器版本） |
| --- | --- |
| ![首页](docs/screenshots/home.png) | ![详情页](docs/screenshots/detail-versions.png) |

| 播放页 | 设置 |
| --- | --- |
| ![播放页](docs/screenshots/player.png) | ![设置](docs/screenshots/settings.png) |

> 截图中的服务器名称已遮挡；界面为冷灰浅色主题（唯一主题），播放页保持影院黑底。

## 下载安装

到 [Releases](https://github.com/MechanicF/yi-emby/releases) 下载最新版：

- **安装版** `YiEmby_x.y.z_x64-setup.exe`：双击安装到当前用户目录，
  支持应用内更新。
- **便携版** `YiEmby_x.y.z_portable.zip`：解压即用，不写注册表。

> 安装包暂未做代码签名，Windows SmartScreen 提示时点「更多信息 → 仍要运行」即可。

### 更新

应用内检查更新（启动时静默检查，也可在「设置 → 关于」手动检查），
下载过程有真实进度条，可取消、可重试。多数版本走**增量更新**：
只下载发生变化的文件（签名清单校验完整性），替换后自动重启，
不用每次重装整个安装包；当版本跨度需要整包更新时，会自动改走完整安装包并说明原因。

## 功能亮点

- **多服务器管理**：保存/切换多台 Emby 服务器，地址自动补全协议与路径探测，
  自动获取服务器名称；分类按每台服务器自己的媒体库（Views）生成，
  切服即换整套分类。首页为当前服务器的杂志流布局（大图轮播 + 继续观看 /
  最新入库 / 收藏等栏目，栏目可编辑排序与显隐）。
- **其他服务器版本**：详情页右侧列出同一资源在其他已添加服务器上的版本
  （分辨率 / HDR / 编码 / 码率 / 体积 / 音轨字幕数 / 观看进度），
  优先按 TMDB ID 精确匹配，无 TMDB 信息时按标题+年份+类型匹配；
  点击即可切换到该服务器的详情页播放，返回可回到原服务器。
  慢服务器超时会自动跳过并标注，不拖慢详情页打开。
- **聚合搜索**：一次搜索并行查询全部已添加服务器，结果按服务器分组、
  同片去重，点击自动切到对应服务器打开详情。`Ctrl+K` 命令面板可快速
  导航、切服与发起搜索。
- **mpv 内嵌播放**：直放优先，播放流地址自动适配不同服务器形态；
  音轨/主副双字幕切换、倍速、断点续播、进度回传 Emby、自动下一集与
  选集队列、章节跳转、跳片头（有章节标记时）、一键截图，
  播放中实时显示下载速率与缓冲时长。播放状态由后端状态机统一管理，
  暂停/快进/切集的状态同步更可靠。
- **弹幕**：按片名与集数自动匹配（标题规范化、别名与季集版式解析、
  候选评分排序），匹配到空源/稀疏源会自动换源；弹幕以 ASS 轨道注入 mpv
  渲染，滚动/顶部/底部模式齐全。播放页弹幕弹窗可查看当前匹配状态与候选列表、
  手动换源，并即时调节透明度/字号/速度。设置中可开关弹幕，
  也可填写自己的弹幕接口地址（弹弹play 兼容协议），留空使用内置接口。
- **Anime4K 超分**：内置官方 v4.0.1 预设，中文档位一目了然——
  通用修复 / 柔和修复 / 降噪超分 / 双段强修复 / 双段柔和修复 / 降噪加修复，
  各分快速/高质量两档，另有线条修复与线条增强开关；详情页可预选、
  播放中可随时切换（`A` 键循环），手动选择会被记住；
  1080p 只做线条修复不放大、4K 自动关闭，真人影片默认关、动漫默认开。
- **DuckLog 观看记录**：设置里点登录，在系统浏览器完成授权即可，
  播放开始/暂停/结束自动同步到 DuckLog（观看达 80% 计为已看），
  无需填写任何密钥。
- **全局代理**：直连 / 系统代理（默认）/ 自定义地址三种模式，
  支持 http / socks5（可带账号密码）；开启后服务器接口、海报图片、
  弹幕、观看记录与播放流全部经代理，没有例外，保存即时生效。
- **图片本地缓存**：海报/背景图经本地图片代理加载并落盘缓存
  （上限与更新间隔可在设置中调整），坏缓存自动自愈重拉。
- **大库流畅滚动**：媒体库网格虚拟滚动，只渲染可见行，
  万级条目滚动依然顺滑（设置中可开关）；列表增删带轻量动效，
  系统开启「减少动态效果」时自动关闭。
- **设置真分页**：通用 / 网络 / 视频 / 字幕 / 弹幕 / 缓存 / 关于
  七个分类点哪类看哪类，每项设置均真实生效（逐项审计见
  [SETTINGS-AUDIT-0.6.10.md](SETTINGS-AUDIT-0.6.10.md)）。

## 使用说明

1. **添加服务器**：首次启动点「添加服务器」，填服务器地址
   （如 `https://emby.example.com:8920`，带不带协议、带不带 `/emby`
   后缀都可以，会自动补全探测）、用户名、密码。
   密码只用于登录验证，不落盘保存。再添加更多服务器后，
   顶栏可随时切换，搜索与「其他服务器版本」会自动覆盖全部服务器。
2. **代理**：「设置 → 网络」选择代理模式；自定义时填
   `http://127.0.0.1:7890` 或 `socks5://127.0.0.1:1080` 形式的地址
   （裸 `127.0.0.1:7890` 也可，会自动补协议），可先点「测试连接」确认。
3. **弹幕**：「设置 → 弹幕」打开开关即可自动匹配；想用自己的弹幕服务，
   在自定义地址里填入弹弹play 兼容接口地址，留空则用内置接口。
   播放中点弹幕按钮可看匹配状态、换源与调节样式。
4. **Anime4K**：详情页右侧或播放页菜单选择档位；动漫建议「通用修复」，
   老番/低清源可试「降噪超分」，真人影片建议关闭。播放中按 `A` 循环切换。
5. **DuckLog**：「设置 → 通用 → DuckLog 观看记录」点登录，
   在系统浏览器完成授权即可。

### 快捷键（播放页）

| 按键 | 作用 |
| --- | --- |
| 空格 / `K` / 点击画面 | 暂停 / 继续 |
| `←` / `→` | 快退 / 快进 10 秒（`Shift` 为 30 秒） |
| `↑` / `↓` / 滚轮 | 音量增减 |
| `M` | 静音 / 恢复 |
| `F` | 全屏 |
| `A` | Anime4K 档位循环 |
| `N` | 下一集 |
| `Q` | 选集队列开关 |
| `S` | 跳过片头（有标记时） |
| `P` | 截图 |
| `Esc` | 关闭菜单 / 返回 |
| `Ctrl+K` | 命令面板（非播放页） |

## 已知限制

- 仅 Windows 10/11（x64）；暂无 macOS / Linux / 移动端版本。
- 仅支持 Emby（不含 Jellyfin / Plex）；不支持离线下载、直播电视、
  音乐库、一起看。
- 登录令牌与代理密码目前明文存于应用配置目录，后续版本将接入系统加密存储；
  请勿把配置目录分享给他人。
- 个别服务器对客户端有额外限制时，个别功能可能不可用，界面会自动降级隐藏。
- 首页大图轮播使用 TMDB 热门数据（内置默认 Key，可在「设置 → 网络」
  填自己的 API Key 覆盖）；无网络或 Key 不可用时自动回退为服务器内容。

## 从源码构建

架构：Electron 壳 + Vue 3 前端 + Rust sidecar 后端（Emby API / mpv 控制 /
弹幕 / 代理 / 更新），mpv 以子窗口方式内嵌播放。

```
electron/    Electron 主进程、preload、sidecar 客户端、打包脚本
frontend/    Vue 3 界面（Vite 构建）
sidecar/     Rust sidecar 入口（JSON Lines 协议）
src-tauri/   Rust 业务核心（sidecar 复用；历史 Tauri 壳已停用）
```

前置：Node 20+、Rust stable。目标平台 `x86_64-pc-windows-msvc`
（Windows 上直接构建，或 Linux 上用 cargo-xwin 交叉编译）。

```bash
# 前端
cd frontend && npm install && npm run build

# Rust sidecar（Windows 目标）
cargo build --release --target x86_64-pc-windows-msvc -p yiemby-sidecar

# Electron 打包（Windows）
cd ../electron && npm install && npm run dist
```

二进制资源不随仓库分发，构建前自行放置（缺失时相应功能降级但可构建）：

- `src-tauri/resources/mpv/`：mpv Windows 版（mpv.exe 等）
- `frontend/src/assets/fonts/`：思源黑体/宋体子集 woff2（缺失回退系统字体）
- `src-tauri/icons/`：应用图标 png/ico

Anime4K shaders 已随仓提供（MIT，见 [THIRD-PARTY.md](THIRD-PARTY.md)）。

## 致谢

- [mpv](https://mpv.io/) — 播放核心
- [Anime4K](https://github.com/bloc97/Anime4K) — 实时超分 shader
- [Electron](https://www.electronjs.org/) / [Vue](https://vuejs.org/) — 应用框架与界面
- [DuckLog](https://ducklog.feifeiduck.cn) — 观看记录同步
- [TanStack Virtual](https://tanstack.com/virtual) — 媒体库虚拟滚动
- [AutoAnimate](https://auto-animate.formkit.com/) — 列表动效
- 思源字体（Noto Sans/Serif SC，SIL OFL）

第三方组件与许可证详见 [THIRD-PARTY.md](THIRD-PARTY.md)。

## 许可证

[GPL-3.0](LICENSE)。欢迎提 Issue 反馈问题与建议，测试愉快！
