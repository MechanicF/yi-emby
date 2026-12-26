<script setup>
import { ref, computed, onMounted } from 'vue'
import { storeToRefs } from 'pinia'
import { useUpdateStore } from '../stores/update.js'
import { confirmDialog } from '../stores/confirm.js'
import { api } from '../api/client.js'
import { useAppStore } from '../stores/app.js'
import { toast } from '../utils/toast.js'
const store = useAppStore()
const navigate = store.navigate
import { resetAccent } from '../utils/color.js'
import Anime4kPicker from '../components/Anime4kPicker.vue'
import UiButton from '../components/ui/Button.vue'
import UiInput from '../components/ui/Input.vue'
import UiSelect from '../components/ui/Select.vue'
import UiSlider from '../components/ui/Slider.vue'
import UiSwitch from '../components/ui/Switch.vue'

// 内置 DuckLog client_id（公开标识符，与 Rust DEFAULT_DUCKLOG_CLIENT_ID
// 一致）。后端 DTO 永远回填生效值，前端靠它判断用户是否自定义过；
// 该值永不渲染到界面——默认只显示「已内置 client_id」。
const BUILTIN_DUCKLOG_CLIENT_ID = '1b8d2b871123b5fbdf2bfea3003bb42ff9f7de36e0d3dc13'

const loading = ref(true)
const saving = ref(false)
const duckBusy = ref(false)
const updateStore = useUpdateStore()
const { busy: updateBusy, message: updateMsg, progress: updateProgress, failed: updateFailed } = storeToRefs(updateStore)
const fmtMB = (n) => `${(n / 1048576).toFixed(1)} MB`
async function cancelUpdate() { await updateStore.cancel() }
function openManualDownload() { updateStore.openManualDownload() }
async function checkUpdate() {
  try {
    const u = await updateStore.checkAndInstall()
    if (u?.version) {
      try { await api.notify('壹Emby 有新版本', `版本 ${u.version} 正在下载安装，完成后自动重启`) } catch { /* 静默 */ }
    }
  } catch { /* 全局进度卡已显示中文错误与重试入口 */ }
}
// 0.5.5 Tauri dialog 插件：系统文件夹选择器选截图目录
async function pickScreenshotDir() {
  if (api.isMock) { toast('演示模式不可选目录'); return }
  try {
    const dir = await api.pickDirectory()
    if (dir) form.value.screenshot_dir = dir
  } catch (e) { toast(e.message || '选择目录失败', 'error') }
}
// 高级区输入框草稿：自定义时回填自定义值，用内置时为空（不回显内置值）。
// 保存发送草稿：填了=覆盖，清空=后端恢复内置默认（原有逻辑保留）。
const duckIdDraft = ref('')
const form = ref({
  anime4k_default: 'a-fast',
  cache_mb: 512,
  ducklog_client_id: '',
  ducklog_logged_in: false,
  ducklog_username: null,
  home_layout: '',
  danmu_enabled: true,
  danmu_api_url: '',
  danmu_opacity: 0.85,
  danmu_font_size: 22,
  danmu_speed: 1,
  proxy_enabled: false,
  proxy_url: '',
  screenshot_dir: '',
  anime4k_restore: true,
  anime4k_enhance: false,
  proxy_mode: 'system', ignore_ssl: false,
  hwdec: 'auto', gpu_adapter: '', sdr_to_hdr: false, playback_engine: 'texture', hdr_output: true, tmdb_api_key: '',
  sub_style: 'outline', sub_font: 'Microsoft YaHei UI', sub_color: '#FFFFFF',
  danmu_style: 'scroll', danmu_font: 'Microsoft YaHei UI', danmu_color: '#FFFFFF',
  danmu_force_override: false, danmu_line_height: 1.3,
  danmu_anti_occlusion: true, danmu_buffer_sync: true,
  image_cache_mb: 512, image_cache_refresh_days: 7,
  play_cache_keep: false, play_cache_dir: '',
  library_virtual: true, list_animation: true,
})

