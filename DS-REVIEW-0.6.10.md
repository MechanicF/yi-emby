# DS Review 0.6.10（deepseek-v4-pro-0813，整版）

范围：详情页其他服务器版本、代理明文、设置真分页、截图目录/更新通知 IPC 修摆设、删死代码。
用量：prompt 5,919 / completion 17,728 tokens（reasoning 16,848），233.9s。

## 结论：无 P1

### P2（全修）
1. `get_other_versions` 显示名优先级反了（自报名 > 用户名），与全站 `resolve_display_name` 相反。
   修：两处改 `resolve_display_name(&server.name, server.server_name, "用户名 @ 主机")`。
2. `answered` 用展示名去重，重名服慢服超时不进 failed，降级标注被吞。
   修：线程回传 `(server.id, display, r)`，`answered` 按 server.id 判断。

### P3
1. 剧集当前集匹配只比标题+季集，同名不同年份剧可能取错集媒体源。
   处置：部分接受。Series 候选本身已过 TMDB/年份校验；单集 `year` 是播出年≠剧集年份，加年份比对会误杀。ItemDto 未带 series_id，彻底修需扩 DTO，留作已知限制（同服同名不同年份双剧且季集相同才触发，版本行规格可能串，点进去详情本身正确）。
2. 过滤的是 active 服而非详情页所在服，深链/返回时自己列自己。
   修：前端 identity 带 `currentServerId`（props.serverId || activeServer()?.id），后端按它过滤，缺省回退 active；sidecar 分发同步。
3. `pickDirectory` Electron 分支无可选链，preload 缺方法会抛 TypeError。
   修：`window.yiemby?.pickDirectory?.() ?? null`。

## 复验
DS 修复后：cargo test、前端 build、acceptance-0610 干净重跑（见 PROGRESS 0.6.10 条）。
