<script setup>
import { ref, computed, watch, nextTick, onMounted, onBeforeUnmount } from 'vue'
import { store, navigate, activeServer, serverDisplayName, toast } from '../store.js'
import { api } from '../api/client.js'

// H 沉浸顶栏（0.5.0）：无侧栏。左 logo + 服务器切换下拉，中/左动态
// 分类横排（store.views 动态生成，横向滚动 + 溢出「更多」收纳），
// 右搜索 / 收藏 / 继续观看 / DuckLog 状态 / 设置。
const route = computed(() => store.route)
const server = computed(() => activeServer())
const settings = computed(() => store.settings)
const openMenu = ref('') // '' | 'server' | 'more'
const switchingId = ref(null)
const searchText = ref('')

const is = (name, params) =>
  route.value.name === name &&
  (!params || Object.entries(params).every(([k, v]) => route.value.params[k] === v))
const activeLibId = computed(() =>
  route.value.name === 'library' ? route.value.params.parentId : '')

// ---- 分类溢出测量：先全渲染量 DOM 实际宽度，再决定收纳几个 ----
// 放不下的进「更多」下拉；当前选中的分类若被收纳，换到最后一个
// 可见位，保证选中态永远可见。行本身仍可横向滚动兜底。
const navWrap = ref(null)
const navScroll = ref(null)
const visibleCount = ref(Infinity)
const MORE_W = 76
let measuring = false
async function measureOverflow() {
  if (measuring || !navWrap.value) return
  measuring = true
  try {
    visibleCount.value = Infinity
    await nextTick()
    const wrap = navWrap.value
    const scroll = navScroll.value
    if (!wrap || !scroll) return
    const items = [...scroll.querySelectorAll('[data-key]')]
    if (!items.length) return
    const gap = 4
    const widths = items.map((el) => el.offsetWidth + gap)
    const avail = wrap.clientWidth
    const total = widths.reduce((a, b) => a + b, 0)
    if (total <= avail) { moveBead(); return }
    let used = widths[0] + MORE_W // 首页 + 更多
    let n = 0
    for (const w of widths.slice(1)) {
      if (used + w > avail) break
      used += w
      n++
    }
    visibleCount.value = n
    moveBead()
  } finally {
    measuring = false
  }
}
const displayedViews = computed(() => {
  const views = store.views
  if (visibleCount.value >= views.length) return views
  const shown = views.slice(0, Math.max(visibleCount.value, 0))
  const active = views.find((v) => v.id === activeLibId.value)
  if (active && !shown.some((v) => v.id === active.id)) {
    if (shown.length) shown[shown.length - 1] = active
    else shown.push(active)
  }
  return shown
})
const overflowViews = computed(() =>
  store.views.filter((v) => !displayedViews.value.some((d) => d.id === v.id)))

let resizeObserver = null
watch(() => store.views, () => nextTick(measureOverflow), { deep: true })
onMounted(() => {
  measureOverflow()
  moveBead()
  if ('ResizeObserver' in window && navWrap.value) {
    resizeObserver = new ResizeObserver(() => { measureOverflow(); moveBead() })
    resizeObserver.observe(navWrap.value)
  }
  window.addEventListener('resize', measureOverflow)
  document.addEventListener('click', onDocClick)
  document.addEventListener('keydown', onEsc)
})
onBeforeUnmount(() => {
  resizeObserver?.disconnect()
  window.removeEventListener('resize', measureOverflow)
  document.removeEventListener('click', onDocClick)
  document.removeEventListener('keydown', onEsc)
})
function onDocClick(e) {
  if (openMenu.value && !e.target.closest('.topbar-menu-wrap')) openMenu.value = ''
}
function onEsc(e) {
  if (e.key === 'Escape') openMenu.value = ''
}
function toggleMenu(name) {
  openMenu.value = openMenu.value === name ? '' : name
}

function hostOf(address) {
  try { return new URL(address).host } catch { return address || '' }
}

// 切服整栏换分类：先清空旧 views/counts，homeEpoch++ 让 HomeView
// 重挂载并只发一次 getHome 填充新服务器分类，history 清空。
async function switchServer(srv) {
  openMenu.value = ''
  if (srv.active || switchingId.value) return
  switchingId.value = srv.id
  try {
    await api.setActiveServer(srv.id)
    store.servers = await api.listServers()
    store.serversLoaded = true
    store.views = []
    store.resumeCount = null
    store.favoritesCount = null
    store.homeEpoch++
    toast(`已切换到「${serverDisplayName(srv)}」`)
    store.history = []
    navigate('home', {}, { replace: true })
  } catch (e) {
    toast(e.message, 'error')
  } finally {
    switchingId.value = null
  }
}