const clamp = (v, lo, hi, dflt) => {
  const n = Number(v)
  return Number.isFinite(n) ? Math.min(hi, Math.max(lo, n)) : dflt
}
// 后端旧版本可能缺新字段：归一化兜底，避免 undefined 冲掉默认值
function normalize() {
  form.value.danmu_enabled = form.value.danmu_enabled !== false
  form.value.danmu_api_url = (form.value.danmu_api_url || '').trim()
  form.value.danmu_opacity = clamp(form.value.danmu_opacity, 0.2, 1, 0.85)
  form.value.danmu_font_size = Math.round(clamp(form.value.danmu_font_size, 14, 36, 22))
  form.value.danmu_speed = clamp(form.value.danmu_speed, 0.5, 2, 1)
  form.value.proxy_enabled = !!form.value.proxy_enabled
  form.value.proxy_url = (form.value.proxy_url || '').trim()
  form.value.screenshot_dir = (form.value.screenshot_dir || '').trim()
  if (form.value.anime4k_default === 'fast') form.value.anime4k_default = 'a-fast'
  if (form.value.anime4k_default === 'hq') form.value.anime4k_default = 'a-hq'
  form.value.anime4k_restore = form.value.anime4k_restore !== false
  form.value.anime4k_enhance = !!form.value.anime4k_enhance
  const f = form.value
  f.proxy_mode = ['direct','system','custom'].includes(f.proxy_mode) ? f.proxy_mode : (f.proxy_enabled ? 'custom' : 'system')
  f.ignore_ssl = !!f.ignore_ssl
  f.hwdec = ['auto','d3d11-copy','d3d11','no'].includes(f.hwdec) ? f.hwdec : 'auto'
  f.gpu_adapter = f.gpu_adapter || ''; f.sdr_to_hdr = !!f.sdr_to_hdr; f.tmdb_api_key = f.tmdb_api_key || ''
  f.playback_engine = ['texture','wid'].includes(f.playback_engine) ? f.playback_engine : 'texture'
  f.hdr_output = f.hdr_output !== false
  f.sub_style = f.sub_style || 'outline'; f.sub_font = f.sub_font || 'Microsoft YaHei UI'; f.sub_color = f.sub_color || '#FFFFFF'
  f.danmu_style = f.danmu_style || 'scroll'; f.danmu_font = f.danmu_font || 'Microsoft YaHei UI'; f.danmu_color = f.danmu_color || '#FFFFFF'
  f.danmu_force_override = !!f.danmu_force_override; f.danmu_line_height = clamp(f.danmu_line_height, 1, 2.5, 1.3)
  f.danmu_anti_occlusion = f.danmu_anti_occlusion !== false; f.danmu_buffer_sync = f.danmu_buffer_sync !== false
  f.image_cache_mb = clamp(f.image_cache_mb, 64, 8192, 512); f.image_cache_refresh_days = clamp(f.image_cache_refresh_days, 1, 90, 7)
  f.play_cache_keep = !!f.play_cache_keep; f.play_cache_dir = f.play_cache_dir || ''
  f.library_virtual = f.library_virtual !== false; f.list_animation = f.list_animation !== false
}
const duckIsCustom = computed(() => {
  const v = (form.value.ducklog_client_id || '').trim()
  return !!v && v !== BUILTIN_DUCKLOG_CLIENT_ID
})
function syncDuckDraft() {
  duckIdDraft.value = duckIsCustom.value ? form.value.ducklog_client_id.trim() : ''
}

async function load() {
  loading.value = true
  try {
    const s = await api.getSettings()
    store.settings = s
    form.value = { ...form.value, ...s }
    normalize()
    syncDuckDraft()
    loadCacheStats()
  } catch (e) {
    toast(e.message, 'error')
  } finally {
    loading.value = false
  }
}

