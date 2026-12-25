// libmpv 纹理分支 mock 验收（浏览器 mock 模式，状态切换录屏）
// 边界：mock 无真 libmpv/canvas 纹理帧，验 UI 状态机+引擎徽标+设置切换；
// 真纹理帧已由 Simon 真机 proto-log 证零拷贝，完整包待真机验 hwdec/HDR/Anime4K。
const { chromium } = require('/home/hatch/workspace/nodeseek-stealth/node_modules/playwright')
const http = require('http')
const fs = require('fs')
const path = require('path')

const DIST = path.join(__dirname, '..', 'frontend', 'dist')
const OUT = path.join(__dirname, 'out')
fs.mkdirSync(OUT, { recursive: true })
const MIME = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.woff2': 'font/woff2', '.svg': 'image/svg+xml', '.png': 'image/png', '.jpg': 'image/jpeg' }
const server = http.createServer((req, res) => {
  let p = decodeURIComponent(req.url.split('?')[0])
  if (p === '/') p = '/index.html'
  const f = path.join(DIST, p)
  if (!f.startsWith(DIST) || !fs.existsSync(f) || fs.statSync(f).isDirectory()) { res.writeHead(404); return res.end() }
  res.writeHead(200, { 'Content-Type': MIME[path.extname(f)] || 'application/octet-stream' })
  fs.createReadStream(f).pipe(res)
})
const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const results = []
const check = (name, ok, detail = '') => { results.push({ name, ok: !!ok, detail: String(detail).slice(0, 300) }); console.log(ok ? 'PASS' : 'FAIL', name, String(detail).slice(0, 200)) }

;(async () => {
  await new Promise((r) => server.listen(0, '127.0.0.1', r))
  const port = server.address().port
  const browser = await chromium.launch()
  const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, recordVideo: { dir: OUT, size: { width: 1440, height: 900 } } })
  const page = await ctx.newPage()
  const errors = []
  page.on('pageerror', (e) => errors.push(String(e.message || e)))
  const ui = () => page.evaluate(() => ({
    playLabel: document.querySelector('.play-main')?.getAttribute('aria-label') || '',
    seekNow: Number(document.querySelector('.seek-bar')?.getAttribute('aria-valuenow') || -1),
    text: document.body.innerText.slice(0, 3000),
    canvas: !!document.querySelector('#yiemby-texture-canvas'),
  }))

  await page.goto(`http://127.0.0.1:${port}/#player`)
  await sleep(4000)
  let s = await ui()
  check('player playing', s.playLabel === '暂停', `label=${s.playLabel} pos=${s.seekNow}`)
  check('texture canvas in DOM + mock badge', s.canvas && s.text.includes('演示播放'), `canvas=${s.canvas}`)
  await page.screenshot({ path: path.join(OUT, '01-playing.png') })

  await page.evaluate(() => document.querySelector('.play-main')?.click())
  await sleep(1500)
  s = await ui()
  const pausedPos = s.seekNow
  check('pause lands', s.playLabel === '播放', `label=${s.playLabel} pos=${pausedPos}`)
  await sleep(2000)
  s = await ui()
  check('pause stays', s.playLabel === '播放' && Math.abs(s.seekNow - pausedPos) <= 1, `pos ${pausedPos}->${s.seekNow}`)
  await page.screenshot({ path: path.join(OUT, '02-paused.png') })

  await page.evaluate(() => document.querySelector('.play-main')?.click())
  await sleep(2500)
  s = await ui()
  check('resume advances', s.playLabel === '暂停' && s.seekNow > pausedPos, `label=${s.playLabel} pos=${s.seekNow}`)

  // seek +10 via keyboard
  await page.keyboard.press('ArrowRight')
  await sleep(1500)
  s = await ui()
  check('seek works', s.seekNow >= pausedPos + 5, `pos=${s.seekNow}`)
  await page.screenshot({ path: path.join(OUT, '03-seek.png') })

  // settings engine switch
  await page.goto(`http://127.0.0.1:${port}/#settings`); await page.reload()
  await sleep(3000)
  s = await ui()
  check('settings opens', s.text.includes('设置'), '')
  const clickedVideo = await page.evaluate(() => {
    const els = [...document.querySelectorAll('button, [role=tab], a, li, div')]
    const t = els.find((e) => e.children.length === 0 && e.textContent.trim() === '视频')
    if (t) { t.click(); return true }
    return false
  })
  await sleep(1200)
  s = await ui()
  check('settings video engine', s.text.includes('播放引擎') && s.text.includes('纹理引擎'), `clickedVideo=${clickedVideo}`)
  await page.screenshot({ path: path.join(OUT, '04-settings-video.png') })

  check('no page errors', errors.length === 0, errors.join('; ').slice(0, 200))
  await ctx.close()
  await browser.close()
  server.close()
  const vids = fs.readdirSync(OUT).filter((f) => f.endsWith('.webm'))
  if (vids.length) fs.renameSync(path.join(OUT, vids[0]), path.join(OUT, 'recording.webm'))
  fs.writeFileSync(path.join(OUT, 'results.json'), JSON.stringify(results, null, 2))
  const pass = results.filter((r) => r.ok).length
  console.log(`RESULT ${pass}/${results.length}`)
  process.exit(pass === results.length ? 0 : 1)
})().catch((e) => { console.error(e); process.exit(1) })
