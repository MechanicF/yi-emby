'use strict'

// Rust sidecar client: one child process, JSON Lines over stdin/stdout.
//
//   main -> sidecar   {"id":1,"cmd":"get_home","args":{}}
//   sidecar -> main   {"id":1,"ok":true,"result":{...}}
//                     {"id":1,"ok":false,"error":"message"}
//   sidecar -> main   {"event":"player-state","payload":{...}}   (unsolicited)
//
// One JSON object per line, UTF-8, '\n' terminated. The sidecar must keep
// stdout exclusively for this protocol (log to stderr) and should exit when
// stdin reaches EOF, which is how stop() asks it to shut down.

const { spawn } = require('node:child_process')
const fs = require('node:fs')
const readline = require('node:readline')
const { EventEmitter } = require('node:events')

class SidecarClient extends EventEmitter {
  /**
   * @param {object} opts
   * @param {string} opts.command  Absolute path to yiemby-sidecar.exe
   * @param {string[]} [opts.args]
   * @param {string} [opts.cwd]
   * @param {NodeJS.ProcessEnv} [opts.env]  Extra env merged over process.env
   * @param {number} [opts.timeoutMs]  Per-invoke timeout; 0 = wait forever
   *   (default: play / ducklog_login / install_update may legitimately take
   *   minutes, so no timeout unless YIEMBY_SIDECAR_TIMEOUT_MS is set).
   */
  constructor({ command, args = [], cwd, env = {}, timeoutMs = 0 }) {
    super()
    this.command = command
    this.args = args
    this.cwd = cwd
    this.env = env
    this.timeoutMs = timeoutMs
    this.child = null
    this.nextId = 1
    this.pending = new Map() // id -> { resolve, reject, timer, cmd }
    this.stderrTail = []
    this.stopping = false
  }

  get running() {
    return !!this.child && this.child.exitCode === null && !this.child.killed
  }

  get pid() {
    return this.child ? this.child.pid : null
  }

  /** Spawn the sidecar if it is not already running. Throws if missing. */
  start() {
    if (this.running) return this.child
    if (!fs.existsSync(this.command)) {
      throw new Error(
        `sidecar not found: ${this.command} ` +
          '(build the Rust sidecar and copy it there, or set YIEMBY_SIDECAR_PATH)'
      )
    }
    this.stopping = false
    const child = spawn(this.command, this.args, {
      cwd: this.cwd,
      env: { ...process.env, ...this.env },
      stdio: ['pipe', 'pipe', 'pipe'],
      windowsHide: true,
    })
    this.child = child
    this.stderrTail = []

    const rl = readline.createInterface({ input: child.stdout, crlfDelay: Infinity })
    rl.on('line', (line) => this.#onLine(line))

    child.stderr.setEncoding('utf8')
    child.stderr.on('data', (chunk) => {
      for (const line of chunk.split(/\r?\n/)) {
        if (!line) continue
        this.stderrTail.push(line)
        if (this.stderrTail.length > 50) this.stderrTail.shift()
        console.error(`[sidecar] ${line}`)
      }
    })

    child.stdin.on('error', (err) => {
      // EPIPE etc. after the child died; pending invokes are rejected on exit.
      if (err.code !== 'EPIPE') console.error('[sidecar] stdin error:', err.message)
    })

    child.on('error', (err) => {
      console.error('[sidecar] spawn error:', err.message)
      this.#failAll(new Error(`sidecar failed to start (${this.command}): ${err.message}`))
      if (this.child === child) this.child = null
    })

    child.on('exit', (code, signal) => {
      const wasStopping = this.stopping
      if (this.child === child) this.child = null
      const tail = this.stderrTail.length ? `; last stderr: ${this.stderrTail.at(-1)}` : ''
      this.#failAll(
        new Error(`sidecar exited (code=${code}, signal=${signal})${tail}`)
      )
      this.emit('exit', { code, signal, expected: wasStopping })
    })

    console.log(`[sidecar] started pid=${child.pid} cmd=${this.command}`)
    this.emit('started', { pid: child.pid, path: this.command })
    return child
  }

  #onLine(line) {
    const text = line.trim()
    if (!text) return
    let msg
    try {
      msg = JSON.parse(text)
    } catch {
      console.error('[sidecar] non-JSON stdout line ignored:', text.slice(0, 200))
      return
    }
    if (typeof msg.event === 'string') {
      this.emit('event', msg.event, msg.payload ?? null)
      return
    }
    if (msg.id === undefined || msg.id === null) {
      console.error('[sidecar] message without id/event ignored:', text.slice(0, 200))
      return
    }
    const entry = this.pending.get(msg.id)
    if (!entry) {
      console.error(`[sidecar] response for unknown id=${msg.id} ignored`)
      return
    }
    this.pending.delete(msg.id)
    if (entry.timer) clearTimeout(entry.timer)
    if (msg.ok) {
      entry.resolve(msg.result ?? null)
    } else {
      const detail =
        typeof msg.error === 'string'
          ? msg.error
          : msg.error?.message || JSON.stringify(msg.error ?? 'unknown error')
      entry.reject(new Error(detail))
    }
  }

  #failAll(err) {
    for (const entry of this.pending.values()) {
      if (entry.timer) clearTimeout(entry.timer)
      entry.reject(err)
    }
    this.pending.clear()
  }

  /**
   * Forward one command to the sidecar; resolves with `result`, rejects
   * with an Error carrying the sidecar's `error` string. Lazily (re)starts
   * the process, so a crashed sidecar recovers on the next invoke.
   */
  invoke(cmd, args = {}) {
    if (typeof cmd !== 'string' || !cmd) {
      return Promise.reject(new Error('invoke: cmd must be a non-empty string'))
    }
    let child
    try {
      child = this.start()
    } catch (err) {
      return Promise.reject(err)
    }
    const id = this.nextId++
    const line = JSON.stringify({ id, cmd, args: args ?? {} }) + '\n'
    return new Promise((resolve, reject) => {
      let timer = null
      if (this.timeoutMs > 0) {
        timer = setTimeout(() => {
          this.pending.delete(id)
          reject(new Error(`sidecar invoke timed out after ${this.timeoutMs}ms: ${cmd}`))
        }, this.timeoutMs)
        timer.unref?.()
      }
      this.pending.set(id, { resolve, reject, timer, cmd })
      child.stdin.write(line, 'utf8', (err) => {
        if (!err) return
        const entry = this.pending.get(id)
        if (entry) {
          this.pending.delete(id)
          if (entry.timer) clearTimeout(entry.timer)
          entry.reject(new Error(`sidecar stdin write failed (${cmd}): ${err.message}`))
        }
      })
    })
  }

  /**
   * Graceful stop: close stdin (sidecar should exit on EOF), then kill
   * after `graceMs`. Safe to call when not running.
   */
  stop(graceMs = 1500) {
    const child = this.child
    if (!child || child.exitCode !== null) {
      this.child = null
      return Promise.resolve()
    }
    this.stopping = true
    return new Promise((resolve) => {
      let done = false
      const finish = () => {
        if (!done) {
          done = true
          resolve()
        }
      }
      child.once('exit', finish)
      try {
        child.stdin.end()
      } catch {
        /* already closed */
      }
      setTimeout(() => {
        if (child.exitCode === null) {
          console.error('[sidecar] did not exit on stdin EOF, killing')
          child.kill()
        }
        // Resolve anyway shortly after kill so app quit never hangs.
        setTimeout(finish, 500).unref?.()
      }, graceMs).unref?.()
    })
  }
}

module.exports = { SidecarClient }