async function save(silent = false) {
  saving.value = true
  try {
    // home_layout 必须原样带回，否则保存设置会把首页栏目编排冲掉
    const saved = await api.setSettings({
      anime4k_default: form.value.anime4k_default,
      cache_mb: Math.max(0, Math.round(Number(form.value.cache_mb) || 0)),
      ducklog_client_id: duckIdDraft.value.trim(),
      ducklog_logged_in: form.value.ducklog_logged_in,
      ducklog_username: form.value.ducklog_username,
      home_layout: form.value.home_layout || store.settings?.home_layout ||
        JSON.stringify([
          { id: 'resume', visible: true }, { id: 'favorites', visible: true },
          { id: 'bento', visible: true }, { id: 'latest', visible: true },
          { id: 'libraries', visible: true },
        ]),
      danmu_enabled: !!form.value.danmu_enabled,
      danmu_api_url: (form.value.danmu_api_url || '').trim(),
      danmu_opacity: clamp(form.value.danmu_opacity, 0.2, 1, 0.85),
      danmu_font_size: Math.round(clamp(form.value.danmu_font_size, 14, 36, 22)),
      danmu_speed: clamp(form.value.danmu_speed, 0.5, 2, 1),
      proxy_url: (form.value.proxy_url || '').trim(),
      screenshot_dir: (form.value.screenshot_dir || '').trim(),
      anime4k_restore: !!form.value.anime4k_restore,
      anime4k_enhance: !!form.value.anime4k_enhance,
      proxy_mode: form.value.proxy_mode, proxy_enabled: form.value.proxy_mode === 'custom', ignore_ssl: !!form.value.ignore_ssl,
      hwdec: form.value.hwdec, gpu_adapter: form.value.gpu_adapter, sdr_to_hdr: !!form.value.sdr_to_hdr,
      playback_engine: form.value.playback_engine, hdr_output: !!form.value.hdr_output,
      tmdb_api_key: (form.value.tmdb_api_key || '').trim(),
      sub_style: form.value.sub_style, sub_font: form.value.sub_font, sub_color: form.value.sub_color,
      // sub2_* 后端保留兼容但播放不读（主/副共用样式），前端不再回传假值
      danmu_style: form.value.danmu_style, danmu_font: form.value.danmu_font, danmu_color: form.value.danmu_color,
      danmu_force_override: !!form.value.danmu_force_override, danmu_line_height: Number(form.value.danmu_line_height),
      danmu_anti_occlusion: !!form.value.danmu_anti_occlusion, danmu_buffer_sync: !!form.value.danmu_buffer_sync,
      image_cache_mb: Number(form.value.image_cache_mb), image_cache_refresh_days: Number(form.value.image_cache_refresh_days),
      play_cache_keep: !!form.value.play_cache_keep, play_cache_dir: (form.value.play_cache_dir || '').trim(),
      library_virtual: !!form.value.library_virtual, list_animation: !!form.value.list_animation,
    })
    store.settings = saved
    form.value = { ...form.value, ...saved }
    normalize()
    syncDuckDraft()
    if (!silent) toast('设置已保存')
  } catch (e) {
    toast(e.message, 'error')
  } finally {
    saving.value = false
  }
}

const proxyTesting = ref(false)
const proxyTestResult = ref('')
async function testProxy() {
  proxyTesting.value = true
  proxyTestResult.value = ''
  try {
    proxyTestResult.value = await api.testProxy((form.value.proxy_url || '').trim())
  } catch (e) {
    proxyTestResult.value = e.message
  } finally {
    proxyTesting.value = false
  }
}

async function duckLogin() {
  duckBusy.value = true
  try {
    await save(true) // make sure the client_id on disk matches the input
    const res = await api.ducklogLogin()
    toast(`DuckLog 已登录：${res.username}`)
    await load()
  } catch (e) {
    toast(e.message, 'error')
  } finally {
    duckBusy.value = false
  }
}

async function duckLogout() {
  duckBusy.value = true
  try {
    await api.ducklogLogout()
    toast('DuckLog 已登出')
    await load()
  } catch (e) {
    toast(e.message, 'error')
  } finally {
    duckBusy.value = false
  }
}

