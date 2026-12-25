// beta.4 mock 验收：继续观看封面统一 + 多服聚合去重/借图/来源/DuckLog 标注
// + 弹幕 DOM 渲染可见/暂停冻结/恢复移动。
const { chromium } = require('/home/hatch/workspace/nodeseek-stealth/node_modules/playwright')
const http = require('http'); const fs = require('fs'); const path = require('path')
const DIST = path.join(__dirname, '..', 'frontend', 'dist')
const OUT = path.join(__dirname, 'out-beta4'); fs.mkdirSync(OUT, { recursive: true })
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.woff2': 'font/woff2', '.svg': 'image/svg+xml', '.png': 'image/png', '.jpg': 'image/jpeg' }
const server = http.createServer((req, res) => {
  let p = decodeURIComponent(req.url.split('?')[0]); if (p === '/') p = '/index.html'
  const f = path.join(DIST, p)
  if (!f.startsWith(DIST) || !fs.existsSync(f) || fs.statSync(f).isDirectory()) { res.writeHead(404); return res.end() }
  res.writeHead(200, { 'Content-Type': MIME[path.extname(f)] || 'application/octet-stream' })
  fs.createReadStream(f).pipe(res)
})
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const results = []
const check = (name, ok, detail = '') => { results.push({ name, ok: !!ok, detail: String(detail) }); console.log(ok ? 'PASS' : 'FAIL', name, detail) }
;(async () => {
  await new Promise((r) => server.listen(0, '127.0.0.1', r))
  const port = server.address().port
  const browser = await chromium.launch()
  const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 } })
  const page = await ctx.newPage()
  const errors = []; page.on('pageerror', (e) => errors.push(String(e.message || e)))

  // 首页继续观看行（聚合后）
  await page.goto(`http://127.0.0.1:${port}/`)
  await sleep(3500)
  let home = await page.evaluate(() => {
    const sec = document.getElementById('home-resume')
    if (!sec) return null
    const cards = [...sec.querySelectorAll('.poster-card')].map((c) => ({
      title: c.querySelector('.poster-meta .t')?.textContent || '',
      sub: c.querySelector('.poster-meta .s')?.textContent || '',
      server: c.querySelector('.flag.server')?.textContent || '',
      hasImg: !!c.querySelector('.poster img'),
    }))
    return { head: sec.querySelector('.row-sub')?.textContent || '', cards }
  })
  console.log('HOME', JSON.stringify(home))
  check('home resume present', home && home.cards.length >= 5, `n=${home?.cards.length}`)
  check('home dedupe frieren once', home && home.cards.filter((c) => c.title.includes('芙莉莲')).length === 1,
    home?.cards.map((c) => c.title).join('/'))
  check('home server labels', home && home.cards.some((c) => c.server) && home.cards.some((c) => c.server.includes('NAS')),
    home?.cards.map((c) => c.server).join('/'))
  check('home ducklog note', home && home.cards.some((c) => c.sub.includes('DuckLog')),
    home?.cards.map((c) => c.sub).join(' | '))
  check('home warning annotated', home && home.head.includes('已跳过'), home?.head)
  check('home cards have images (borrowed cover)', home && home.cards.slice(0, 5).every((c) => c.hasImg),
    JSON.stringify(home?.cards.slice(0, 5).map((c) => c.hasImg)))
  await page.evaluate(() => { const sec = document.getElementById('home-resume'); sec?.scrollIntoView({ block: 'start' }); const sc = sec?.querySelector('.row-scroll'); if (sc) sc.scrollLeft = 0 })
  await sleep(600)
  await page.screenshot({ path: path.join(OUT, '01-home-resume-aggregate.png') })

  // 继续观看页
  await page.goto(`http://127.0.0.1:${port}/#continue`)
  await page.reload()
  await sleep(3000)
  let cont = await page.evaluate(() => {
    const cards = [...document.querySelectorAll('.continue-cell .poster-card')].map((c) => ({
      title: c.querySelector('.poster-meta .t')?.textContent || '',
      server: c.querySelector('.flag.server')?.textContent || '',
      hasImg: !!c.querySelector('.poster img'),
    }))
    return { text: document.body.innerText.slice(0, 400), cards }
  })
  console.log('CONT', JSON.stringify(cont.cards.slice(0, 8)))
  check('continue dedupe frieren once', cont.cards.filter((c) => c.title.includes('芙莉莲')).length === 1,
    cont.cards.map((c) => c.title).join('/'))
  check('continue dedupe dune once', cont.cards.filter((c) => c.title.includes('沙丘')).length === 1, '')
  check('continue ducklog note', cont.text.includes('DuckLog'), '')
  check('continue warning annotated', cont.text.includes('已跳过'), '')
  check('continue first cards have cover images', cont.cards.slice(0, 5).every((c) => c.hasImg),
    JSON.stringify(cont.cards.slice(0, 5)))
  await page.screenshot({ path: path.join(OUT, '02-continue-aggregate.png') })

  // 播放页弹幕渲染
  await page.goto(`http://127.0.0.1:${port}/#player`)
  await page.reload()
  await sleep(5000)
  const geo = () => page.evaluate(() => {
    const layer = document.querySelector('.danmu-layer')
    if (!layer) return null
    const comments = [...layer.querySelectorAll(':scope > div > div')].map((el) => {
      const r = el.getBoundingClientRect()
      return { text: el.textContent, x: r.left, w: r.width }
    }).filter((c) => c.text)
    return { comments, opacity: Number(getComputedStyle(layer).opacity) }
  })
  let g = await geo()
  check('danmu rendered on screen', g && g.comments.length > 0, `n=${g?.comments.length} ${JSON.stringify(g?.comments.slice(0, 3))}`)
  await page.screenshot({ path: path.join(OUT, '03-player-danmu.png') })
  await page.evaluate(() => document.querySelector('.play-main')?.click())
  await sleep(600)
  const x1 = (await geo())?.comments.map((c) => Math.round(c.x)).join(',')
  await sleep(1500)
  const x2 = (await geo())?.comments.map((c) => Math.round(c.x)).join(',')
  check('paused danmu frozen', x1 && x1 === x2, `${x1} -> ${x2}`)
  await page.evaluate(() => document.querySelector('.play-main')?.click())
  await sleep(800)
  const x3 = (await geo())?.comments.map((c) => Math.round(c.x)).join(',')
  await sleep(1200)
  const x4 = (await geo())?.comments.map((c) => Math.round(c.x)).join(',')
  check('resumed danmu moves', x3 !== x4, `${x3} -> ${x4}`)
  await page.screenshot({ path: path.join(OUT, '04-player-danmu-resumed.png') })

  check('zero page errors', errors.length === 0, errors.join('; '))
  fs.writeFileSync(path.join(OUT, 'results.json'), JSON.stringify(results, null, 2))
  await ctx.close(); await browser.close(); server.close()
  const fail = results.filter((r) => !r.ok).length
  console.log(`${results.length - fail}/${results.length} PASS`)
  process.exit(fail ? 1 : 0)
})().catch((e) => { console.error(e); process.exit(1) })
