# 壹Emby 0.6.10 设置逐项实证审计

原则（Simon 2026-12-22 定版）：后台有的设置，全都需要有用。不生效的修或删，重复控件也算摆设。
验证方式：代码路径 grep + NC 真 Electron 三 stub 验收（acceptance-0610，17/17 PASS）+ cargo test 112/112。
设置页已改真分页：只渲染当前分类（v-if），保存条常驻底部，切分类未保存改动不丢失（验收实证）。

## 通用
| 设置 | 生效路径 | 验证结果 |
|---|---|---|
| 媒体库虚拟滚动 library_virtual | config.rs → LibraryView.vue 行虚拟化开关，关回退全量网格 | 0.6.8 验收 10000 条基准+flag 回退实证；本版 grep 路径完整 |
| 列表动效 list_animation | config.rs → utils/autoAnimate.js 双门（系统 reduced-motion + 本开关） | 0.6.8 验收实证 |
| 首页栏目 home_layout | config.rs → HomeView.vue 栏目顺序/显隐；设置内「编辑」跳首页编辑模式；保存时保留不覆盖 | grep 路径完整，保存保留逻辑在 SettingsView |
| DuckLog 登录/登出/状态 | commands.rs OAuth PKCE 127.0.0.1:28822，状态只在设置页显示，client_id 不展示 | 真机登录已验（2026-12-22）；记录落地待真机确认 |

## 网络
| 设置 | 生效路径 | 验证结果 |
|---|---|---|
| 代理模式 proxy_mode（直连/系统/自定义，默认系统） | config.rs → lib.rs set_current_proxy 全局：Emby API/图片代理/弹幕/DuckLog/TMDB/mpv 流/更新器 | 验收：自定义代理经真实 tiny HTTP proxy 全链路跑通三 stub |
| 代理地址 proxy_url | 同上；裸地址自动补 http://；mpv 收 --http-proxy+环境变量 | **0.6.10 改明文 type=text 直接显示，无眼睛开关**（Simon 定版）；验收断言 type=text、值明文、无眼按钮 |
| 代理日志脱敏 | util::redact_userinfo → `user:***@host`；mpv/更新器/图片代理日志同走脱敏；校验错误不回显原文 | 验收 checks.txt：测试密码在 yiemby.log 出现 0 次，脱敏行存在 |
| 忽略 SSL ignore_ssl | config.rs → emby.rs/util.rs/imgproxy.rs HTTP client 构建 | grep 全路径 |
| TMDB API Key | config.rs → commands.rs TMDB 热门；留空用内置默认，UI 不显示默认 | grep 路径完整；默认 key 二进制 XOR、源码/仓库无明文 |

## 视频
| 设置 | 生效路径 | 验证结果 |
|---|---|---|
| Anime4K 默认档位/线条修复/线条加深 | config.rs → commands.rs → 详情预选/播放菜单/设置三处同步 | 历版验收+真机菜单已验 |
| 硬解 hwdec | config.rs → state.rs → mpv.rs `--hwdec=` | grep 全路径 |
| GPU 适配器 gpu_adapter | config.rs → mpv.rs `--d3d11-adapter=` | grep 全路径 |
| SDR 转 HDR sdr_to_hdr | config.rs → mpv.rs `--inverse-tone-mapping=yes --target-peak=1000` | grep 全路径 |

## 字幕
| 设置 | 生效路径 | 验证结果 |
|---|---|---|
| 字幕样式/字体/颜色 sub_style/font/color | config.rs → mpv.rs `--sub-font/--sub-color`+样式参数；设置页实时预览 | grep 全路径 |
| 副字幕独立样式 sub2_* | mpv 无法独立应用 | **已删**：前端表单字段与回传移除，UI 明示主/副字幕共用一套样式（后端兼容字段保留不展示） |

## 弹幕
| 设置 | 生效路径 | 验证结果 |
|---|---|---|
| 弹幕开关/自定义接口 | config.rs → commands.rs 匹配/评论；留空用内置默认，DTO 回空、UI 不写明地址 | 0.6.7 验收：关弹幕零新增请求实证 |
| 不透明度/字号/速度/样式/字体/颜色/强制/行高 | PlayerView ASS 生成（secondary-sid 注入 mpv），改设置才重建 ASS | 0.6.4/0.6.7 验收 ASS move/override=no 实证 |

## 缓存
| 设置 | 生效路径 | 验证结果 |
|---|---|---|
| 截图目录 screenshot_dir | config.rs → commands.rs 截图落盘+缓存统计 | **摆设已修**：旧版调 Tauri dialog 插件，Electron 下必失败；0.6.10 改 Electron 原生 IPC `yiemby:pick-directory`（main.js dialog.showOpenDialog + preload pickDirectory） |
| 图片缓存上限/刷新天数 image_cache_mb/refresh_days | config.rs → lib.rs/imgproxy.rs LRU | grep 全路径 |
| 播放缓存保留/上限/目录 play_cache_* | config.rs → mpv.rs `--demuxer-cache-dir` 等 | grep 全路径 |
| 缓存统计/清理 | commands.rs cache_stats/clear_cache（安全目录守卫） | grep 路径完整 |

## 关于
| 设置 | 生效路径 | 验证结果 |
|---|---|---|
| 检查/安装/取消更新+进度 | Electron main 拦截 check/install/cancel_update，增量签名 manifest+全量兜底，真实字节进度 | 0.6.4 进度实证；增量闭环待真机 |
| 更新系统通知 | **摆设已修**：旧版调 Tauri notification 插件，Electron 下静默失败；0.6.10 改 Electron 原生 IPC `yiemby:notify`（Notification） | 代码路径完整 |

## 删除的死代码
- `duckAdvanced` ref：无模板 UI，已删。
- `sub2_style/sub2_font/sub2_color` 前端字段：未渲染未回传，已删（见字幕行）。

## 已知限制（明示，非摆设）
- 代理密码与 Emby token 仍明文存 config.json，DPAPI 待做；日志已脱敏。
- 副字幕与主字幕共用样式（mpv 限制），UI 已明示。