const CACHE_ROWS = [
  { kind: 'metadata', field: 'metadata_bytes', label: '日志文件', desc: '运行日志（清理只删日志，不动设置）' },
  { kind: 'image', field: 'image_bytes', label: '图片缓存', desc: '海报/背景图缓存' },
  { kind: 'danmu', field: 'danmu_bytes', label: '弹幕缓存', desc: '弹幕数据缓存' },
  { kind: 'play', field: 'play_bytes', label: '播放缓存', desc: '播放时预读的影片数据' },
  { kind: 'screenshot', field: 'screenshot_bytes', label: '截图文件', desc: '播放截图（清理会删截图）' },
]
async function toggleIgnoreSsl(next) {
  if (next && !(await confirmDialog({
    title: '开启忽略 SSL 证书校验？',
    message: '忽略 SSL 证书校验会降低连接安全性，仅建议自签证书服务器使用。',
    confirmText: '确定开启',
  }))) return
  form.value.ignore_ssl = !!next
}
const cacheStats = ref(null)
const fmtBytes = (n) => {
  n = Number(n) || 0
  if (n < 1024) return `${n} B`
  if (n < 1048576) return `${(n / 1024).toFixed(1)} KB`
  if (n < 1073741824) return `${(n / 1048576).toFixed(1)} MB`
  return `${(n / 1073741824).toFixed(2)} GB`
}
async function loadCacheStats() { try { cacheStats.value = await api.cacheStats() } catch { cacheStats.value = null } }
async function clearCacheKind(kind, label) {
  if (!(await confirmDialog({
    title: `清理${label}？`,
    message: '此操作不可恢复。',
    confirmText: '确定清理',
    danger: true,
  }))) return
  try { const freed = await api.clearCache(kind); toast(`已清理${label}，释放 ${fmtBytes(freed)}`); await loadCacheStats() }
  catch (e) { toast(`清理失败：${e?.message || e}`, 'error') }
}
const subPreviewStyle = () => {
  const st = form.value.sub_style
  const base = { fontFamily: form.value.sub_font || 'sans-serif', color: form.value.sub_color }
  if (st === 'box') return { ...base, background: 'rgba(0,0,0,.6)', padding: '2px 8px', borderRadius: '4px' }
  if (st === 'outline') return { ...base, textShadow: '1px 0 2px #000,-1px 0 2px #000,0 1px 2px #000,0 -1px 2px #000' }
  return base
}
const SETTING_CATS = [
  { id: 'set-general', label: '通用' }, { id: 'set-network', label: '网络' },
  { id: 'set-video', label: '视频' }, { id: 'set-subtitle', label: '字幕' },
  { id: 'set-danmu', label: '弹幕' }, { id: 'set-cache', label: '缓存' },
  { id: 'set-about', label: '关于' },
]
const activeCat = ref('set-general')
function goCat(id) {
  if (activeCat.value === id) return
  activeCat.value = id
  document.querySelector('.main')?.scrollTo({ top: 0, behavior: 'instant' })
}
onMounted(() => { resetAccent(); load() })
</script>

