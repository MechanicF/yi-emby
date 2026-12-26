// Anime4K 菜单内部布局 QA（0.7.2）：不只量菜单整体，逐项量
// 标题/关闭钮中心、picker/每行/每按钮是否溢出菜单内容盒、
// 横向滚动、菜单是否出屏/被截断；同类五菜单一并量。
const { chromium } = require('/home/hatch/workspace/nodeseek-stealth/node_modules/playwright')
const http = require('http'); const fs = require('fs'); const path = require('path')
const DIST = path.join(__dirname, '..', 'frontend', 'dist')
const OUT = path.join(__dirname, process.env.OUT_DIR || 'out-a4k-menu'); fs.mkdirSync(OUT, { recursive: true })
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
  ['anime4k', '.chip-a4k'], ['danmu', '.chip-danmu'], ['subtitle', '.chip-sub'],
  ['audio', '.chip-audio'], ['speed', '.chip-speed'],
]
const VIEWPORTS = [
  { w: 1440, h: 900 }, { w: 1280, h: 800 }, { w: 960, h: 700 },
  { w: 800, h: 640 }, { w: 640, h: 560 },
]
;(async () => {
  const port = await serve(DIST)
  const browser = await chromium.launch()
  const errors = []; const results = []
  for (const vp of VIEWPORTS) {
    const page = await (await browser.newContext({ viewport: { width: vp.w, height: vp.h } })).newPage()
    page.on('pageerror', (e) => errors.push(vp.w + ':' + String(e.message || e)))
    await page.goto(`http://127.0.0.1:${port}/#player`); await page.reload(); await sleep(4200)
    await page.mouse.move(vp.w / 2, vp.h - 40); await sleep(400)
    for (const [name, sel] of MENUS) {
      const chip = page.locator(sel).first()
      if (!(await chip.count())) { results.push({ ...vp, name, missing: true }); continue }
      await chip.click(); await sleep(650)
      await page.screenshot({ path: path.join(OUT, `menu-${name}-${vp.w}x${vp.h}.png`) })
      const m = await page.evaluate((s) => {
        const menu = document.querySelector('.menu-strip.popover')
        const trig = document.querySelector(s)
        if (!menu || !trig) return { open: false }
        const mr = menu.getBoundingClientRect(); const tr = trig.getBoundingClientRect()
        const cs = getComputedStyle(menu)
        const padL = 16, padR = 16 // 0.7.2 菜单 padding 移到 head/body，内容盒按 16 量
        const contentLeft = mr.left + padL, contentRight = mr.right - padR
        const head = menu.querySelector('.ms-head')
        const title = menu.querySelector('.ms-title')
        const close = menu.querySelector('.ms-close')
        const hr = head?.getBoundingClientRect(), tir = title?.getBoundingClientRect(), clr = close?.getBoundingClientRect()
        // 逐项溢出：菜单内所有可见元素右缘不得超内容盒右缘 +1
        const overflow = []
        for (const el of menu.querySelectorAll('*')) {
          if (el.classList?.contains('ms-head') || el.classList?.contains('ms-body')) continue
          const r = el.getBoundingClientRect()
          if (r.width === 0 || r.height === 0) continue
          if (r.right > contentRight + 1 || r.left < contentLeft - 1) {
            overflow.push({
              cls: (el.className.baseVal ?? el.className ?? '').toString().slice(0, 40),
              text: (el.textContent || '').trim().slice(0, 24),
              left: Math.round(r.left), right: Math.round(r.right),
              overR: Math.round(r.right - contentRight), overL: Math.round(contentLeft - r.left),
            })
          }
        }
        const picker = menu.querySelector('.a4k-picker')
        const pr = picker?.getBoundingClientRect()
        const rows = [...menu.querySelectorAll('.a4k-row')].map((el) => {
          const r = el.getBoundingClientRect()
          return { w: Math.round(r.width), right: Math.round(r.right), overR: Math.round(r.right - contentRight) }
        })
        const offBtn = menu.querySelector('.a4k-btn.span-2')
        const obr = offBtn?.getBoundingClientRect()
        return {
          open: true,
          menu: { x: Math.round(mr.x), right: Math.round(mr.right), y: Math.round(mr.y), bottom: Math.round(mr.bottom), w: Math.round(mr.width), h: Math.round(mr.height) },
          contentW: Math.round(contentRight - contentLeft),
          scrollW: menu.scrollWidth, clientW: menu.clientWidth,
          scrollH: menu.scrollHeight, clientH: menu.clientHeight,
          hScroll: menu.scrollWidth > menu.clientWidth + 1,
          vScroll: menu.scrollHeight > menu.clientHeight + 1,
          outOfScreen: mr.left < -1 || mr.right > innerWidth + 1 || mr.top < -1,
          bottomGap: Math.round(tr.y - mr.bottom),
          head: hr ? { h: Math.round(hr.height), titleCy: Math.round(tir.y + tir.height / 2), closeCy: Math.round(clr.y + clr.height / 2), cyDiff: Math.round((tir.y + tir.height / 2) - (clr.y + clr.height / 2)), closeW: Math.round(clr.width), closeH: Math.round(clr.height), closeRightGap: Math.round(contentRight - clr.right), titleLeftGap: Math.round(tir.left - contentLeft) } : null,
          picker: pr ? { w: Math.round(pr.width), overR: Math.round(pr.right - contentRight) } : null,
          rows, offBtn: obr ? { w: Math.round(obr.width), rightGap: Math.round(contentRight - obr.right) } : null,
          overflow: overflow.slice(0, 12), overflowCount: overflow.length,
        }
      }, sel)
      results.push({ ...vp, name, ...m })
      await chip.click().catch(() => {}); await sleep(280)
    }
    // 徽标占位检查
    const badge = await page.evaluate(() => [...document.querySelectorAll('.engine-badge, .rate-badge')].map((el) => ({
      cls: el.className, text: el.textContent.trim(), w: Math.round(el.getBoundingClientRect().width),
    })))
    results.push({ ...vp, name: 'badge', badge })
    await page.close()
  }
  fs.writeFileSync(path.join(OUT, 'results.json'), JSON.stringify({ results, errors }, null, 1))
  for (const r of results) {
    if (r.name === 'badge') { console.log(r.w, 'badge', JSON.stringify(r.badge)); continue }
    console.log(r.w + 'x' + r.h, r.name, 'menu', r.menu?.w + 'x' + r.menu?.h, 'contentW', r.contentW,
      'hScroll', r.hScroll, 'vScroll', r.vScroll, 'out', r.outOfScreen,
      'overflow', r.overflowCount, 'headCyDiff', r.head?.cyDiff, 'close', r.head?.closeW + 'x' + r.head?.closeH,
      'pickerOverR', r.picker?.overR, 'offRightGap', r.offBtn?.rightGap)
    if (r.overflowCount) console.log('  ', JSON.stringify(r.overflow.slice(0, 4)))
  }
  console.log('errors', errors)
  await browser.close()
})()
