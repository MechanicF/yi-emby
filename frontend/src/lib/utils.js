import { clsx } from 'clsx'
import { twMerge } from 'tailwind-merge'

// shadcn-vue 标准 cn()：clsx 合并条件类 + tailwind-merge 消冲突
export function cn(...inputs) {
  return twMerge(clsx(inputs))
}