<template>
  <div class="page settings-page">
    <div class="kicker">— 设置</div>
    <h1>设置</h1>
    <p class="sub" style="margin-bottom:32px">播放与记录偏好，保存后立即生效。</p>
    <div v-if="loading" class="spinner" />
    <div v-else class="settings-layout">
      <nav class="settings-nav" aria-label="设置分类">
        <button
          v-for="c in SETTING_CATS" :key="c.id"
          :class="{ on: activeCat === c.id }" :aria-current="activeCat === c.id ? 'true' : undefined"
          @click="goCat(c.id)"
        >{{ c.label }}</button>
      </nav>
      <div class="settings-main">
      <section v-if="activeCat === 'set-general'" id="set-general" class="setting-block glass">
        <h3>外观</h3>
        <div class="setting-row">
          <div class="sr-info"><b>媒体库虚拟滚动</b><small>大媒体库只渲染可见行，滚动更顺；关闭回退普通网格</small></div>
          <UiSwitch v-model="form.library_virtual" aria-label="媒体库虚拟滚动" />
        </div>
        <div class="setting-row">
          <div class="sr-info"><b>列表动效</b><small>收藏/搜索等列表增删时的平滑过渡；系统「减少动态效果」开启时自动关闭</small></div>
          <UiSwitch v-model="form.list_animation" aria-label="列表动效" />
        </div>
      </section>

      <section v-if="activeCat === 'set-general'" class="setting-block glass">
        <h3>首页栏目</h3>
        <p>继续观看 / 收藏 / 我的栏目 / 最新入库 / 媒体库的顺序与显隐，在首页编辑模式里拖动编排。</p>
        <UiButton variant="secondary" @click="navigate('home', { editNonce: Date.now() })">✎ 编辑首页栏目</UiButton>
      </section>

      <section v-if="activeCat === 'set-general'" class="setting-block glass">
        <h3>DuckLog 观看记录</h3>
        <p>登录后播放记录会同步到 DuckLog，点登录打开系统浏览器授权即可。</p>
        <div class="duck-status-row">
          <span v-if="form.ducklog_logged_in" style="display:inline-flex;align-items:center;gap:8px">
            <span class="dot" />已登录{{ form.ducklog_username ? `：${form.ducklog_username}` : '' }}
          </span>
          <span v-else style="color:var(--muted)">未登录</span>
          <UiButton v-if="!form.ducklog_logged_in" variant="secondary" :disabled="duckBusy" @click="duckLogin">
            {{ duckBusy ? '等待浏览器授权…' : '登录 DuckLog' }}
          </UiButton>
          <UiButton v-else variant="destructive" :disabled="duckBusy" @click="duckLogout">登出</UiButton>
        </div>
      </section>

      <section v-if="activeCat === 'set-network'" id="set-network" class="setting-block glass">
        <h3>网络设置</h3>
        <p>开启后所有网络请求都走代理：服务器、图片、弹幕、观看记录与播放流，没有例外。默认使用系统代理，保存后立即生效。</p>
        <div class="setting-row">
          <div class="sr-info"><b>代理模式</b><small>直连 / 跟随系统代理 / 自定义地址</small></div>
          <UiSelect v-model="form.proxy_mode" :options="[{value:'direct',label:'直连'},{value:'system',label:'系统代理'},{value:'custom',label:'自定义'}]" aria-label="代理模式" />
        </div>
        <div class="setting-row" :class="{ off: form.proxy_mode !== 'custom' }">
          <div class="sr-info"><b>代理地址</b><small>http:// 或 socks5://，可带账号密码</small></div>
          <div class="field" style="flex:1;min-width:260px;max-width:480px;margin-bottom:0">
            <UiInput v-model="form.proxy_url" class="max-w-72" type="text" placeholder="http://127.0.0.1:7890 或 socks5://127.0.0.1:1080" autocomplete="off" spellcheck="false" aria-label="代理地址" :disabled="form.proxy_mode !== 'custom'" />
          </div>
          <UiButton variant="ghost" :disabled="proxyTesting" @click="testProxy">{{ proxyTesting ? '测试中…' : '测试连接' }}</UiButton>
        </div>
        <p v-if="proxyTestResult" class="proxy-result">{{ proxyTestResult }}</p>
        <div class="setting-row">
          <div class="sr-info"><b>忽略 SSL 证书校验</b><small>仅自签证书服务器需要；开启后存在中间人风险，默认关</small></div>
          <UiSwitch :model-value="form.ignore_ssl" aria-label="忽略 SSL 证书校验" @update:modelValue="toggleIgnoreSsl" />
        </div>
        <p v-if="form.ignore_ssl" class="ssl-warn">⚠ 已忽略证书校验：连接不再验证服务器身份，请勿在不可信网络下使用。</p>
        <div class="setting-row">
          <div class="sr-info"><b>TMDB API Key</b><small>首页大图显示 TMDB 热门；留空使用内置默认，填自己的 Key 则覆盖默认</small></div>
          <UiInput v-model="form.tmdb_api_key" class="max-w-72" type="password" placeholder="留空使用内置默认" autocomplete="off" spellcheck="false" aria-label="TMDB API Key" />
        </div>
      </section>

      <section v-if="activeCat === 'set-video'" id="set-video" class="setting-block glass">
        <h3>Anime4K 默认档位</h3>
        <p>开始播放时默认应用的超分档位（详情页预选「自动」时生效）；播放中按 A 键可随时切换。动漫内容建议开启。</p>
        <Anime4kPicker
          v-model="form.anime4k_default"
          :restore="form.anime4k_restore" :enhance="form.anime4k_enhance"
          @update:restore="form.anime4k_restore = $event"
          @update:enhance="form.anime4k_enhance = $event"
        />
        <p>播放器内手动切换的档位与开关会被记住，下次自动沿用。</p>
      </section>

      <section v-if="activeCat === 'set-video'" class="setting-block glass">
        <h3>视频设置</h3>
        <p>硬件解码与输出选项，下次播放生效。</p>
        <div class="setting-row">
          <div class="sr-info"><b>播放引擎</b><small>纹理引擎（默认）：画面进界面层，控件/弹幕可直接叠加；兼容引擎：旧子窗口方式。纹理启动失败会自动回退兼容引擎并提示。下次播放生效</small></div>
          <UiSelect v-model="form.playback_engine" :options="[{value:'texture',label:'纹理引擎'},{value:'wid',label:'兼容引擎'}]" aria-label="播放引擎" />
        </div>
        <div class="setting-row">
          <div class="sr-info"><b>HDR 输出</b><small>纹理引擎以 HDR 管线输出（需显示器开启 HDR）；初始化失败自动降级 SDR 并提示</small></div>
          <UiSwitch v-model="form.hdr_output" aria-label="HDR 输出" />
        </div>
        <div class="setting-row">
          <div class="sr-info"><b>硬件解码</b><small>D3D11 Copy 兼容性最好；软解最吃 CPU</small></div>
          <UiSelect v-model="form.hwdec" :options="[{value:'auto',label:'自动'},{value:'d3d11-copy',label:'D3D11 Copy'},{value:'d3d11',label:'D3D11'},{value:'no',label:'软解'}]" aria-label="硬件解码" />
        </div>
        <div class="setting-row">
          <div class="sr-info"><b>显卡适配器</b><small>留空自动；可填适配器名称或序号（多显卡时指定）</small></div>
          <UiInput v-model="form.gpu_adapter" class="max-w-72" placeholder="自动" aria-label="显卡适配器" />
        </div>
        <div class="setting-row">
          <div class="sr-info"><b>SDR 转 HDR</b><small>逆色调映射提升亮度，HDR 显示器上效果更明显</small></div>
          <UiSwitch v-model="form.sdr_to_hdr" aria-label="SDR 转 HDR" />
        </div>
      </section>

      <section v-if="activeCat === 'set-subtitle'" id="set-subtitle" class="setting-block glass">
        <h3>字幕样式</h3>
        <p>字幕样式下次播放生效（主/副字幕共用同一套样式）。</p>
        <div class="setting-row">
          <div class="sr-info"><b>主字幕</b><small>样式 / 字体 / 颜色</small></div>
          <UiSelect v-model="form.sub_style" :options="[{value:'default',label:'默认'},{value:'outline',label:'描边阴影'},{value:'box',label:'背景框'}]" aria-label="主字幕样式" />
          <UiInput v-model="form.sub_font" class="max-w-72" aria-label="主字幕字体" />
          <input v-model="form.sub_color" type="color" class="set-color" aria-label="主字幕颜色" />
        </div>
        <div class="style-preview sub-preview" aria-hidden="true">
          <span :style="subPreviewStyle()">主字幕预览：这是一句台词</span>
          <span :style="subPreviewStyle()">Secondary subtitle preview</span>
        </div>
      </section>

      <section v-if="activeCat === 'set-danmu'" id="set-danmu" class="setting-block glass">
        <h3>弹幕</h3>
        <p>播放时从弹幕接口拉取并滚动显示。接口地址留空使用内置默认，也可填自定义地址。</p>
        <div class="setting-row">
          <div class="sr-info">
            <b>启用弹幕</b>
            <small>关闭后播放页不拉取、不显示弹幕</small>
          </div>
          <UiSwitch v-model="form.danmu_enabled" aria-label="启用弹幕" />
        </div>
        <div class="setting-row" :class="{ off: !form.danmu_enabled }">
          <div class="sr-info">
            <b>接口地址</b>
            <small>自定义弹幕 API 服务根地址，留空用内置默认</small>
          </div>
          <div class="field" style="flex:1;min-width:260px;max-width:480px;margin-bottom:0">
            <UiInput v-model="form.danmu_api_url" class="max-w-72" placeholder="留空使用内置默认" autocomplete="off" spellcheck="false" aria-label="弹幕接口地址" :disabled="!form.danmu_enabled" />
          </div>
        </div>
        <div class="setting-row" :class="{ off: !form.danmu_enabled }">
          <div class="sr-info">
            <b>不透明度</b>
            <small>弹幕文字的可见程度</small>
          </div>
          <UiSlider v-model="form.danmu_opacity" :min="0.2" :max="1" :step="0.05" :disabled="!form.danmu_enabled" aria-label="弹幕不透明度" class="max-w-56 flex-1" />
          <span class="sr-val">{{ Math.round(form.danmu_opacity * 100) }}%</span>
        </div>
        <div class="setting-row" :class="{ off: !form.danmu_enabled }">
          <div class="sr-info">
            <b>字号</b>
            <small>弹幕文字大小（px）</small>
          </div>
          <UiSlider v-model="form.danmu_font_size" :min="14" :max="36" :step="1" :disabled="!form.danmu_enabled" aria-label="弹幕字号" class="max-w-56 flex-1" />
          <span class="sr-val">{{ form.danmu_font_size }} px</span>
        </div>
        <div class="setting-row" :class="{ off: !form.danmu_enabled }">
          <div class="sr-info">
            <b>速度</b>
            <small>滚动速度倍率，1 为默认</small>
          </div>
          <UiSlider v-model="form.danmu_speed" :min="0.5" :max="2" :step="0.1" :disabled="!form.danmu_enabled" aria-label="弹幕速度" class="max-w-56 flex-1" />
          <span class="sr-val">{{ Number(form.danmu_speed).toFixed(1) }}×</span>
        </div>
        <div class="setting-row" :class="{ off: !form.danmu_enabled }">
          <div class="sr-info"><b>弹幕样式</b><small>滚动 / 顶部固定 / 底部固定（强制覆盖原模式）</small></div>
          <UiSelect v-model="form.danmu_style" :options="[{value:'scroll',label:'滚动'},{value:'top',label:'顶部'},{value:'bottom',label:'底部'}]" :disabled="!form.danmu_enabled" aria-label="弹幕样式" />
        </div>
        <div class="setting-row" :class="{ off: !form.danmu_enabled }">
          <div class="sr-info"><b>字体 / 颜色</b><small>强制覆盖开启后所有弹幕统一此颜色</small></div>
          <UiInput v-model="form.danmu_font" class="max-w-72" aria-label="弹幕字体" :disabled="!form.danmu_enabled" />
          <input v-model="form.danmu_color" type="color" class="set-color" :disabled="!form.danmu_enabled" aria-label="弹幕颜色" />
          <span class="sr-val">{{ form.danmu_color }}</span>
        </div>
        <div class="setting-row" :class="{ off: !form.danmu_enabled }">
          <div class="sr-info"><b>强制覆盖颜色</b><small>忽略弹幕自带颜色</small></div>
          <UiSwitch v-model="form.danmu_force_override" :disabled="!form.danmu_enabled" aria-label="强制覆盖弹幕颜色" />
        </div>
        <div class="setting-row" :class="{ off: !form.danmu_enabled }">
          <div class="sr-info"><b>行高</b><small>弹幕轨道间距倍率</small></div>
          <UiSlider v-model="form.danmu_line_height" :min="1" :max="2.5" :step="0.1" :disabled="!form.danmu_enabled" aria-label="弹幕行高" class="max-w-56 flex-1" />
          <span class="sr-val">{{ Number(form.danmu_line_height).toFixed(1) }}</span>
        </div>
        <div class="style-preview" aria-hidden="true">
          <span :style="{ fontFamily: form.danmu_font, color: form.danmu_color, fontSize: form.danmu_font_size + 'px', lineHeight: form.danmu_line_height, opacity: form.danmu_opacity }">前方高能预警！！！</span>
          <span :style="{ fontFamily: form.danmu_font, color: form.danmu_force_override ? form.danmu_color : '#ffd166', fontSize: form.danmu_font_size + 'px', lineHeight: form.danmu_line_height, opacity: form.danmu_opacity }">这画质绝了</span>
        </div>
        <div class="setting-row" :class="{ off: !form.danmu_enabled }">
          <div class="sr-text"><b>防遮挡</b><small>弹幕不压字幕与控制条，爆发时自动抽稀，菜单打开时变淡</small></div>
          <UiSwitch v-model="form.danmu_anti_occlusion" :disabled="!form.danmu_enabled" aria-label="弹幕防遮挡" />
        </div>
        <div class="setting-row" :class="{ off: !form.danmu_enabled }">
          <div class="sr-text"><b>缓冲同步</b><small>缓冲/加载时弹幕同步暂停，恢复后与画面对齐不追赶</small></div>
          <UiSwitch v-model="form.danmu_buffer_sync" :disabled="!form.danmu_enabled" aria-label="弹幕缓冲同步" />
        </div>
        <p class="compat-note">兼容弹幕 API：内置默认（留空）或任意 danmu-api 兼容服务根地址，填入上方「接口地址」即可。</p>
      </section>

