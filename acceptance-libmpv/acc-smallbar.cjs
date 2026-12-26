// 小屏底栏 QA：多宽度播放页截图 + 控件不出屏断言
const { chromium } = require('/home/hatch/workspace/nodeseek-stealth/node_modules/playwright')
const http = require('http'); const fs = require('fs'); const path = require('path')
const DIST = path.join(__dirname, '..', 'frontend', 'dist')
const OUT = path.join(__dirname, 'out-smallbar'); fs.mkdirSync(OUT, { recursive: true })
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
;(async () => {
  const port = await serve(DIST)
  const browser = await chromium.launch()
  const errors = []
  const results = []
  for (const w of [1440, 1100, 960, 800, 640]) {
    const page = await (await browser.newContext({ viewport: { width: w, height: 800 } })).newPage()
    page.on('pageerror', (e) => errors.push(w + ':' + String(e.message || e)))
    await page.goto(`http://127.0.0.1:${port}/#player`); await page.reload(); await sleep(4500)
    await page.mouse.move(w / 2, 760); await sleep(400)
    await page.screenshot({ path: path.join(OUT, `player-${w}.png`) })
    const m = await page.evaluate(() => {
      const bar = document.querySelector('.p-controls')
      const btns = [...document.querySelectorAll('.p-controls button, .p-controls input')]
        .filter((el) => el.offsetParent !== null || getComputedStyle(el).display !== 'none')
      const out = btns.filter((el) => {
        const r = el.getBoundingClientRect()
        return r.width > 0 && (r.left < -1 || r.right > innerWidth + 1)
      }).map((el) => el.getAttribute('aria-label') || el.textContent.trim().slice(0, 12))
      return {
        barH: bar ? Math.round(bar.getBoundingClientRect().height) : null,
        barScrollOverflow: bar ? bar.scrollWidth - bar.clientWidth : null,
        bottomH: Math.round(document.querySelector('.p-bottom')?.getBoundingClientRect().height || 0),
        visibleControls: btns.length,
        outOfScreen: out,
      }
    })
    results.push({ w, ...m })
    await page.close()
  }
  console.log(JSON.stringify({ results, errors }, null, 1))
  const fail = results.some((r) => r.outOfScreen.length || r.barScrollOverflow > 1) || errors.length
  await browser.close(); process.exit(fail ? 1 : 0)
})()
