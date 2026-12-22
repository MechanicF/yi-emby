// zod 校验 IPC 边界（0.6.3 DS 轮子建议）：脏包显式降级，不让
// 前端状态被错形状数据带崩（返回空白/弹幕 0 条类无头 bug）。
import { z } from 'zod'

export const DanmuCommentSchema = z.object({
  time_sec: z.number().finite().nonnegative(),
  text: z.string().min(1),
  color: z.number().optional().default(0xffffff),
  mode: z.number().optional().default(1),
})
export const DanmuCommentsSchema = z.array(DanmuCommentSchema).catch([])
export const DanmuCandidateSchema = z.object({
  episode_id: z.union([z.number(), z.string()]),
  anime_title: z.string().optional().default(''),
  episode_title: z.string().optional().default(''),
  score: z.number().optional().default(0),
  reason: z.string().optional().default(''),
})
export const DanmuCandidatesSchema = z.array(DanmuCandidateSchema).catch([])

export const PlayerStateSchema = z.object({
  position_sec: z.number().finite().nonnegative().catch(0),
  duration_sec: z.number().finite().nonnegative().catch(0),
  paused: z.boolean().catch(false),
  buffering: z.boolean().catch(false),
}).passthrough()

export function parseDanmuComments(raw) {
  const r = DanmuCommentsSchema.safeParse(raw)
  return r.success ? r.data : []
}
export function parseDanmuCandidates(raw) {
  const r = DanmuCandidatesSchema.safeParse(raw)
  return r.success ? r.data : []
}
export function parsePlayerState(raw) {
  const r = PlayerStateSchema.safeParse(raw ?? {})
  return r.success ? r.data : { position_sec: 0, duration_sec: 0, paused: false, buffering: false }
}
