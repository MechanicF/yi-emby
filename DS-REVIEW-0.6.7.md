# DS review 0.6.7 Batch2 弹幕候选版

- 模型：deepseek-v4-pro-0813（蚂蚁数科 DTMaaS），2026-12-23
- 首发 max_tokens 32000 reasoning 吃满空回；精简 prompt 复发 total 33,739 tokens（prompt 17,516 / completion 16,223，reasoning 15,526）

## 结论与处置

- P1×2 已修：`strip_season_tokens` Season+Part 同现时 lower 索引越界 panic（每次修改后重算）；`search_candidates` variants 为空时 fallback `variants[0]` 越界（空守卫）。
- P2×2 已修：候选阈值按规范化番名去重计数（多变体重复响应不再误升阈值）；自动换源丰满阈值 3→100 条，稀疏/中等源继续找更丰满候选。
- P3 顺修：`SPY×FAMILY`/`Spy x Family` 归一化一致；中文数字集号支持百位（一百零五）；query_variants 循环剥多源站前缀；dice 分母缓存。
- P3 未修（取舍）：评论缓存 16 条/>30000 不缓存（内存上限优先）；fallback 只重试首变体（首轮已多变体并发，兜底覆盖集号口径足够）；手动换源空池无提示（弹窗无候选时入口不可见，实际不可达）。
