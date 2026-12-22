<script setup>
import { ref, computed, onMounted } from 'vue'
import { api } from '../api/client.js'
import { store, navigate, toast } from '../store.js'
import { resetAccent } from '../utils/color.js'
import { ANIME4K_OPTIONS } from '../utils/format.js'

// 内置 DuckLog client_id（公开标识符，与 Rust DEFAULT_DUCKLOG_CLIENT_ID
// 一致）。后端 DTO 永远回填生效值，前端靠它判断用户是否自定义过；
// 该值永不渲染到界面——默认只显示「已内置 client_id」。
const BUILTIN_DUCKLOG_CLIENT_ID = '1b8d2b871123b5fbdf2bfea3003bb42ff9f7de36e0d3dc13'

const loading = ref(true)
const saving = ref(false)
const duckBusy = ref(false)
const updateBusy = ref(false)
const updateMsg = ref('')
// 0.5.5 Tauri notification 插件：发现新版发系统通知（失败静默）
async function notifyUpdate(version) {
  if (api.isMock) return
  try {
    const n = await import('@tauri-apps/plugin-notification')
    if (!(await n.isPermissionGranted())) await n.requestPermission()
    n.sendNotification({ title: '壹Emby 有新版本', body: `版本 ${version} 正在下载安装，完成后自动重启` })
  } catch { /* 静默 */ }
}
async function checkUpdate() {
  if (updateBusy.value) return
  updateBusy.value = true; updateMsg.value = '正在检查…'
  try {
    const u = await api.checkUpdate()
    if (!u) { updateMsg.value = '已是最新版本'; return }
    updateMsg.value = `发现新版本 ${u.version}，正在下载安装，完成后自动重启…`
    notifyUpdate(u.version)
    await api.installUpdate()
  } catch (e) { updateMsg.value = e.message; toast(e.message, 'error') }
  finally { updateBusy.value = false }
}
// 0.5.5 Tauri dialog 插件：系统文件夹选择器选截图目录
async function pickScreenshotDir() {
  if (api.isMock) { toast('演示模式不可选目录'); return }
  try {
    const { open } = await import('@tauri-apps/plugin-dialog')
    const dir = await open({ directory: true, multiple: false, title: '选择截图保存目录' })
    if (typeof dir === 'string' && dir) form.value.screenshot_dir = dir
  } catch (e) { toast(e.message || '选择目录失败', 'error') }
}
const duckAdvanced = ref(false)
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
  theme: 'light',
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
})

