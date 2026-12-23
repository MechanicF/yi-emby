import { createPinia } from 'pinia'

// 全应用唯一 Pinia 实例：main.js 挂载，stores/* 共用。
// 单独成文件避免 store 定义与 main.js 互相 import 成环。
export const pinia = createPinia()
