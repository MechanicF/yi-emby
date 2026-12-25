const { app, BrowserWindow, ipcMain, dialog, sharedTexture } = require('electron');
const path = require('path'), fs = require('fs');

let Mpv = null, loadErr = '';
try { Mpv = require('electron-libmpv'); } catch (e) { loadErr = String(e && e.stack || e); }

const exeDir = path.dirname(process.execPath);
const appDir = __dirname;
function findLibmpv() {
  const cands = [
    path.join(exeDir, 'libmpv-2.dll'),
    path.join(process.resourcesPath || '', 'libmpv-2.dll'),
    path.join(appDir, 'libmpv-2.dll'),
    path.join(process.cwd(), 'libmpv-2.dll'),
  ];
  for (const c of cands) { try { if (c && fs.existsSync(c)) return c; } catch (_) {} }
  return '';
}
const LIBMPV = findLibmpv();
const LOG_PATH = path.join(exeDir, 'proto-log.json');

const R = {
  startedAt: new Date().toISOString(),
  electron: process.versions.electron, chrome: process.versions.chrome, node: process.versions.node,
  platform: process.platform, arch: process.arch, libmpvPath: LIBMPV, loadErr,
  hdrMode: false, init: null, backendInfo: null, file: '',
  frames: { total: 0, kinds: {}, formats: {}, sizes: {}, hdrFrames: 0, skipped: 0, importErr: '', sendErr: '' },
  drawn: 0, drawErr: '', receiver: '', props: {}, events: [], errors: [],
};
let win = null, player = null, sending = false, currentFile = '', saveTimer = null;

function save() {
  try { fs.writeFileSync(LOG_PATH, JSON.stringify(R, null, 2)); } catch (_) {}
  try { fs.writeFileSync(path.join(app.getPath('userData'), 'proto-log.json'), JSON.stringify(R, null, 2)); } catch (_) {}
}
function saveSoon() { if (!saveTimer) saveTimer = setTimeout(() => { saveTimer = null; save(); }, 1000); }
function pushDiag() {
  if (win && !win.isDestroyed()) win.webContents.send('diag', diagText());
  saveSoon();
}
function diagText() {
  const p = R.props;
  const lines = [
    `Electron ${R.electron} / Chromium ${R.chrome} / Node ${R.node}`,
    `libmpv: ${R.libmpvPath || '(未找到 libmpv-2.dll)'}`,
    R.loadErr ? `原生模块加载失败: ${R.loadErr.split('\n')[0]}` : '',
    R.init ? `init: ok=${R.init.ok} backend=${R.init.backend} sharedTexture=${R.init.sharedTexture} hdrSupported=${R.init.hdrSupported}${R.init.gpuError ? ' gpuError=' + R.init.gpuError : ''}${R.init.error ? ' error=' + R.init.error : ''}` : 'init: (未初始化)',
    R.backendInfo ? `adapter: ${R.backendInfo.adapterDescription || '-'} vendor=0x${(R.backendInfo.adapterVendorId || 0).toString(16)} device=0x${(R.backendInfo.adapterDeviceId || 0).toString(16)} crossAdapterBridge=${R.backendInfo.crossAdapterBridge}` : '',
    `HDR模式: ${R.hdrMode ? '开' : '关'}  文件: ${R.file ? path.basename(R.file) : '(未打开，点「打开文件」或拖进来)'}`,
    `播放: t=${p['time-pos'] || '-'} / ${p.duration || '-'}  pause=${p.pause || '-'}  hwdec=${p['hwdec-current'] || '-'}  codec=${p['video-codec'] || '-'}`,
    `帧率: vf-fps=${p['estimated-vf-fps'] || '-'}  display-fps=${p['display-fps'] || '-'}  dropped=${p['frame-drop-count'] || '-'}  vo-dropped=${p['vo-drop-frame-count'] || '-'}`,
    `video-params: ${p['video-params'] || '-'}`,
    `帧: total=${R.frames.total} kinds=${JSON.stringify(R.frames.kinds)} formats=${JSON.stringify(R.frames.formats)} hdrFrames=${R.frames.hdrFrames} skipped=${R.frames.skipped}`,
    `绘制: drawn=${R.drawn} receiver=${R.receiver} drawErr=${R.drawErr || '-'} importErr=${R.frames.importErr || '-'} sendErr=${R.frames.sendErr || '-'}`,
    `Anime4K: ${p['glsl-shaders'] ? '开' : '关'}  sid=${p.sid || '-'} secondary-sid=${p['secondary-sid'] || '-'} aid=${p.aid || '-'}`,
    `日志: ${LOG_PATH}`,
  ];
  return lines.filter(Boolean).join('\n');
}
function prop(n) { try { return player ? player.getRawProperty(n) : ''; } catch (e) { return 'ERR:' + e.message; } }
function refreshProps() {
  if (!player) return;
  for (const n of ['time-pos', 'duration', 'pause', 'hwdec-current', 'video-codec', 'estimated-vf-fps', 'display-fps', 'frame-drop-count', 'vo-drop-frame-count', 'video-params', 'glsl-shaders', 'sid', 'secondary-sid', 'aid', 'path']) {
    R.props[n] = prop(n);
  }
}

