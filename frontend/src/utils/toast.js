// Toast = shadcn-vue Sonner（vue-sonner）；同文案去重合并计数（×N），
// id 固定为 kind+文案，重复调用更新同一条并重置计时。
// 错误文案净化：剥 IPC/英文前缀，用户只看中文（原始错误只进日志）。
import { toast as sonnerToast } from 'vue-sonner'
const toastCounts = new Map()
const cleanToastMessage = (message) => String(message || '')
  .replace(/^Error invoking remote method '[^']+':\s*/i, '')
  .replace(/^(?:\[?IPC\]?|invoke)\s*[:：-]\s*/i, '')
export function toast(message, kind = 'info') {
  message = cleanToastMessage(message)
  const id = `${kind}:${message}`
  const now = Date.now()
  const prev = toastCounts.get(id)
  const count = prev && now - prev.at < 4000 ? prev.count + 1 : 1
  toastCounts.set(id, { count, at: now })
  const text = count > 1 ? `${message} ×${count}` : message
  const opts = {
    id, duration: 3800,
    onDismiss: () => toastCounts.delete(id),
    onAutoClose: () => toastCounts.delete(id),
  }
  if (kind === 'error') sonnerToast.error(text, opts)
  else sonnerToast.success(text, opts)
}
