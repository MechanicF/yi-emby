P1  
- 图片代理缓存替换：Windows 下 `rename` 覆盖已存在文件会失败，当前忽略错误，导致过期缓存永远无法更新，并残留 `tmp-*` 临时文件。修法：先删除目标旧文件再用临时文件替换，或使用平台兼容的原子替换 API；替换失败必须清理临时文件并记录错误。  
- 图片代理并发清理：`evict` 若全量清理目录，可能误删其他线程正在写的 `tmp-*`。修法：清理时排除 `tmp-*`，或只在正式缓存文件中按规则清理。

P2  
- 菜单浮层隐藏竞态：`hideMenu()` 不递增 `showToken`，主窗口 `move/resize/minimize/blur/hide` 只隐藏但不能取消未完成的 show，250ms 后菜单仍可能弹出。修法：所有隐藏入口统一取消 pending show 并递增 token；`showInactive` 前增加主窗口可见且非最小化检查。  
- 菜单浮层 IPC 来源：`menu:show` 未校验 sender，渲染器被注入后可任意打开浮层。修法：校验 sender 是主窗口主 frame。  
- 海报卡图片错误竞态：`onImgRef` 只处理 pre-attach 成功，未处理 `complete && naturalWidth === 0` 的 pre-attach 失败，坏图可能不触发降级。修法：在 `onImgRef` 中检测失败状态并调用 `onImgError` 逻辑。

P3  
- 图片代理大图截断：32MB 读取上限后未检查是否读满，超大图可能被截断后缓存并返回。修法：检测达到限制时丢弃、不缓存并返回 502。  
- 图片代理 URL 解析：用 `split("u=")` 提取参数脆弱，`u=` 出现在其他参数或路径中会误解析。修法：按 query string 解析只取 `u` 参数。  
- 打包脚本平台假设：便携包路径写死 `/tmp`，纯 Windows 构建机可能异常。修法：使用 `mktemp -d` 或系统临时目录。
