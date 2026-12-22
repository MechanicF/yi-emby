# DS review 0.6.8 Batch3（deepseek-v4-pro-0813）

首发 max_tokens 32000 reasoning 吃满空回（62,548 tokens）；复发 96,000 成功（total 43,198，prompt cached 30,464）。结论：无 P1。

## 结论

未发现 P1（功能坏/数据错/回退既有修复）级问题。

## P2

### styles.css：全屏 Hero / 继续观看卡片仍保留暖色硬编码，与冷灰换肤不一致
- 定位：styles.css 约 1772-1840 行附近。  
  - `.hero.hero-full { background: radial-gradient(... #5a4632 0%, #2b2118 42%, #0b0d12 78%) }`  
  - `.hc-card { background: linear-gradient(135deg, #4a3826, #1d150e) }`  
  - `.hero.hero-full .meta { color: #e6dcc4 }`  
  - `.hc-card:hover, .hc-card:focus-visible { border-color: rgba(232,200,122,.6) }`
- 理由：换肤为 L 冷灰（底 #eef1f5，深色冷灰黑 #050506，accent 蓝），但全屏 Home 沉浸 Hero 与继续观看卡片仍保留旧暖棕/暖黄背景、暖白字和暖黄边框，深色模式下尤其明显，与冷灰深色主题割裂。
- 修法：将上述硬编码改为冷灰蓝 tokens。例如 `.hero.hero-full` 背景可用 `#1e293b`/`#0b0d12`，`.hc-card` 背景可用 `linear-gradient(135deg, #1e293b, #0c0e13)`，文字色改为 `var(--muted)`/`#cbd5e1`，hover 边框改用 `var(--accent-line)` 或 `rgba(77,125,255,.6)`。

## P3

### styles.css：浅色章节占位卡默认 `--ph-hue` 回退值仍未改，可能露出暖黄色
- 定位：styles.css 约 1055-1060 行附近 `.chapter-ph`，浅色分支 `hsl(var(--ph-hue, 40) 32% 82%)`。  
- 理由：未显式设置 `--ph-hue` 时，fallback 40 是旧暖橙色，与冷灰蓝主题冲突；深色分支已改为 222，浅色分支遗漏。  
- 修法：将浅色 fallback 的 `40` 改为 `222`，与主题保持一致。

### LibraryView.vue：虚拟行高估算中固定元信息高度，可能造成初次滚动条跳动
- 定位：LibraryView.vue 新增虚拟网格部分，`const rowH = computed(() => Math.round((cardW.value - 22) * 1.5 + 106 + 20))`，约在脚本 30-40 行。  
- 理由：106px 为固定元信息高度假设；实际标题可能 1-2 行、副标题换行等因素导致行高变化。虽然 `measureElement` 随后会修正，但估算偏差会使滚动条长度与可视行位置在修正时发生可见跳动，过多行变动会影响流畅度。  
- 修法：可考虑用更贴近实际的估算值（例如根据字体/行高动态计算），或在首个批次后根据测量均值动态调整 `estimateSize`；至少将固定 106 拆为可配置常量并在评论中说明依据。

### LibraryView.vue：切换媒体库/父级分类未重置滚动位置，可能延续上一库滚动位置
- 定位：LibraryView.vue，`watch(() => props.parentId, () => load(true))` 与 `watch(sort, () => { if (scrollEl) scrollEl.scrollTop = 0; load(true) })`，约在脚本 90-100 行。  
- 理由：排序变更已显式重置 scrollTop，但 `parentId` 变更（切服/换库）没有重置滚动，用户进入新库后可能停留在旧库的深层滚动位置，造成“空白/正在加载更多”的困惑。  
- 修法：在 `parentId` 的 watch 中也加入 `if (scrollEl) scrollEl.scrollTop = 0`，与排序行为保持一致。
## 处置
- P2 暖色硬编码（hero-full/hc-card/meta/hover）：已改冷灰蓝。
- P3 chapter-ph 浅色 fallback 40→222：已改。
- P3 行高估算：拆 ROW_META_H/ROW_GAP 常量并注释依据，measureElement 实测修正保留。
- P3 parentId 变更重置 scrollTop：已加，与排序一致。
