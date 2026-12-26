// 菜单对齐 QA：逐个打开弹幕/Anime4K/字幕/音轨/倍速菜单，
// 量菜单与触发按钮的对齐、内部行对齐，并截图。
const { chromium } = require('/home/hatch/workspace/nodeseek-stealth/node_modules/playwright')
const http = require('http'); const fs = require('fs'); const path = require('path')
const DIST = path.join(__dirname, '..', 'frontend', 'dist')
const OUT = path.join(__dirname, process.env.OUT_DIR || 'out-menus'); fs.mkdirSync(OUT, { recursive: true })
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.woff2': 'font/woff2', '.svg': 'image/svg+xml', '.png': 'image/png', '.jpg': 'image/jpeg', '.json': 'application/json', '.ico': 'image/x-icon' }
function serve(root) {
  const s = http.createServer((req, res) => {
    let p = decodeURIComponent(req.url.split('?')[0]); if (p === '/') p = '/index.html'
    const f = path.join(root, p)
    if (!f.startsWith(root) || !fs.existsSync(f) || fs.statSync(f).isDirectory()) { res.writeHead(404); return res.end() }
    res.writeHead(200, { 'Content-Type': MIME[path.extname(f)] || 'application/octet-stream' })
    fs.createReadStream(f).pipe(res)
  })
  return new Promise((r) => s.listen(0, '127.0.0.1', () => r(s.address().port)))
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const MENUS = [
  ['danmu', '.chip-danmu'], ['anime4k', '.chip-a4k'], ['subtitle', '.chip-sub'],
  ['audio', '.chip-audio'], ['speed', '.chip-speed'],
]
;(async () => {
  const port = await serve(DIST)
  const browser = await chromium.launch()
  const errors = []; const results = []
  for (const w of [1440, 960]) {
    const page = await (await browser.newContext({ viewport: { width: w, height: 900 } })).newPage()
    page.on('pageerror', (e) => errors.push(w + ':' + String(e.message || e)))
    await page.goto(`http://127.0.0.1:${port}/#player`); await page.reload(); await sleep(4500)
    await page.mouse.move(w / 2, 860); await sleep(400)
    for (const [name, sel] of MENUS) {
      const chip = page.locator(sel).first()
      if (!(await chip.count())) { results.push({ w, name, missing: true }); continue }
      await chip.click(); await sleep(700)
      await page.screenshot({ path: path.join(OUT, `menu-${name}-${w}.png`) })
      const m = await page.evaluate((s) => {
        const menu = document.querySelector('.menu-strip.popover')
        const trig = document.querySelector(s)
        if (!menu || !trig) return { open: false }
        const mr = menu.getBoundingClientRect(); const tr = trig.getBoundingClientRect()
        const kids = [...menu.children].map((el) => {
          const r = el.getBoundingClientRect()
          return { tag: el.className || el.tagName, x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.width), h: Math.round(r.height), text: (el.textContent || '').trim().slice(0, 24) }
        })
        return {
          open: true,
          menu: { x: Math.round(mr.x), right: Math.round(mr.right), y: Math.round(mr.y), bottom: Math.round(mr.bottom), w: Math.round(mr.width), h: Math.round(mr.height) },
          trigger: { x: Math.round(tr.x), right: Math.round(tr.right), cx: Math.round(tr.x + tr.width / 2) },
          rightGap: Math.round(mr.right - tr.right),
          centerGap: Math.round((mr.x + mr.width / 2) - (tr.x + tr.width / 2)),
          bottomGap: Math.round(tr.y - mr.bottom),
          outOfScreen: mr.left < -1 || mr.right > innerWidth + 1,
          kids,
        }
      }, sel)
      results.push({ w, name, ...m })
      await chip.click().catch(() => {}); await sleep(300)
    }
    // 徽标
    const badge = await page.evaluate(() => {
      const els = [...document.querySelectorAll('.engine-badge, .rate-badge')]
      return els.map((el) => {
        const r = el.getBoundingClientRect(); const cs = getComputedStyle(el)
        return { cls: el.className, text: el.textContent.trim(), x: Math.round(r.x), w: Math.round(r.width), scrollW: el.scrollWidth, clientW: el.clientWidth, overflow: cs.overflow, maxW: cs.maxWidth, visible: r.width > 0 }
      })
    })
    results.push({ w, name: 'badge', badge })
    await page.screenshot({ path: path.join(OUT, `badge-${w}.png`) })
    await page.close()
  }
  fs.writeFileSync(path.join(OUT, 'results.json'), JSON.stringify({ results, errors }, null, 1))
  console.log(JSON.stringify({ results, errors }, null, 1))
  await browser.close()
})()
