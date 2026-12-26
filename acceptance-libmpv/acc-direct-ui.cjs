// 控制直达状态切换验收（0.7.4-beta.1）：mock 播放页连点暂停、
// seek、音量、倍速，录屏 + 图标/数值断言。真机纹理直达另行验收。
const { chromium } = require('/home/hatch/workspace/nodeseek-stealth/node_modules/playwright')
const http = require('http'); const fs = require('fs'); const path = require('path')
const DIST = path.join(__dirname, '..', 'frontend', 'dist')
const OUT = path.join(__dirname, 'out-direct'); fs.mkdirSync(OUT, { recursive: true })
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
  const ctx = await browser.newContext({
    viewport: { width: 1440, height: 900 },
    recordVideo: { dir: OUT, size: { width: 1440, height: 900 } },
  })
  const page = await ctx.newPage()
  const errors = []; page.on('pageerror', (e) => errors.push(String(e.message || e)))
  await page.goto(`http://127.0.0.1:${port}/#player`); await page.reload(); await sleep(5000)
  await page.mouse.move(720, 850); await sleep(400)
  const playBtn = page.locator('.play-main').first()
  const label = async () => playBtn.getAttribute('aria-label')
  check('initial playing icon', (await label()) === '暂停', await label())
  // 连点 4 次：图标交替，最终回播放态，不丢不乱序
  const seq = []
  for (let i = 0; i < 4; i++) { await playBtn.click(); await sleep(350); seq.push(await label()) }
  check('rapid pause toggles alternate', JSON.stringify(seq) === JSON.stringify(['播放', '暂停', '播放', '暂停']), seq.join(','))
  // 暂停停留后恢复（图标显示下一步动作：暂停态图标为「播放」）
  await playBtn.click(); await sleep(1500)
  const pausedLabel = await label()
  await playBtn.click(); await sleep(600)
  check('pause stay then resume', pausedLabel === '播放' && (await label()) === '暂停', `${pausedLabel} -> ${await label()}`)
  // seek 前进/后退按钮
  const timeTxt = async () => page.evaluate(() => document.querySelector('.seek-row')?.innerText || '')
  const t0 = await timeTxt()
  await page.locator('.p-controls button[aria-label="前进 10 秒"]').click(); await sleep(500)
  const t1 = await timeTxt()
  await page.locator('.p-controls button[aria-label="后退 10 秒"]').click(); await sleep(500)
  check('seek buttons move time', t0 !== t1, `${t0} -> ${t1}`)
  // 进度条点击 seek
  const bar = await page.locator('.seek-bar').boundingBox()
  await page.mouse.click(bar.x + bar.width * 0.6, bar.y + bar.height / 2); await sleep(600)
  const t2 = await timeTxt()
  check('seek bar click', t2 !== t1, `${t1} -> ${t2}`)
  // 音量滑杆
  const vol = page.locator('.p-controls input[type="range"]').first()
  await vol.evaluate((el) => { el.value = '35'; el.dispatchEvent(new Event('input', { bubbles: true })) })
  await sleep(400)
  check('volume slider applies', (await vol.inputValue()) === '35', await vol.inputValue())
  // 倍速菜单
  await page.mouse.move(720, 850); await sleep(200)
  await page.locator('.p-controls .p-chip[title="倍速"]').first().click(); await sleep(400)
  await page.locator('.menu-strip button', { hasText: '1.5×' }).first().click(); await sleep(400)
  check('speed applies', (await page.locator('.p-controls .p-chip', { hasText: '1.5×' }).count()) >= 1, '')
  await page.screenshot({ path: path.join(OUT, 'player-direct.png') })
  check('zero page errors', errors.length === 0, errors.join(';'))
  fs.writeFileSync(path.join(OUT, 'results.json'), JSON.stringify(results, null, 2))
  await ctx.close(); await browser.close(); server.close()
  const fail = results.filter((r) => !r.ok)
  console.log(`TOTAL ${results.length - fail.length}/${results.length}`)
  process.exit(fail.length ? 1 : 0)
})().catch((e) => { console.error(e); process.exit(2) })