function goResume() {
  navigate('home', { scrollTo: 'resume', nonce: Date.now() })
}
function submitSearch() {
  const q = searchText.value.trim()
  navigate('search', q ? { query: q } : {})
}
// ---- Bead 液态透镜：选中胶囊量测定位，CSS 过渡滑动+拉伸 ----
const bead = ref({ left: 0, width: 0, visible: false })
const activeKey = computed(() => {
  if (is('home')) return 'home'
  if (activeLibId.value) return `lib:${activeLibId.value}`
  return ''
})
async function moveBead() {
  await nextTick()
  const wrap = navScroll.value
  if (!wrap || !activeKey.value) { bead.value = { ...bead.value, visible: false }; return }
  const el = wrap.querySelector(`[data-key="${CSS.escape(activeKey.value)}"]`)
  if (!el) { bead.value = { ...bead.value, visible: false }; return }
  bead.value = { left: el.offsetLeft, width: el.offsetWidth, visible: true }
}
watch([activeKey, displayedViews], moveBead)
watch(visibleCount, moveBead)

// ---- Barchan/Lumen 昼夜开关：即时切换并持久化（与设置页同一字段）----
const themeBusy = ref(false)
async function toggleTheme() {
  const cur = store.settings
  if (!cur || themeBusy.value) return
  const next = cur.theme === 'dark' ? 'light' : 'dark'
  themeBusy.value = true
  store.settings = { ...cur, theme: next } // App watch 即时应用
  try {
    store.settings = await api.setSettings({ ...cur, theme: next })
  } catch (e) {
    store.settings = cur
    toast(e.message, 'error')
  } finally {
    themeBusy.value = false
  }
}

const duckInitial = computed(() =>
  (settings.value?.ducklog_username || 'D').slice(0, 1).toUpperCase())
</script>

