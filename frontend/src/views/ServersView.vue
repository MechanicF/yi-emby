<script setup>
import { vListAnimate } from '../utils/autoAnimate.js'
import { ref, computed, onMounted } from 'vue'
import { api } from '../api/client.js'
import { useAppStore } from '../stores/app.js'
import { toast } from '../utils/toast.js'
import { serverDisplayName } from '../utils/serverName.js'
const store = useAppStore()
const navigate = store.navigate
import { resetAccent } from '../utils/color.js'

const form = ref({ name: '', address: '', username: '', password: '' })
const adding = ref(false)
const busyId = ref(null)
const confirmRemoveId = ref(null)
const renamingId = ref(null)
const renameText = ref('')
const isWelcome = computed(() => store.serversLoaded && store.servers.length === 0)

async function refresh() {
  store.servers = await api.listServers()
  store.serversLoaded = true
}

async function add() {
  const { name, address, username, password } = form.value
  if (!address.trim() || !username.trim()) { toast('请填写服务器地址和用户名', 'error'); return }
  // 地址自动补齐：无协议时局域网补 http、公网补 https（与后端 normalize 一致）
  let addr = address.trim().replace(/\/+$/, '')
  if (!/^https?:\/\//i.test(addr)) {
    const host = addr.split(/[/:]/)[0]
    const lan = /^(localhost|127\.|192\.168\.|10\.|172\.(1[6-9]|2\d|3[01])\.)/.test(host) || host.endsWith('.local') || !host.includes('.')
    addr = (lan ? 'http://' : 'https://') + addr
  }
  adding.value = true
  try {
    const srv = await api.addServer({
      // 留空必须传空：后端据此用 ServerName，地址绝不能冒充自定义名
      name: name.trim(),
      address: addr,
      username: username.trim(),
      password,
    })
    form.value = { name: '', address: '', username: '', password: '' }
    await refresh()
    // First server (or none active): make it active and go home.
    if (!store.servers.some((s) => s.active)) {
      await api.setActiveServer(srv.id)
      await refresh()
    }
    toast(`已添加服务器「${serverDisplayName(srv)}」`)
    if (store.servers.find((s) => s.id === srv.id)?.active) {
      store.invalidateServerScoped({ bumpEpoch: true, clearHistory: true, clearCounts: false })
      navigate('home', {}, { replace: true })
    }
  } catch (e) {
    toast(e.message, 'error')
  } finally {
    adding.value = false
  }
}

async function activate(srv) {
  if (srv.active) return
  busyId.value = srv.id
  try {
    await api.setActiveServer(srv.id)
    await refresh()
    // HomeView 重挂载后只发一次 getHome
    store.invalidateServerScoped({ bumpEpoch: true, clearHistory: true })
    toast(`已切换到「${serverDisplayName(srv)}」`)
    navigate('home', {}, { replace: true })
  } catch (e) {
    toast(e.message, 'error')
  } finally {
    busyId.value = null
  }
}

async function remove(srv) {
  if (confirmRemoveId.value !== srv.id) { confirmRemoveId.value = srv.id; return }
  busyId.value = srv.id
  try {
    await api.removeServer(srv.id)
    confirmRemoveId.value = null
    await refresh()
    store.invalidateServerScoped({ bumpEpoch: true, clearCounts: false })
    toast(`已删除「${serverDisplayName(srv)}」`)
  } catch (e) {
    toast(e.message, 'error')
  } finally {
    busyId.value = null
  }
}

function startRename(srv) {
  renamingId.value = srv.id
  renameText.value = srv.custom_name || ''
}
async function saveRename(srv) {
  busyId.value = srv.id
  try {
    const updated = await api.renameServer(srv.id, renameText.value.trim())
    store.servers = store.servers.map((s) => (s.id === srv.id ? { ...s, ...updated } : s))
    renamingId.value = null
    toast(`显示名已改为「${serverDisplayName(updated)}」`)
  } catch (e) {
    toast(e.message, 'error')
  } finally {
    busyId.value = null
  }
}

onMounted(async () => {
  resetAccent()
  if (!store.serversLoaded) {
    try { await refresh() } catch (e) { toast(e.message, 'error') }
  }
})
</script>

