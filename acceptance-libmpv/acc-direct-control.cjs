// 控制直达验收（0.7.4-beta.1）：假 libmpv 注入 TexturePlayer，
// 断言连点不丢、seek_by 换算绝对、旧代守卫、失败抛中文错误。
const assert = require('node:assert')
const { TexturePlayer } = require('../electron/src/texture-player')

function makePlayer() {
  const calls = []
  const tp = new TexturePlayer({
    getWindow: () => null, resourcesDir: '', log: () => {},
    sendEvent: () => {}, invokeSidecar: async () => null, sharedTexture: null,
  })
  tp.generation = 7
  tp.stopped = false
  tp.player = {
    property: (n, v) => calls.push(['set', n, v]),
    command: (...a) => calls.push(['cmd', ...a]),
    getRawProperty: (n, fmt) => (n === 'time-pos' ? (fmt === 'node' ? 100 : '100') : ''),
  }
  return { tp, calls }
}

const { tp, calls } = makePlayer()
// 连点暂停/恢复交替不丢不乱序
for (const c of ['pause', 'resume', 'pause', 'resume']) tp.directControl(c, null, 7)
assert.deepStrictEqual(calls.map((c) => c[2]), ['yes', 'no', 'yes', 'no'])
assert.strictEqual(tp.lastProps.pause, false)
// seek_by 换算绝对并回对账有效命令
assert.deepStrictEqual(tp.directControl('seek_by', 10, 7), { cmd: 'seek_to', value: 110 })
assert.deepStrictEqual(tp.directControl('seek_by', -200, 7), { cmd: 'seek_to', value: 0 })
assert.deepStrictEqual(tp.directControl('seek_to', 42.5, 7), { cmd: 'seek_to', value: 42.5 })
// 音量/倍速钳制
assert.deepStrictEqual(tp.directControl('volume', 130, 7), { cmd: 'volume', value: 100 })
assert.deepStrictEqual(tp.directControl('speed', 9, 7), { cmd: 'speed', value: 4 })
// 旧代守卫：切集后旧命令不执行
const before = calls.length
assert.throws(() => tp.directControl('pause', null, 6), /已过期/)
assert.strictEqual(calls.length, before)
// 未运行/坏值抛中文错误（调用方回退原路径+提示）
tp.stopped = true
assert.throws(() => tp.directControl('pause', null, 7), /未运行/)
tp.stopped = false
assert.throws(() => tp.directControl('seek_to', 'x', 7), /秒数/)
assert.throws(() => tp.directControl('audio_track', 1, 7), /不支持直达/)
// libmpv 执行失败抛错不静默
tp.player.property = () => { throw new Error('boom') }
assert.throws(() => tp.directControl('pause', null, 7), /执行失败/)

console.log('acc-direct-control PASS')