function makePlayer() {
  return new Mpv({
    libmpvPath: LIBMPV, width: 1280, height: 720,
    onEvent: (evt) => { if (R.events.length < 120) R.events.push(evt.type + (evt.name ? ':' + evt.name + '=' + evt.value : '')); },
    onFrame: (frame) => {
      R.frames.total++;
      R.frames.kinds[frame.kind] = (R.frames.kinds[frame.kind] || 0) + 1;
      R.frames.formats[frame.pixelFormat] = (R.frames.formats[frame.pixelFormat] || 0) + 1;
      const sz = frame.width + 'x' + frame.height;
      R.frames.sizes[sz] = (R.frames.sizes[sz] || 0) + 1;
      if (frame.hdr) R.frames.hdrFrames++;
      try {
        if (frame.kind === 'sharedTexture' && frame.handle && sharedTexture && win && !win.isDestroyed()) {
          if (sending) { R.frames.skipped++; return; }
          sending = true;
          let imported;
          try {
            imported = sharedTexture.importSharedTexture({
              textureInfo: { pixelFormat: frame.pixelFormat, codedSize: { width: frame.width, height: frame.height }, handle: frame.handle },
              allReferencesReleased: () => { try { imported.release(); } catch (_) {} },
            });
          } catch (e) { R.frames.importErr = String(e && e.message || e); sending = false; return; }
          sharedTexture.sendSharedTexture({ frame: win.webContents.mainFrame, importedSharedTexture: imported })
            .catch(e => { R.frames.sendErr = String(e && e.message || e); })
            .finally(() => { sending = false; });
        } else if (frame.kind === 'software' && frame.buffer && win && !win.isDestroyed()) {
          if (!sending) {
            sending = true;
            win.webContents.send('sw-frame', frame.buffer, frame.width, frame.height, frame.stride || frame.width * 4, frame.pixelFormat);
            setTimeout(() => sending = false, 30);
          } else R.frames.skipped++;
        }
      } catch (e) { R.frames.importErr = String(e && e.message || e); }
      finally { try { player && player.releaseFrame(frame.slotId, frame.generation); } catch (_) {} }
    },
  });
}

function initPlayer(hdr) {
  if (!Mpv) { R.errors.push('electron-libmpv 原生模块加载失败: ' + loadErr); pushDiag(); return; }
  if (player) { try { player.destroy(); } catch (_) {} player = null; }
  R.hdrMode = !!hdr;
  player = makePlayer();
  const init = player.initialize({ width: 1280, height: 720, preferGpu: true, hdr: !!hdr });
  R.init = init;
  try { R.backendInfo = player.getBackendInfo(); } catch (e) { R.backendInfo = { error: String(e.message || e) }; }
  try { player.observeProperty('pause', 'flag'); player.observeProperty('time-pos', 'double'); } catch (_) {}
  try { player.property('hwdec', 'auto-safe'); } catch (_) {}
  pushDiag();
}
function loadFile(f, startAt) {
  if (!player || !f) return;
  currentFile = f; R.file = f;
  try {
    player.command('loadfile', f);
    if (startAt && startAt > 1) setTimeout(() => { try { player.command('seek', String(startAt), 'absolute'); } catch (_) {} }, 800);
    player.property('pause', 'no');
  } catch (e) { R.errors.push('loadfile: ' + String(e.message || e)); }
  pushDiag();
}