const clamp = (v, lo, hi, dflt) => {
  const n = Number(v)
  return Number.isFinite(n) ? Math.min(hi, Math.max(lo, n)) : dflt
}
// 后端旧版本可能缺新字段：归一化兜底，避免 undefined 冲掉默认值
function normalize() {
  form.value.theme = form.value.theme === 'dark' ? 'dark' : 'light'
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
}
// 外观切换即时预览（改 dataset + store，App 的 watch 同步）；
// 点「保存设置」才持久化，不保存刷新后恢复原主题。
function chooseTheme(t) {
  form.value.theme = t
  document.documentElement.dataset.theme = t
  if (store.settings) store.settings = { ...store.settings, theme: t }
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
      theme: form.value.theme === 'dark' ? 'dark' : 'light',
      danmu_enabled: !!form.value.danmu_enabled,
      danmu_api_url: (form.value.danmu_api_url || '').trim(),
      danmu_opacity: clamp(form.value.danmu_opacity, 0.2, 1, 0.85),
      danmu_font_size: Math.round(clamp(form.value.danmu_font_size, 14, 36, 22)),
      danmu_speed: clamp(form.value.danmu_speed, 0.5, 2, 1),
      proxy_enabled: !!form.value.proxy_enabled,
      proxy_url: (form.value.proxy_url || '').trim(),
      screenshot_dir: (form.value.screenshot_dir || '').trim(),
      anime4k_restore: !!form.value.anime4k_restore,
      anime4k_enhance: !!form.value.anime4k_enhance,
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

onMounted(() => { resetAccent(); load() })
</script>

<template>
  <div class="page" style="max-width:880px">
    <div class="kicker">— 设置</div>
    <h1>设置</h1>
    <p class="sub" style="margin-bottom:30px">播放与记录偏好，保存后立即生效。</p>
    <div v-if="loading" class="spinner" />
    <template v-else>
      <section class="setting-block glass">
        <h3>外观</h3>
        <p>界面主题，切换立即预览，点下方「保存设置」后持久化。播放页始终保持影院黑，不受主题影响。</p>
        <div class="seg">
          <button
            :class="{ on: form.theme === 'light' }" :aria-pressed="form.theme === 'light'"
            @click="chooseTheme('light')"
          >浅色<small>暖纸白底 · 墨色字 · 黄铜点缀（默认）</small></button>
          <button
            :class="{ on: form.theme === 'dark' }" :aria-pressed="form.theme === 'dark'"
            @click="chooseTheme('dark')"
          >深色<small>近黑影院风 · 低饱和黄铜</small></button>
        </div>
      </section>

      <section class="setting-block glass">
        <h3>弹幕</h3>
        <p>播放时从弹幕接口拉取并滚动显示。接口地址留空使用内置默认，也可填自定义地址。</p>
        <div class="setting-row">
          <div class="sr-info">
            <b>启用弹幕</b>
            <small>关闭后播放页不拉取、不显示弹幕</small>
          </div>
          <button
            class="switch" :class="{ on: form.danmu_enabled }" role="switch"
            :aria-checked="form.danmu_enabled" aria-label="启用弹幕"
            @click="form.danmu_enabled = !form.danmu_enabled"
          ><i /></button>
        </div>
        <div class="setting-row" :class="{ off: !form.danmu_enabled }">
          <div class="sr-info">
            <b>接口地址</b>
            <small>自定义弹幕 API 服务根地址，留空用内置默认</small>
          </div>
          <div class="field" style="flex:1;min-width:260px;max-width:480px;margin-bottom:0">
            <input
              v-model="form.danmu_api_url" :disabled="!form.danmu_enabled"
              placeholder="留空使用内置默认" autocomplete="off" spellcheck="false"
              aria-label="弹幕接口地址"
            />
          </div>
        </div>
        <div class="setting-row" :class="{ off: !form.danmu_enabled }">
          <div class="sr-info">
            <b>不透明度</b>
            <small>弹幕文字的可见程度</small>
          </div>
          <input
            v-model.number="form.danmu_opacity" type="range" min="0.2" max="1" step="0.05"
            :disabled="!form.danmu_enabled" aria-label="弹幕不透明度"
          />
          <span class="sr-val">{{ Math.round(form.danmu_opacity * 100) }}%</span>
        </div>
        <div class="setting-row" :class="{ off: !form.danmu_enabled }">
          <div class="sr-info">
            <b>字号</b>
            <small>弹幕文字大小（px）</small>
          </div>
          <input
            v-model.number="form.danmu_font_size" type="range" min="14" max="36" step="1"
            :disabled="!form.danmu_enabled" aria-label="弹幕字号"
          />
          <span class="sr-val">{{ form.danmu_font_size }} px</span>
        </div>
        <div class="setting-row" :class="{ off: !form.danmu_enabled }">
          <div class="sr-info">
            <b>速度</b>
            <small>滚动速度倍率，1 为默认</small>
          </div>
          <input
            v-model.number="form.danmu_speed" type="range" min="0.5" max="2" step="0.1"
            :disabled="!form.danmu_enabled" aria-label="弹幕速度"
          />
          <span class="sr-val">{{ Number(form.danmu_speed).toFixed(1) }}×</span>
        </div>
      </section>

<section class="setting-block glass">
        <h3>本地代理</h3>
        <p>Emby 接口、DuckLog、弹幕与播放流经代理；保存后即时生效不用重启。海报/背景图由 WebView 直接加载，不走代理。</p>
        <div class="setting-row">
          <div class="sr-info">
            <b>启用代理</b>
            <small>关闭则全部直连</small>
          </div>
          <button
            class="switch" :class="{ on: form.proxy_enabled }" role="switch"
            :aria-checked="form.proxy_enabled" aria-label="启用代理"
            @click="form.proxy_enabled = !form.proxy_enabled"
          ><i /></button>
        </div>
        <div class="setting-row" :class="{ off: !form.proxy_enabled }">
          <div class="sr-info">
            <b>代理地址</b>
            <small>http:// 或 socks5://，可带账号密码</small>
          </div>
          <div class="field" style="flex:1;min-width:260px;max-width:480px;margin-bottom:0">
            <input
              v-model="form.proxy_url" :disabled="!form.proxy_enabled" type="password"
              placeholder="http://127.0.0.1:7890 或 socks5://127.0.0.1:1080"
              autocomplete="off" spellcheck="false" aria-label="代理地址"
            />
          </div>
          <button class="btn ghost" :disabled="!form.proxy_enabled || proxyTesting" @click="testProxy">
            {{ proxyTesting ? '测试中…' : '测试连接' }}
          </button>
        </div>
        <p v-if="proxyTestResult" class="proxy-result">{{ proxyTestResult }}</p>
      </section>

      <section class="setting-block glass">
        <h3>Anime4K 默认档位</h3>
        <p>开始播放时默认应用的超分档位（详情页预选「自动」时生效）；播放中按 A 键可随时切换。动漫内容建议开启。</p>
        <div class="seg">
          <button
            v-for="o in ANIME4K_OPTIONS" :key="o.v"
            :class="{ on: form.anime4k_default === o.v }"
            :aria-pressed="form.anime4k_default === o.v"
            @click="form.anime4k_default = o.v"
          >{{ o.label }}<small>{{ o.desc }}</small></button>
        </div>
        <div style="display:flex;gap:12px;margin-top:14px;flex-wrap:wrap">
          <button class="btn capsule" :class="{ on: form.anime4k_restore }" :aria-pressed="form.anime4k_restore"
            @click="form.anime4k_restore = !form.anime4k_restore">
            Restore 线条修复：{{ form.anime4k_restore ? '开' : '关' }}
          </button>
          <button class="btn capsule" :class="{ on: form.anime4k_enhance }" :aria-pressed="form.anime4k_enhance"
            @click="form.anime4k_enhance = !form.anime4k_enhance">
            增强 Darken+Thin：{{ form.anime4k_enhance ? '开' : '关' }}
          </button>
        </div>
        <p>播放器内手动切换的档位与开关会被记住，下次自动沿用。</p>
      </section>

      <section class="setting-block glass">
        <h3>首页栏目</h3>
        <p>继续观看 / 收藏 / 我的栏目 / 最新入库 / 媒体库的顺序与显隐，在首页编辑模式里拖动编排。</p>
        <button class="btn capsule" @click="navigate('home', { editNonce: Date.now() })">✎ 编辑首页栏目</button>
      </section>

      <section class="setting-block glass">
        <h3>播放缓存</h3>
        <p>mpv 前向缓存大小，网络抖动时可适当调大。当前：<b style="color:var(--text)">{{ form.cache_mb }} MB</b></p>
        <div style="display:flex;align-items:center;gap:18px;max-width:560px">
          <span style="color:var(--faint);font-size:13px">0</span>
          <input v-model.number="form.cache_mb" type="range" min="0" max="2048" step="64" aria-label="播放缓存大小（MB）" />
          <span style="color:var(--faint);font-size:13px">2048 MB</span>
          <input
            v-model.number="form.cache_mb" type="number" min="0" max="8192" aria-label="播放缓存数值（MB）"
            style="width:110px;background:var(--bg-2);border:1px solid var(--border-strong);border-radius:10px;padding:9px 12px;outline:none"
          />
        </div>
      </section>

      <section class="setting-block glass">
        <h3>DuckLog 观看记录</h3>
        <p>登录后播放记录会同步到 DuckLog，点登录打开系统浏览器授权即可。</p>
        <div class="duck-status-row">
          <span v-if="form.ducklog_logged_in" style="display:inline-flex;align-items:center;gap:8px">
            <span class="dot" />已登录{{ form.ducklog_username ? `：${form.ducklog_username}` : '' }}
          </span>
          <span v-else style="color:var(--muted)">未登录</span>
          <button v-if="!form.ducklog_logged_in" class="btn capsule" :disabled="duckBusy" @click="duckLogin">
            {{ duckBusy ? '等待浏览器授权…' : '登录 DuckLog' }}
          </button>
          <button v-else class="btn capsule danger" :disabled="duckBusy" @click="duckLogout">登出</button>
        </div>
      </section>

      <section class="setting-block glass">
        <h3>截图保存目录</h3>
        <p>播放截图保存位置，留空用默认目录。</p>
        <div style="display:flex;align-items:center;gap:12px;flex-wrap:wrap">
          <input
            v-model="form.screenshot_dir" type="text" placeholder="默认目录" aria-label="截图保存目录"
            style="flex:1;min-width:260px;background:var(--bg-2);border:1px solid var(--border-strong);border-radius:10px;padding:9px 12px;outline:none"
          />
          <button class="btn capsule" @click="pickScreenshotDir">选择目录…</button>
          <button v-if="form.screenshot_dir" class="btn capsule" @click="form.screenshot_dir = ''">恢复默认</button>
        </div>
      </section>

      <section class="setting-block glass">
        <h3>软件更新</h3>
        <p>通过 GitHub Releases 检查新版，签名校验后下载安装并自动重启。</p>
        <div style="display:flex;align-items:center;gap:14px">
          <button class="btn capsule" :disabled="updateBusy" @click="checkUpdate">
            {{ updateBusy ? '处理中…' : '检查更新' }}
          </button>
          <span v-if="updateMsg" style="color:var(--muted);font-size:13px">{{ updateMsg }}</span>
        </div>
      </section>

      <button class="btn primary big glow" :disabled="saving" @click="save()">
        {{ saving ? '保存中…' : '保存设置' }}
      </button>
    </template>
  </div>
</template>
