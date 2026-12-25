const { ipcRenderer, sharedTexture } = require('electron');
const canvas = document.getElementById('video');
const ctx = canvas.getContext('2d');
const diag = document.getElementById('diag');
window.__drawn = 0; window.__drawErr = '';
function drawVF(vf) {
  try {
    if (canvas.width !== vf.displayWidth || canvas.height !== vf.displayHeight) { canvas.width = vf.displayWidth; canvas.height = vf.displayHeight; }
    ctx.drawImage(vf, 0, 0); window.__drawn++;
  } catch (e) { window.__drawErr = String(e && e.message || e); }
}
if (sharedTexture && sharedTexture.setSharedTextureReceiver) {
  sharedTexture.setSharedTextureReceiver(async (data) => {
    const imp = data.importedSharedTexture;
    try { const vf = imp.getVideoFrame(); drawVF(vf); vf.close(); }
    catch (e) { window.__drawErr = 'vf:' + String(e && e.message || e); }
    try { imp.release(); } catch (_) {}
  });
  window.__receiver = 'set';
} else window.__receiver = 'missing';
ipcRenderer.on('sw-frame', (e, buf, w, h, stride, fmt) => {
  try {
    const src = new Uint8Array(buf); const img = ctx.createImageData(w, h); const dst = img.data;
    for (let y = 0; y < h; y++) {
      const ro = y * stride, doff = y * w * 4;
      for (let x = 0; x < w; x++) {
        const si = ro + x * 4, di = doff + x * 4;
        if (fmt === 'bgra') { dst[di] = src[si + 2]; dst[di + 1] = src[si + 1]; dst[di + 2] = src[si]; }
        else { dst[di] = src[si]; dst[di + 1] = src[si + 1]; dst[di + 2] = src[si + 2]; }
        dst[di + 3] = 255;
      }
    }
    if (canvas.width !== w || canvas.height !== h) { canvas.width = w; canvas.height = h; }
    ctx.putImageData(img, 0, 0); window.__drawn++;
  } catch (err) { window.__drawErr = 'sw:' + String(err && err.message || err); }
});
ipcRenderer.on('diag', (e, t) => { diag.textContent = t; });
const wrap = document.getElementById('wrap');
let deb = null;
new ResizeObserver(() => {
  clearTimeout(deb); deb = setTimeout(() => {
    const r = wrap.getBoundingClientRect();
    ipcRenderer.send('mpv-resize', Math.round(r.width), Math.round(r.height));
  }, 80);
}).observe(wrap);
document.getElementById('open').onclick = () => ipcRenderer.invoke('open-file');
document.getElementById('pause').onclick = () => ipcRenderer.send('toggle-pause');
document.getElementById('back').onclick = () => ipcRenderer.send('seek-rel', -10);
document.getElementById('fwd').onclick = () => ipcRenderer.send('seek-rel', 10);
document.getElementById('hdr').onclick = () => ipcRenderer.send('toggle-hdr');
document.getElementById('a4k').onclick = () => ipcRenderer.send('toggle-anime4k');
document.getElementById('sub').onclick = () => ipcRenderer.send('cycle-sub');
document.getElementById('audio').onclick = () => ipcRenderer.send('cycle-audio');
document.getElementById('fs').onclick = () => ipcRenderer.send('toggle-fullscreen');
document.getElementById('savelog').onclick = () => ipcRenderer.send('save-log');
document.addEventListener('dragover', (e) => e.preventDefault());
document.addEventListener('drop', (e) => {
  e.preventDefault();
  const f = e.dataTransfer.files && e.dataTransfer.files[0];
  if (f && f.path) ipcRenderer.send('load-file', f.path);
});
document.addEventListener('keydown', (e) => {
  if (e.code === 'Space') { e.preventDefault(); ipcRenderer.send('toggle-pause'); }
  if (e.key === 'f' || e.key === 'F') ipcRenderer.send('toggle-fullscreen');
});
window.__ready = true;
