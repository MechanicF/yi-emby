# DS Review 0.6.6 Batch1 播放状态机

- 模型：deepseek-v4-pro-0813（DTMaaS，models 探活 200）
- 首发 max_tokens 24000 全被 reasoning 吃掉、content 空；复发 48000
  （total 34,571 tokens，cached 9,728）得结论：**无 P1**。

## P2（全修）

1. loading 期 seek+pause 同时排队，`else if` 丢 pause 意图
   → `Action::SeekThenPause` 按 seek→pause 落地 + 单测。
2. 真实 pause/start 转换距上次上报 <3s 时 DuckLog 被节流吞掉、
   trailing 补报不带 DuckLog → DuckLog 与进度节流解耦，
   被节流时单独 spawn DuckLog。
3. stop/Error 后迟到 EOF 改相位为 Ended → 终态一律拒绝 EOF + 单测。
4. SeekIntent `want_report` 可能立即报旧位置 → 置 false，
   seek 上报只走 deferred/tick。
5. CandidateRetry 未重置 `resync_done`，换候选后不再纠偏 → 重置。

## P3（全修）

1. Error 后 stop 产生 Error->Stopping 假转换 → 终态不改相位。
2. Start seq 跳 2 → 统一结尾递增。
3. toggle 未 sync_snapshot → 调用后显式同步。

## 自查追加（DS 前已修）

- 暂停周期上报去重最多跳 3 周期，60s 必报（HTTP 失败自愈）。
- 非状态机字段（音量等）变化也 bump seq，防前端守卫误丢。
- 前端 pendingPause 在命令失败时清除。
