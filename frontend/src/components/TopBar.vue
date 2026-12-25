<script setup>
import { ref, computed } from 'vue'
import { useAppStore } from '../stores/app.js'
import { toast } from '../utils/toast.js'
import { serverDisplayName } from '../utils/serverName.js'
const store = useAppStore()
const navigate = store.navigate
const activeServer = () => store.activeServer
import { api } from '../api/client.js'
import WindowControls from './WindowControls.vue'
import UiDropdownMenu from './ui/DropdownMenu.vue'
import logoUrl from '../assets/logo.png'

// H 沉浸顶栏（0.5.0）：无侧栏。左 logo + 服务器切换下拉，中/左动态
// 分类横排（store.views 动态生成，横向滚动 + 溢出「更多」收纳），
// 右搜索 / 收藏 / 继续观看 / DuckLog 状态 / 设置。
const route = computed(() => store.route)
const server = computed(() => activeServer())
const settings = computed(() => store.settings)
const switchingId = ref(null)
const searchText = ref('')

const is = (name, params) =>
  route.value.name === name &&
  (!params || Object.entries(params).every(([k, v]) => route.value.params[k] === v))


function hostOf(address) {
  try { return new URL(address).hostname } catch { return '' }
}

// 切服整栏换分类：先清空旧 views/counts，homeEpoch++ 让 HomeView
// 重挂载并只发一次 getHome 填充新服务器分类，history 清空。
async function switchServer(srv) {
  if (srv.active || switchingId.value) return
  switchingId.value = srv.id
  try {
    await api.setActiveServer(srv.id)
    store.servers = await api.listServers()
    store.serversLoaded = true
    store.invalidateServerScoped({ bumpEpoch: true, clearHistory: true })
    toast(`已切换到「${serverDisplayName(srv)}」`)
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
const duckInitial = computed(() =>
  (settings.value?.ducklog_username || 'D').slice(0, 1).toUpperCase())

// 服务器切换菜单（shadcn-vue DropdownMenu / Reka，键盘与焦点管理内置）
const serverMenuItems = computed(() => [
  ...store.servers.map((srv) => ({
    key: `srv-${srv.id}`, srv,
    label: serverDisplayName(srv),
    desc: `${hostOf(srv.address)} · ${srv.username}`,
    checked: !!srv.active,
    badge: switchingId.value === srv.id ? '…' : '',
    disabled: switchingId.value === srv.id,
  })),
  ...(api.isMock ? [{ key: 'mock-note', label: '演示模式', disabled: true }] : []),
  { key: 'sep', separator: true },
  { key: 'manage', label: '管理服务器…' },
])
function onServerMenuSelect(it) {
  if (it.key === 'manage') navigate('servers')
  else if (it.srv) switchServer(it.srv)
}
</script>

<template>
  <header class="topbar" data-tauri-drag-region>
    <button class="top-logo" title="壹Emby 首页" aria-label="壹Emby 首页" @click="navigate('home')">
      <img class="top-logo-img" :src="logoUrl" alt="" />壹<em>Emby</em><span v-if="api.appVersion" class="top-version">v{{ api.appVersion }}</span>
    </button>

    <!-- 服务器切换下拉：shadcn-vue DropdownMenu -->
    <UiDropdownMenu :items="serverMenuItems" label="切换服务器" @select="onServerMenuSelect">
      <template #trigger>
        <button
          class="server-pill"
          :title="server ? `当前服务器：${serverDisplayName(server)}（${hostOf(server.address)}），点击切换` : '添加服务器'"
        >
          <span class="dot" :class="{ off: !server }" />
          <span class="server-pill-name">{{ server ? serverDisplayName(server) : '未连接服务器' }}</span>
          <span class="chev">▾</span>
        </button>
      </template>
    </UiDropdownMenu>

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
        class="top-action icon" title="设置" aria-label="设置"
        :class="{ on: is('settings') }"
        :aria-current="is('settings') ? 'page' : undefined"
        @click="navigate('settings')"
      >⚙</button>
    </div>
    <WindowControls />
  </header>
</template>