<template>
  <header class="topbar">
    <button class="top-logo" title="壹Emby 首页" aria-label="壹Emby 首页" @click="navigate('home')">
      壹<em>Emby</em>
    </button>

    <!-- 服务器切换下拉：显示服务器自报名 -->
    <div class="topbar-menu-wrap server-switcher">
      <button
        class="server-pill" aria-haspopup="menu" :aria-expanded="openMenu === 'server'"
        :title="server ? `当前服务器：${serverDisplayName(server)}（${hostOf(server.address)}），点击切换` : '添加服务器'"
        @click.stop="toggleMenu('server')"
      >
        <span class="dot" :class="{ off: !server }" />
        <span class="server-pill-name">{{ server ? serverDisplayName(server) : '未连接服务器' }}</span>
        <span class="chev" :class="{ open: openMenu === 'server' }">▾</span>
      </button>
      <transition name="drop">
        <div v-if="openMenu === 'server'" class="server-menu" role="menu" aria-label="切换服务器">
          <button
            v-for="srv in store.servers" :key="srv.id" class="server-menu-item" role="menuitem"
            :disabled="switchingId === srv.id"
            @click="switchServer(srv)"
          >
            <span class="dot" :class="{ off: !srv.active }" />
            <span class="sm-info">
              <span class="sm-nm">{{ serverDisplayName(srv) }}</span>
              <span class="sm-ad">{{ hostOf(srv.address) }} · {{ srv.username }}</span>
            </span>
            <span v-if="srv.active" class="sm-check">✓</span>
            <span v-else-if="switchingId === srv.id" class="sm-check">…</span>
          </button>
          <p v-if="api.isMock" class="server-menu-note">演示模式（mock 数据）</p>
          <button class="server-menu-item manage" role="menuitem" @click="openMenu = ''; navigate('servers')">
            <span class="sm-info"><span class="sm-nm">管理服务器…</span></span>
          </button>
        </div>
      </transition>
    </div>

    <!-- 动态分类横排：严格按当前服务器 views 生成，绝不写死；
         key 绑定服务器 id，切服整栏重入 -->
    <nav ref="navWrap" class="topnav" aria-label="媒体库分类">
      <div :key="server?.id || 'none'" ref="navScroll" class="topnav-scroll">
        <span
          class="bead" aria-hidden="true"
          :style="{
            width: bead.width + 'px', opacity: bead.visible ? 1 : 0,
            transform: `translate(${bead.left}px, -50%)`,
          }"
        />
        <button
          class="topnav-item" data-key="home" :class="{ on: is('home') }"
          :aria-current="is('home') ? 'page' : undefined"
          @click="navigate('home')"
        >首页</button>
        <button
          v-for="(v, i) in displayedViews" :key="v.id"
          class="topnav-item view-item" :data-key="`lib:${v.id}`"
          :class="{ on: activeLibId === v.id }"
          :style="{ '--i': i }" :title="v.name"
          :aria-current="activeLibId === v.id ? 'page' : undefined"
          @click="navigate('library', { parentId: v.id, title: v.name })"
        >
          {{ v.name }}<span v-if="v.child_count != null" class="topnav-count">{{ v.child_count }}</span>
        </button>
        <div v-if="overflowViews.length" class="topbar-menu-wrap more-wrap">
          <button
            class="topnav-item more-btn" aria-haspopup="menu"
            :aria-expanded="openMenu === 'more'"
            :aria-label="`更多分类（${overflowViews.length} 个）`"
            @click.stop="toggleMenu('more')"
          >更多<span class="chev" :class="{ open: openMenu === 'more' }">▾</span></button>
          <transition name="drop">
            <div v-if="openMenu === 'more'" class="server-menu more-menu" role="menu" aria-label="更多分类">
              <button
                v-for="v in overflowViews" :key="v.id" class="server-menu-item" role="menuitem"
                :class="{ on: activeLibId === v.id }" :title="v.name"
                :aria-current="activeLibId === v.id ? 'page' : undefined"
                @click="openMenu = ''; navigate('library', { parentId: v.id, title: v.name })"
              >
                <span class="sm-info"><span class="sm-nm">{{ v.name }}</span></span>
                <span v-if="v.child_count != null" class="nav-count">{{ v.child_count }}</span>
                <span v-if="activeLibId === v.id" class="sm-check">✓</span>
              </button>
            </div>
          </transition>
        </div>
      </div>
    </nav>

    <div class="topbar-right">
      <form class="top-search" role="search" @submit.prevent="submitSearch">
        <span class="ico" aria-hidden="true">⌕</span>
        <input
          v-model="searchText" type="text" placeholder="搜索片名、演员…"
          aria-label="搜索片名、演员"
        />
      </form>
      <button
        class="top-action" :class="{ on: is('favorites') }"
        :aria-current="is('favorites') ? 'page' : undefined"
        @click="navigate('favorites')"
      >收藏<span v-if="store.favoritesCount != null" class="topnav-count">{{ store.favoritesCount }}</span></button>
      <button class="top-action" @click="goResume">
        继续观看<span v-if="store.resumeCount != null" class="topnav-count">{{ store.resumeCount }}</span>
      </button>
      <button
        class="top-duck" @click="navigate('settings')"
        :title="settings?.ducklog_logged_in
          ? `DuckLog 已登录（${settings.ducklog_username || ''}），同步中`
          : 'DuckLog 未登录，点击登录同步观看记录'"
        :aria-label="settings?.ducklog_logged_in ? 'DuckLog 已登录，打开设置' : 'DuckLog 未登录，打开设置登录'"
      >
        <span class="duck-avatar" :class="{ off: !settings?.ducklog_logged_in }">{{ duckInitial }}</span>
        <span class="top-duck-txt">{{ settings?.ducklog_logged_in ? 'DuckLog 同步中' : 'DuckLog 未登录' }}</span>
      </button>
      <button
        class="theme-toggle" :disabled="themeBusy || !settings"
        :title="settings?.theme === 'dark' ? '切换到浅色' : '切换到深色'"
        :aria-label="settings?.theme === 'dark' ? '切换到浅色主题' : '切换到深色主题'"
        :aria-pressed="settings?.theme === 'dark'"
        @click="toggleTheme"
      ><span class="tt-knob" aria-hidden="true" /></button>
      <button
        class="top-action icon" title="设置" aria-label="设置"
        :class="{ on: is('settings') }"
        :aria-current="is('settings') ? 'page' : undefined"
        @click="navigate('settings')"
      >⚙</button>
    </div>
  </header>
</template>
