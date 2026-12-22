<script setup>
import { ref, computed, watch, nextTick, onMounted, onBeforeUnmount } from 'vue'
import { store, navigate, activeServer, serverDisplayName, toast } from '../store.js'
import { api } from '../api/client.js'
import WindowControls from './WindowControls.vue'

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
  navigate('continue')
}
function submitSearch() {
  const q = searchText.value.trim()
  navigate('search', q ? { query: q } : {})
}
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
  <header class="topbar" data-tauri-drag-region>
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

    <!-- C 分类单独页：顶栏只留四入口，分类去媒体库页卡片网格 -->
    <nav class="topnav-pills" aria-label="主导航" data-tauri-drag-region>
      <button class="top-pill" :class="{ on: is('home') }"
        :aria-current="is('home') ? 'page' : undefined" @click="navigate('home')">首页</button>
      <button class="top-pill" :class="{ on: is('categories') || is('library') }"
        :aria-current="is('categories') ? 'page' : undefined" @click="navigate('categories')">媒体库</button>
      <button class="top-pill" :class="{ on: is('favorites') }"
        :aria-current="is('favorites') ? 'page' : undefined" @click="navigate('favorites')">
        收藏<span v-if="store.favoritesCount != null" class="topnav-count">{{ store.favoritesCount }}</span>
      </button>
      <button class="top-pill" :class="{ on: is('continue') }" :aria-current="is('continue') ? 'page' : undefined" @click="goResume">
        继续观看<span v-if="store.resumeCount != null" class="topnav-count">{{ store.resumeCount }}</span>
      </button>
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
    <WindowControls />
  </header>
</template>
