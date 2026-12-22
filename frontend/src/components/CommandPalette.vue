<script setup>
// 命令面板（shadcn-vue Command：cmdk-vue + Reka Dialog），Ctrl/Cmd+K 唤出。
// 导航 / 切服 / 主题 / 聚合搜索直达；播放页不拦截（播放快捷键优先）。
import { ref, computed, onMounted, onBeforeUnmount } from 'vue'
import {
  DialogRoot, DialogPortal, DialogOverlay, DialogContent, DialogTitle, DialogDescription,
} from 'reka-ui'
import {
  CommandRoot, CommandInput, CommandList, CommandItem, CommandGroup, CommandEmpty,
} from 'cmdk-vue'
import { Search, Home, LayoutGrid, Heart, History, Server, Settings, SunMoon, Check } from '@lucide/vue'
import { store, navigate, toast, serverDisplayName } from '../store.js'
import { api } from '../api/client.js'

const open = ref(false)
const query = ref('')

const NAV = [
  { key: 'home', label: '首页', icon: Home },
  { key: 'categories', label: '媒体库', icon: LayoutGrid },
  { key: 'favorites', label: '收藏', icon: Heart },
  { key: 'continue', label: '继续观看', icon: History },
  { key: 'servers', label: '服务器管理', icon: Server },
  { key: 'settings', label: '设置', icon: Settings },
]
const searchItem = computed(() => query.value.trim())

function close() { open.value = false; query.value = '' }
function go(name) { close(); navigate(name) }
function doSearch() {
  const q = searchItem.value
  if (!q) return
  close(); navigate('search', { query: q })
}

async function switchServer(srv) {
  close()
  if (srv.active) return
  try {
    await api.setActiveServer(srv.id)
    store.servers = await api.listServers()
    store.serversLoaded = true
    store.views = []; store.resumeCount = null; store.favoritesCount = null
    store.homeEpoch++; store.history = []
    toast(`已切换到「${serverDisplayName(srv)}」`)
    navigate('home', {}, { replace: true })
  } catch (e) { toast(e.message, 'error') }
}

async function toggleTheme() {
  const cur = store.settings
  close()
  if (!cur) return
  const next = cur.theme === 'dark' ? 'light' : 'dark'
  store.settings = { ...cur, theme: next }
  try { store.settings = await api.setSettings({ ...cur, theme: next }) }
  catch (e) { store.settings = cur; toast(e.message, 'error') }
}

function onKey(e) {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
    if (store.route?.name === 'player') return
    e.preventDefault()
    open.value = !open.value
    if (!open.value) query.value = ''
  }
}
onMounted(() => {
  document.addEventListener('keydown', onKey)
  // Mock QA 深链 #command 打开面板截图
  if (api.isMock && location.hash === '#command') open.value = true
})
onBeforeUnmount(() => document.removeEventListener('keydown', onKey))

const itemCls = 'relative flex cursor-pointer items-center gap-2.5 rounded-md px-2.5 py-2 text-sm outline-none select-none data-[selected=true]:bg-accent data-[selected=true]:text-accent-foreground [&_svg]:size-4 [&_svg]:shrink-0 [&_svg]:opacity-70'
</script>

<template>
  <DialogRoot :open="open" @update:open="(v) => { open = v; if (!v) query = '' }">
    <DialogPortal>
      <DialogOverlay class="ui-fade-anim fixed inset-0 z-[190] bg-black/45 backdrop-blur-[2px]" />
      <DialogContent
        class="ui-pop-anim fixed top-[16%] left-1/2 z-[191] w-[min(560px,92vw)] -translate-x-1/2 overflow-hidden rounded-xl border border-border bg-popover text-popover-foreground shadow-2xl"
        aria-label="命令面板"
      >
        <DialogTitle class="sr-only">命令面板</DialogTitle>
        <DialogDescription class="sr-only">输入关键词跳转页面、切换服务器或搜索片名</DialogDescription>
        <CommandRoot class="flex flex-col" label="命令面板">
          <div class="flex items-center gap-2.5 border-b border-border px-3.5">
            <Search class="size-4 shrink-0 opacity-60" />
            <CommandInput
              v-model="query" placeholder="跳转页面、切换服务器，或输入片名搜索…"
              class="h-12 min-w-0 flex-1 bg-transparent text-[15px] outline-none placeholder:text-muted-foreground"
            />
            <kbd class="shrink-0 rounded border border-border bg-secondary px-1.5 py-0.5 text-[11px] text-muted-foreground">Esc</kbd>
          </div>
          <CommandList class="max-h-[46vh] overflow-y-auto p-1.5">
            <CommandEmpty class="py-6 text-center text-sm text-muted-foreground">
              没有匹配的命令{{ searchItem ? '，回车可直接搜索片名' : '' }}
            </CommandEmpty>
            <CommandGroup v-if="searchItem" heading="搜索" class="[&_[cmdk-group-heading]]:px-2.5 [&_[cmdk-group-heading]]:py-1.5 [&_[cmdk-group-heading]]:text-xs [&_[cmdk-group-heading]]:text-muted-foreground">
              <CommandItem :value="`搜索 ${searchItem}`" :class="itemCls" @select="doSearch">
                <Search /><span class="truncate">在所有服务器搜索「{{ searchItem }}」</span>
              </CommandItem>
            </CommandGroup>
            <CommandGroup heading="导航" class="[&_[cmdk-group-heading]]:px-2.5 [&_[cmdk-group-heading]]:py-1.5 [&_[cmdk-group-heading]]:text-xs [&_[cmdk-group-heading]]:text-muted-foreground">
              <CommandItem
                v-for="n in NAV" :key="n.key" :value="n.label" :class="itemCls"
                @select="go(n.key)"
              >
                <component :is="n.icon" /><span>{{ n.label }}</span>
              </CommandItem>
              <CommandItem value="切换深色浅色主题" :class="itemCls" @select="toggleTheme">
                <SunMoon /><span>切换{{ store.settings?.theme === 'dark' ? '浅色' : '深色' }}主题</span>
              </CommandItem>
            </CommandGroup>
            <CommandGroup
              v-if="store.servers.length" heading="切换服务器"
              class="[&_[cmdk-group-heading]]:px-2.5 [&_[cmdk-group-heading]]:py-1.5 [&_[cmdk-group-heading]]:text-xs [&_[cmdk-group-heading]]:text-muted-foreground"
            >
              <CommandItem
                v-for="srv in store.servers" :key="srv.id"
                :value="`服务器 ${serverDisplayName(srv)}`" :class="itemCls"
                @select="switchServer(srv)"
              >
                <Server />
                <span class="min-w-0 flex-1 truncate">{{ serverDisplayName(srv) }}</span>
                <Check v-if="srv.active" />
              </CommandItem>
            </CommandGroup>
          </CommandList>
        </CommandRoot>
      </DialogContent>
    </DialogPortal>
  </DialogRoot>
</template>
