<script setup>
import { ref, computed, watch, nextTick, onMounted, onBeforeUnmount } from 'vue'
import { store, navigate, activeServer, serverDisplayName, toast } from '../store.js'
import { api } from '../api/client.js'

const route = computed(() => store.route)
const server = computed(() => activeServer())
const settings = computed(() => store.settings)
const switcherOpen = ref(false)
// 侧栏折叠（56px 图标栏）；仅 UI 偏好，localStorage 不存任何服务器数据
const collapsed = ref(localStorage.getItem('yiemby-sidebar-collapsed') === '1')
function toggleCollapsed() {
  collapsed.value = !collapsed.value
  try { localStorage.setItem('yiemby-sidebar-collapsed', collapsed.value ? '1' : '0') } catch { /* noop */ }
}
const switchingId = ref(null)
const navEl = ref(null)
const indicator = ref({ top: 0, height: 0, visible: false })

const is = (name, params) =>
  route.value.name === name &&
  (!params || Object.entries(params).every(([k, v]) => route.value.params[k] === v))

const activeKey = computed(() => {
  if (is('home')) return 'home'
  if (is('favorites')) return 'favorites'
  if (is('search')) return 'search'
  if (is('servers')) return 'servers'
  if (is('settings')) return 'settings'
  if (route.value.name === 'library') return `lib:${route.value.params.parentId}`
  return ''
})

// 选中胶囊滑动指示：量测当前项位置，indicator 以 transform 滑过去。
async function moveIndicator() {
  await nextTick()
  const nav = navEl.value
  if (!nav) return
  const el = nav.querySelector(`[data-key="${CSS.escape(activeKey.value)}"]`)
  if (!el) { indicator.value = { ...indicator.value, visible: false }; return }
  indicator.value = { top: el.offsetTop, height: el.offsetHeight, visible: true }
}
watch([activeKey, () => store.views.length, () => store.servers.length], moveIndicator)
onMounted(() => {
  moveIndicator()
  window.addEventListener('resize', moveIndicator)
  document.addEventListener('click', onDocClick)
})
onBeforeUnmount(() => {
  window.removeEventListener('resize', moveIndicator)
  document.removeEventListener('click', onDocClick)
})

function onDocClick(e) {
  if (switcherOpen.value && !e.target.closest('.server-switcher')) switcherOpen.value = false
}

function hostOf(address) {
  try { return new URL(address).host } catch { return address || '' }
}