<section v-if="activeCat === 'set-cache'" id="set-cache" class="setting-block glass">
        <h3>储存与缓存</h3>
        <p>已用空间为真实目录统计；清理只删缓存文件，不动账号与配置。</p>
        <div class="setting-row">
          <div class="sr-info"><b>截图保存位置</b><small>留空用默认目录</small></div>
          <UiInput v-model="form.screenshot_dir" class="max-w-72" placeholder="默认目录" aria-label="截图保存位置" />
          <UiButton variant="secondary" @click="pickScreenshotDir">选择目录…</UiButton>
          <UiButton v-if="form.screenshot_dir" variant="secondary" @click="form.screenshot_dir = ''">恢复默认</UiButton>
        </div>
        <div v-for="c in CACHE_ROWS" :key="c.kind" class="setting-row">
          <div class="sr-info"><b>{{ c.label }}</b><small>{{ c.desc }}</small></div>
          <span class="sr-val">{{ cacheStats ? fmtBytes(cacheStats[c.field]) : '统计中…' }}</span>
          <UiButton variant="ghost" size="sm" @click="clearCacheKind(c.kind, c.label)">清理</UiButton>
        </div>
        <div class="setting-row">
          <div class="sr-info"><b>图片缓存上限 / 更新间隔</b><small>海报等图片保存在本地：超过上限自动删最旧的，超过更新间隔重新下载</small></div>
          <UiInput v-model.number="form.image_cache_mb" class="w-28" type="number" aria-label="图片缓存上限 MB" min="64" max="8192" />
          <UiInput v-model.number="form.image_cache_refresh_days" class="w-28" type="number" aria-label="图片缓存更新间隔天" min="1" max="90" />
        </div>
        <div class="setting-row">
          <div class="sr-info"><b>保留播放缓存</b><small>关：退出播放后清理；开：保留到上限</small></div>
          <UiSwitch v-model="form.play_cache_keep" aria-label="保留播放缓存" />
        </div>
        <div class="setting-row">
          <div class="sr-info"><b>播放缓存上限</b><small>提前下载的影片数据量，当前 {{ form.cache_mb }} MB</small></div>
          <UiSlider v-model="form.cache_mb" :min="0" :max="2048" :step="64" aria-label="播放缓存上限 MB" class="max-w-56 flex-1" />
          <span class="sr-val">{{ form.cache_mb }} MB</span>
        </div>
        <div class="setting-row">
          <div class="sr-info"><b>播放缓存位置</b><small>留空用默认目录</small></div>
          <UiInput v-model="form.play_cache_dir" class="max-w-72" placeholder="默认目录" aria-label="播放缓存位置" />
        </div>
      </section>

      <section v-if="activeCat === 'set-about'" id="set-about" class="setting-block glass">
        <div class="about-version">
          <div class="about-name">壹Emby</div>
          <div class="about-ver">{{ api.appVersion ? `v${api.appVersion}` : (api.isMock ? '演示模式' : '版本未知') }}</div>
        </div>
        <h3>日志位置</h3>
        <p>主进程日志：<code>%APPDATA%\壹Emby\logs\main.log</code>；播放日志：<code>%APPDATA%\lol.1e.nepemby\logs\yiemby.log</code>。反馈播放问题时把这两个文件发来即可。</p>
        <h3>软件更新</h3>
        <p>通过 GitHub Releases 检查新版，签名校验后下载安装并自动重启。</p>
        <div style="display:flex;align-items:center;gap: 16px;flex-wrap:wrap">
          <UiButton variant="secondary" :disabled="updateBusy" @click="checkUpdate">
            {{ updateBusy ? '处理中…' : (updateFailed ? '重试更新' : '检查更新') }}
          </UiButton>
          <UiButton v-if="updateBusy" variant="secondary" @click="cancelUpdate">取消更新</UiButton>
          <UiButton v-if="updateFailed && !updateBusy" variant="secondary" @click="openManualDownload">手动下载最新版</UiButton>
          <span v-if="updateMsg" style="color:var(--muted);font-size:13px">{{ updateMsg }}</span>
        </div>
        <div v-if="updateProgress && (updateBusy || updateFailed || updateProgress.total)" style="margin-top: 16px;max-width:520px">
          <div style="height:8px;border-radius:99px;background:var(--surface-2);overflow:hidden">
            <div :style="{ width: Math.min(100, updateProgress.percent || 0) + '%', height: '100%', background: 'var(--accent, #2456e6)', transition: 'width .25s' }" />
          </div>
          <div style="color:var(--muted);font-size:12.5px;margin-top:8px">
            {{ updateProgress.stage }}
            <template v-if="updateProgress.total"> · {{ fmtMB(updateProgress.transferred) }} / {{ fmtMB(updateProgress.total) }} · {{ (updateProgress.percent || 0).toFixed(1) }}%<template v-if="updateProgress.bytesPerSecond"> · {{ fmtMB(updateProgress.bytesPerSecond) }}/s</template></template>
          </div>
        </div>
      </section>

      <div class="settings-savebar">
        <span class="savebar-hint">改动在保存后生效，切换分类不会丢失</span>
        <UiButton size="lg" :disabled="saving" @click="save()">
          {{ saving ? '保存中…' : '保存设置' }}
        </UiButton>
      </div>
      </div>
    </div>
  </div>
</template>