<template>
  <div class="page">
    <template v-if="isWelcome">
      <div class="welcome">
        <img class="logo-mark" src="../assets/logo.png" alt="壹Emby" />
        <h1>欢迎使用 壹Emby</h1>
        <p>纯粹的 Emby 桌面播放器：高清直播放、Anime4K 画质增强、DuckLog 观看记录。添加你自己的 Emby 服务器即可开始，账号密码只用于登录验证，不会保存密码。</p>
      </div>
      <div class="card glass" style="max-width:520px;margin: 0 auto">
        <h3 style="margin-bottom:16px">添加服务器</h3>
        <form @submit.prevent="add">
          <div class="field"><label>名称（可选，不填自动用服务器名）</label><input v-model="form.name" placeholder="例如：家里 NAS" /></div>
          <div class="field"><label>服务器地址</label><input v-model="form.address" placeholder="http://192.168.1.10:8096" /></div>
          <div class="field"><label>用户名</label><input v-model="form.username" autocomplete="username" /></div>
          <div class="field"><label>密码</label><input v-model="form.password" type="password" autocomplete="current-password" /></div>
          <button class="btn primary" style="width:100%;justify-content:center;padding:8px" :disabled="adding">
            {{ adding ? '正在验证登录…' : '添加并连接' }}
          </button>
        </form>
      </div>
    </template>

    <template v-else>
      <div class="kicker">— 服务器</div>
      <h1>服务器</h1>
      <p class="sub" style="margin-bottom:24px">管理你的 Emby 服务器，当前使用的服务器会标记为「使用中」。每个服务器有自己的媒体库分类，切换后顶栏分类整栏跟着换。</p>
      <div class="two-col">
        <div v-list-animate>
          <div
            v-for="(srv, i) in store.servers" :key="srv.id"
            class="server-row glass" :class="{ active: srv.active }" :style="{ '--i': i }"
          >
            <span class="dot" :class="{ off: !srv.active }" />
            <div class="info">
              <div class="nm" :title="serverDisplayName(srv)">{{ serverDisplayName(srv) }}<span v-if="srv.active" class="tag">使用中</span></div>
              <div class="ad" :title="`${srv.username} · ${srv.address}`">
                {{ srv.username }} · {{ srv.address }}
                <template v-if="srv.server_name && srv.server_name !== serverDisplayName(srv)"> · 服务器名 {{ srv.server_name }}</template>
              </div>
            </div>
            <template v-if="renamingId === srv.id">
              <input
                v-model="renameText" class="rename-input" maxlength="64"
                placeholder="留空用服务器名" aria-label="服务器显示名"
                @keydown.enter.prevent="saveRename(srv)" @keydown.esc="renamingId = null"
              />
              <button class="btn small capsule" :disabled="busyId === srv.id" @click="saveRename(srv)">保存</button>
              <button class="btn small capsule" :disabled="busyId === srv.id" @click="renamingId = null">取消</button>
            </template>
            <button v-else class="btn small capsule" :disabled="busyId === srv.id" @click="startRename(srv)">改名</button>
            <button v-if="!srv.active" class="btn small capsule" :disabled="busyId === srv.id" @click="activate(srv)">切换</button>
            <button
              class="btn small capsule danger" :disabled="busyId === srv.id"
              @click="remove(srv)" @blur="confirmRemoveId = null"
            >{{ confirmRemoveId === srv.id ? '确认删除？' : '删除' }}</button>
          </div>
          <p v-if="api.isMock" style="color:var(--faint);font-size:13px;margin-top: 16px">
            演示模式：以上为 mock 服务器，添加/切换/删除均可在浏览器里试。
          </p>
        </div>

        <div class="card glass">
          <h3 style="margin-bottom:16px">添加服务器</h3>
          <form @submit.prevent="add">
            <div class="field"><label>名称（可选，不填自动用服务器名）</label><input v-model="form.name" placeholder="例如：家里 NAS" /></div>
            <div class="field">
              <label>服务器地址</label>
              <input v-model="form.address" placeholder="http://192.168.1.10:8096" />
              <span class="hint">Emby 默认端口 8096（HTTP）/ 8920（HTTPS）</span>
            </div>
            <div class="field"><label>用户名</label><input v-model="form.username" autocomplete="username" /></div>
            <div class="field">
              <label>密码</label>
              <input v-model="form.password" type="password" autocomplete="current-password" />
              <span class="hint">仅用于登录验证，密码不落盘保存</span>
            </div>
            <button class="btn primary" style="width:100%;justify-content:center;padding:8px" :disabled="adding">
              {{ adding ? '正在验证登录…' : '添加服务器' }}
            </button>
          </form>
        </div>
      </div>
    </template>
  </div>
</template>