async function run() {
  win = new BrowserWindow({
    width: 1280, height: 860, show: true, backgroundColor: '#eef1f5',
    title: '壹Emby libmpv 原型 (Electron 45.8.2)',
    webPreferences: { nodeIntegration: true, contextIsolation: false },
  });
  await win.loadFile(path.join(__dirname, 'index.html'));
  R.receiver = await win.webContents.executeJavaScript('window.__receiver').catch(() => '');
  initPlayer(false);
  const argFile = process.argv.slice(1).find(a => /\.(mp4|mkv|mov|webm|avi|ts|m2ts)$/i.test(a) && fs.existsSync(a));
  if (argFile) loadFile(path.resolve(argFile));
  setInterval(async () => {
    refreshProps();
    if (win && !win.isDestroyed()) {
      R.drawn = await win.webContents.executeJavaScript('window.__drawn').catch(() => R.drawn);
      R.drawErr = await win.webContents.executeJavaScript('window.__drawErr').catch(() => R.drawErr);
    }
    pushDiag();
  }, 1000);
  win.on('closed', () => { save(); });
}

ipcMain.handle('open-file', async () => {
  const r = await dialog.showOpenDialog(win, {
    title: '选择视频文件',
    filters: [{ name: '视频', extensions: ['mp4', 'mkv', 'mov', 'webm', 'avi', 'ts', 'm2ts', 'wmv', 'flv'] }, { name: '全部', extensions: ['*'] }],
    properties: ['openFile'],
  });
  if (!r.canceled && r.filePaths[0]) loadFile(r.filePaths[0]);
  return r.filePaths[0] || '';
});
ipcMain.on('load-file', (e, f) => loadFile(f));
ipcMain.on('toggle-pause', () => { if (player) { const p = prop('pause'); player.property('pause', (p === 'yes' || p === 'true') ? 'no' : 'yes'); } });
ipcMain.on('seek-rel', (e, sec) => { if (player) player.command('seek', String(sec), 'relative'); });
ipcMain.on('toggle-fullscreen', () => { if (win) win.setFullScreen(!win.isFullScreen()); });
ipcMain.on('toggle-hdr', () => {
  const t = parseFloat(prop('time-pos')) || 0;
  initPlayer(!R.hdrMode);
  if (currentFile) loadFile(currentFile, t);
});
ipcMain.on('toggle-anime4k', () => {
  if (!player) return;
  const cur = prop('glsl-shaders');
  if (cur) { player.property('glsl-shaders', ''); }
  else {
    const shaders = ['Anime4K_Clamp_Highlights.glsl', 'Anime4K_Restore_CNN_M.glsl', 'Anime4K_Upscale_CNN_x2_M.glsl']
      .map(f => path.join(appDir, 'shaders', f)).filter(f => fs.existsSync(f));
    // Windows 上 mpv 路径列表分隔符是 ;
    player.property('glsl-shaders', shaders.join(';'));
  }
  setTimeout(() => { refreshProps(); pushDiag(); }, 500);
});
ipcMain.on('cycle-sub', () => { if (player) player.command('cycle', 'sub'); });
ipcMain.on('cycle-audio', () => { if (player) player.command('cycle', 'audio'); });
ipcMain.on('mpv-resize', (e, w, h) => { try { player && player.resize(w, h); } catch (_) {} });
ipcMain.on('save-log', () => { refreshProps(); save(); pushDiag(); });

app.commandLine.appendSwitch('ignore-gpu-blocklist');
app.whenReady().then(() => run().catch(e => { R.fatal = String(e && e.stack || e); save(); console.error(e); }));
app.on('window-all-closed', () => { save(); try { player && player.destroy(); } catch (_) {} app.quit(); });
process.on('uncaughtException', (e) => { R.errors.push('uncaught: ' + String(e && e.stack || e)); save(); });
