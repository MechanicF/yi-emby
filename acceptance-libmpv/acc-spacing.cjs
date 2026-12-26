// 间距刻度 QA：mock 首页/详情/设置/播放截图 + 关键间距实测
const { chromium } = require('/home/hatch/workspace/nodeseek-stealth/node_modules/playwright')
const http = require('http'); const fs = require('fs'); const path = require('path')
const DIST = path.join(__dirname, '..', 'frontend', 'dist')
const SITE = '/home/hatch/workspace/yi-emby-site-react/dist'
const OUT = path.join(__dirname, 'out-spacing'); fs.mkdirSync(OUT, { recursive: true })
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
  const port = await serve(DIST); const sport = await serve(SITE)
  const browser = await chromium.launch()
  const page = await (await browser.newContext({ viewport: { width: 1440, height: 900 } })).newPage()
  const errors = []; page.on('pageerror', (e) => errors.push(String(e.message || e)))
  for (const [hash, name, wait] of [['', '01-home', 4000], ['#detail', '02-detail', 4000], ['#settings', '03-settings', 3500], ['#continue', '04-continue', 3500]]) {
    await page.goto(`http://127.0.0.1:${port}/${hash}`); await page.reload(); await sleep(wait)
    await page.screenshot({ path: path.join(OUT, name + '.png') })
    console.log(name, 'ok')
  }
  const metrics = await page.evaluate(() => {
    const cs = (sel, prop) => { const el = document.querySelector(sel); return el ? getComputedStyle(el)[prop] : null }
    return { pagePad: cs('.page', 'padding'), cardPad: cs('.poster-card', 'padding') }
  })
  await page.goto(`http://127.0.0.1:${port}/#player`); await page.reload(); await sleep(5000)
  await page.mouse.move(720, 850); await sleep(400)
  await page.screenshot({ path: path.join(OUT, '05-player.png') })
  const bottom = await page.evaluate(() => document.querySelector('.p-bottom')?.getBoundingClientRect().height)
  // 官网桌面 + 手机
  await page.goto(`http://127.0.0.1:${sport}/`); await sleep(2500)
  await page.screenshot({ path: path.join(OUT, '06-site-desktop.png') })
  await page.evaluate(() => window.scrollTo(0, document.body.scrollHeight * 0.45)); await sleep(1200)
  await page.screenshot({ path: path.join(OUT, '07-site-features.png') })
  const mp = await (await browser.newContext({ viewport: { width: 390, height: 844 } })).newPage()
  await mp.goto(`http://127.0.0.1:${sport}/`); await sleep(2500)
  await mp.screenshot({ path: path.join(OUT, '08-site-mobile.png') })
  const overflow = await mp.evaluate(() => document.documentElement.scrollWidth - innerWidth)
  console.log(JSON.stringify({ metrics, bottomH: bottom, mobileOverflow: overflow, errors }))
  await browser.close(); process.exit(errors.length ? 1 : 0)
})()
