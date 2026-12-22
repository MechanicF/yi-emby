# DS Review 0.6.4（deepseek-v4-pro-0813，2026-12-23）

增量审查：imgproxy 坏缓存自愈/鉴权头/限流、config 图片缓存规范化、
图片占位重试、焦点恢复、首页 reveal failsafe、更新进度/取消。
首调 max_tokens 16000 被 reasoning 吃满正文为空；补调 32000 拿回
结论（prompt 9875 / total 21379 tokens）。

## P2（全部已修）
- FallbackImg watch 数组引用重置 stage → 按内容 JSON 比较 + 卸载清 timer。
- hot-update out.end() 未等 finish 即校验 → await finish/error。
- 清单 size 不强制 → verifyManifest 强制 size>0（pack 脚本本就写 size）。
- drain 等待不响应 abort → drain/abort 竞速 Promise。
- 全量更新 autoDownload=true 且 token 后建 → autoDownload=false，token 先建。
- AVIF/BMP 只 sniff 不验完整 → BMP 头大小校验、AVIF box 链走完校验。
- imgproxy fresh 读竞态 502 → 读失败落网络重拉。

## P3（已修/接受）
- FallbackImg 800ms timer 卸载清理：已修。
- hot-update todo 为空回退全量：改返回 false，上层报已是最新。
- PosterCard onImgRef 重复触发、App failsafe timer 积压、
  PlayerView 焦点恢复 reportRectBurst 频率、Settings total=0 显示：
  评估为低风险，记录在案，本版未改（避免修 bug 版扩大改动面）。

## 二批增量（弹幕/暂停/菜单/日志/数据目录）
首调被 SIGTERM 无正文，精简 prompt 补调拿回（total 7940 tokens）。
DS 报 P1×5/P2×8/P3×5，逐条核对：
- 已修：ASS 缓存 key 加首/中/尾内容指纹，防同集换源误命中。
- 不成立（摘要未含细节）：日志轮转有 LOG_LOCK 串行；菜单有 showToken
  序列号防旧响应覆盖；空格输入框守卫在 preventDefault 之前；
  migrate rename 失败有 copy+delete 兜底；菜单窗隐藏时不拦截点击，
  显示时 PAD 透明区拦截属预期（点菜单外关闭走主窗 blur/hide）。
- 接受：SPACE 双通道（mpv 子窗/渲染层焦点互斥，不会双触发）；
  secondary override=no 对双字幕副轨保留其自带样式为预期行为；
  迁移旧日志只保留尾部 1MB（排障价值在尾部）；逐环日志量可控
  （pause/ui_log 低频），轮转封顶 3MB。
