// AutoAnimate（@formkit/auto-animate，MIT）列表动效封装（0.6.8，Simon 明确要）。
// 红线：只挂列表容器（收藏/继续观看/搜索/分类/服务器），不用在播放页、
// 不用在虚拟网格容器内（行回收与 FLIP 测量冲突）、不用在拖拽排序容器。
// reduced-motion 全关（系统偏好 + 设置开关双门），时长 220ms 感知区间。
import autoAnimate from '@formkit/auto-animate'
import { watch } from 'vue'
import { useAppStore } from '../stores/app.js'
import { pinia } from '../stores/pinia.js'
// 模块级不能直接 useAppStore()（import 求值时 pinia 尚未挂载），懒取
const store = () => useAppStore(pinia)
import { prefersReducedMotion } from './color.js'

const enabled = () =>
  store().settings?.list_animation !== false && !prefersReducedMotion()

export const vListAnimate = {
  mounted(el) {
    const controller = autoAnimate(el, { duration: 220, easing: 'ease-out' })
    el.__listAnimate = controller
    if (!enabled()) controller.disable()
    // 设置后到/开关切换时即时启停，不等列表重渲染
    el.__listAnimateStop = watch(
      () => store().settings?.list_animation,
      () => { if (enabled()) controller.enable(); else controller.disable() },
    )
    const mq = window.matchMedia?.('(prefers-reduced-motion: reduce)')
    el.__listAnimateMq = () => { if (enabled()) controller.enable(); else controller.disable() }
    mq?.addEventListener?.('change', el.__listAnimateMq)
    el.__listAnimateMqObj = mq
  },
  unmounted(el) {
    el.__listAnimateStop?.()
    el.__listAnimateMqObj?.removeEventListener?.('change', el.__listAnimateMq)
    el.__listAnimate?.destroy?.()
    el.__listAnimate = null
  },
}
