// beta.5 mock 验收：控件菜单 DOM 直叠/底栏收紧/缓冲段/继续观看封面
const { chromium } = require('/home/hatch/workspace/nodeseek-stealth/node_modules/playwright')
const http = require('http'); const fs = require('fs'); const path = require('path')
const DIST = path.join(__dirname, '..', 'frontend', 'dist')
const OUT = path.join(__dirname, 'out-beta5'); fs.mkdirSync(OUT, { recursive: true })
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
  const page = await (await browser.newContext({ viewport: { width: 1440, height: 900 } })).newPage()
  const errors = []; page.on('pageerror', (e) => errors.push(String(e.message || e)))
  await page.goto(`http://127.0.0.1:${port}/#continue`); await sleep(3500)
  const cont = await page.evaluate(() => [...document.querySelectorAll('.continue-cell .poster-card')].slice(0, 8).map((c) => {
    const img = c.querySelector('.poster img')
    return { hasImg: !!img, loaded: !!img?.classList.contains('loaded'), opacity: img ? getComputedStyle(img).opacity : null, nw: img?.naturalWidth || 0 }
  }))
  check('continue covers loaded visible', cont.length >= 5 && cont.slice(0, 5).every((c) => c.hasImg && c.nw > 0 && Number(c.opacity) > 0.9), JSON.stringify(cont))
  await page.screenshot({ path: path.join(OUT, '01-continue-covers.png') })

  await page.goto(`http://127.0.0.1:${port}/#player`); await page.reload(); await sleep(5000)
  await page.mouse.move(720, 850); await sleep(400)
  const layout = await page.evaluate(() => {
    const b = document.querySelector('.p-bottom')?.getBoundingClientRect()
    const seek = document.querySelector('.seek-row')?.getBoundingClientRect()
    const ctl = document.querySelector('.p-controls')?.getBoundingClientRect()
    const buf = document.querySelector('.seek-buffered')?.getBoundingClientRect()
    const fill = document.querySelector('.seek-fill')?.getBoundingClientRect()
    return { bottomH: b?.height, gap: ctl && seek ? ctl.top - seek.bottom : null, bufW: buf?.width, fillW: fill?.width }
  })
  check('bottom tightened', layout.bottomH <= 92, JSON.stringify(layout))
  check('buffered segment ahead of fill', layout.bufW > layout.fillW, JSON.stringify(layout))
  for (const label of ['弹幕', 'Anime4K', '字幕', '音轨']) {
    await page.mouse.move(720, 850); await sleep(200)
    const btn = page.locator('.p-controls .p-chip', { hasText: label }).first()
    await btn.click(); await sleep(500)
    const menu = await page.evaluate(() => {
      const m = document.querySelector('.menu-strip.popover')
      return m ? { text: m.innerText.slice(0, 60), h: m.getBoundingClientRect().height } : null
    })
    check(`menu ${label} opens DOM`, menu && menu.h > 30, JSON.stringify(menu))
    await page.screenshot({ path: path.join(OUT, `menu-${label}.png`) })
    await btn.click(); await sleep(300)
  }
  // 倍速选 1.5x
  await page.locator('.p-controls .p-chip[title="倍速"]').first().click(); await sleep(400)
  check('menu 倍速 opens DOM', await page.locator('.menu-strip.popover').count() === 1, '')
  await page.locator('.menu-strip button', { hasText: '1.5×' }).first().click(); await sleep(400)
  const speedTxt = await page.locator('.p-controls .p-chip', { hasText: '1.5×' }).count()
  check('speed select applies', speedTxt >= 1, `count=${speedTxt}`)
  // 队列切换
  const qBtn = page.locator('.p-controls .p-chip', { hasText: '队列' }).first()
  if (await qBtn.count()) {
    const before = await page.evaluate(() => document.querySelector('.p-queue')?.classList.contains('closed'))
    await qBtn.click(); await sleep(600)
    const after = await page.evaluate(() => document.querySelector('.p-queue')?.classList.contains('closed'))
    check('queue toggles', before !== after, `${before}->${after}`)
  } else check('queue toggles', false, 'no queue button in mock')
  await page.screenshot({ path: path.join(OUT, '02-player-controls.png') })
  check('zero page errors', errors.length === 0, errors.join(';'))
  fs.writeFileSync(path.join(OUT, 'results.json'), JSON.stringify(results, null, 2))
  await browser.close(); server.close()
  const fail = results.filter((r) => !r.ok)
  console.log(`TOTAL ${results.length - fail.length}/${results.length}`)
  process.exit(fail.length ? 1 : 0)
})().catch((e) => { console.error(e); process.exit(2) })