async function switchServer(srv) {
  switcherOpen.value = false
  if (srv.active || switchingId.value) return
  switchingId.value = srv.id
  try {
    await api.setActiveServer(srv.id)
    store.servers = await api.listServers()
    store.serversLoaded = true
    // 整栏换分类：先清空旧 views，homeEpoch++ 让 HomeView 重挂载并
    // 只发一次 getHome 填充新服务器的 views（不在此双发请求）。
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

const viewIcon = (v) => {
  if (v.is_anime) return '✦'
  switch (v.collection_type) {
    case 'movies': return '▦'
    case 'tvshows': return '▤'
    case 'music': return '♪'
    case 'boxsets': return '❏'
    case 'books': return '▥'
    case 'photos': return '▧'
    default: return '▦'
  }
}

const duckInitial = computed(() =>
  (settings.value?.ducklog_username || 'D').slice(0, 1).toUpperCase())
</script>

<template>
  <aside class="sidebar" :class="{ collapsed }">
    <div class="logo">
      <div class="logo-mark" aria-hidden="true">壹</div>
      <div class="logo-txt"><b>壹Emby</b><span>PLAYER</span></div>
      <button
        class="collapse-btn" :title="collapsed ? '展开侧栏' : '折叠侧栏'"
        :aria-label="collapsed ? '展开侧栏' : '折叠侧栏'" :aria-expanded="!collapsed"
        @click="toggleCollapsed"
      >{{ collapsed ? '›' : '‹' }}</button>
    </div>

    <!-- 服务器切换器：显示服务器自报名，点击下拉切换 -->
    <div class="server-switcher">
      <button
        class="server-card" aria-haspopup="menu" :aria-expanded="switcherOpen"
        :title="server ? `当前服务器：${serverDisplayName(server)}，点击切换` : '添加服务器'"
        @click.stop="switcherOpen = !switcherOpen"
      >
        <span class="nm"><span class="dot" />{{ server ? serverDisplayName(server) : '未连接服务器' }}</span>
        <span class="ad">
          <template v-if="server">{{ hostOf(server.address) }} · {{ server.username }}</template>
          <template v-else>点击添加你的 Emby 服务器</template>
          <span class="chev" :class="{ open: switcherOpen }">▾</span>
        </span>
        <span v-if="api.isMock" class="ad mock-tag">演示模式（mock 数据）</span>
      </button>
      <transition name="drop">
        <div v-if="switcherOpen" class="server-menu">
          <button
            v-for="srv in store.servers" :key="srv.id" class="server-menu-item"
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
          <button class="server-menu-item manage" @click="switcherOpen = false; navigate('servers')">
            <span class="sm-info"><span class="sm-nm">管理服务器…</span></span>
          </button>
        </div>
      </transition>
    </div>

    <nav ref="navEl" class="nav">
      <span
        class="nav-indicator" :class="{ visible: indicator.visible }"
        :style="{ transform: `translateY(${indicator.top}px)`, height: indicator.height + 'px' }"
      />
      <button class="nav-item" data-key="home" title="首页" :aria-label="'首页'"
        :aria-current="activeKey === 'home' ? 'page' : undefined" :class="{ on: activeKey === 'home' }" @click="navigate('home')">
        <span class="ico">⌂</span><span class="nav-txt">首页</span>
      </button>
      <button class="nav-item" data-key="favorites" title="收藏" :aria-label="'收藏'"
        :aria-current="activeKey === 'favorites' ? 'page' : undefined" :class="{ on: activeKey === 'favorites' }" @click="navigate('favorites')">
        <span class="ico">♥</span><span class="nav-txt">收藏</span>
        <span v-if="store.favoritesCount != null" class="nav-count">{{ store.favoritesCount }}</span>
      </button>
      <button class="nav-item" data-key="resume" title="继续观看" aria-label="继续观看" @click="goResume">
        <span class="ico">◷</span><span class="nav-txt">继续观看</span>
        <span v-if="store.resumeCount != null" class="nav-count">{{ store.resumeCount }}</span>
      </button>
      <button class="nav-item" data-key="search" title="搜索" :aria-label="'搜索'"
        :aria-current="activeKey === 'search' ? 'page' : undefined" :class="{ on: activeKey === 'search' }" @click="navigate('search')">
        <span class="ico">⌕</span><span class="nav-txt">搜索</span>
      </button>

      <!-- 媒体库：严格按当前服务器 views 动态生成，绝不写死；
           key 绑定服务器 id，切服时整栏方向转场重入 -->
      <template v-if="store.views.length">
        <div class="nav-label">媒体库</div>
        <div :key="server?.id || 'none'" class="nav-views">
          <button
            v-for="(v, i) in store.views" :key="v.id"
            class="nav-item view-item" :data-key="`lib:${v.id}`" :title="v.name" :aria-label="v.name"
            :aria-current="activeKey === `lib:${v.id}` ? 'page' : undefined"
            :class="{ on: activeKey === `lib:${v.id}` }" :style="{ '--i': i }"
            @click="navigate('library', { parentId: v.id, title: v.name })"
          >
            <span class="ico">{{ viewIcon(v) }}</span><span class="nav-txt">{{ v.name }}</span>
            <span v-if="v.child_count != null" class="nav-count">{{ v.child_count }}</span>
          </button>
        </div>
      </template>

      <div class="spacer" />
      <button class="nav-item" data-key="servers" title="服务器" :aria-label="'服务器'"
        :aria-current="activeKey === 'servers' ? 'page' : undefined" :class="{ on: activeKey === 'servers' }" @click="navigate('servers')">
        <span class="ico">▤</span><span class="nav-txt">服务器</span>
      </button>
      <button class="nav-item" data-key="settings" title="设置" :aria-label="'设置'"
        :aria-current="activeKey === 'settings' ? 'page' : undefined" :class="{ on: activeKey === 'settings' }" @click="navigate('settings')">
        <span class="ico">⚙</span><span class="nav-txt">设置</span>
      </button>
    </nav>

    <!-- 底部 DuckLog 状态 -->
    <button class="duck-card" @click="navigate('settings')" title="DuckLog 设置" aria-label="DuckLog 设置">
      <span class="duck-avatar" :class="{ off: !settings?.ducklog_logged_in }">{{ duckInitial }}</span>
      <span class="duck-info">
        <span class="duck-nm">{{ settings?.ducklog_logged_in ? (settings.ducklog_username || 'DuckLog') : 'DuckLog 未登录' }}</span>
        <span class="duck-sub">{{ settings?.ducklog_logged_in ? 'DuckLog 已登录 · 同步中' : '点击登录同步观看记录' }}</span>
      </span>
    </button>
  </aside>
</template>
