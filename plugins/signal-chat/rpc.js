// SPDX-License-Identifier: AGPL-3.0-only
/**
 * `signal-cli jsonRpc` as a child process: one JSON object per line each way. It restarts with
 * backoff when it exits. Its output is never logged: it holds numbers and message text.
 */
import { spawn as nodeSpawn } from 'node:child_process'
import { createInterface } from 'node:readline'

const FIRST_DELAY = 1000
const LAST_DELAY = 60_000
// shortcut: oldest messages are dropped past this; raise it if the hub ever stops polling for long.
const MAX_QUEUE = 200
const NOT_RUNNING = 'Signal is not connected.'

function createQueue() {
  const items = []
  const waiters = new Set()
  return {
    push(item) {
      items.push(item)
      if (items.length > MAX_QUEUE) items.shift()
      for (const wake of waiters) wake()
    },
    /** Everything queued, at once if there is any, else after at most `waitMs`. */
    async take(waitMs, signal) {
      if (items.length === 0 && waitMs > 0 && !signal?.aborted) {
        await new Promise((resolve) => {
          const done = () => {
            clearTimeout(timer)
            waiters.delete(done)
            signal?.removeEventListener('abort', done)
            resolve()
          }
          const timer = setTimeout(done, waitMs)
          waiters.add(done)
          signal?.addEventListener('abort', done)
        })
      }
      // a cancelled poll leaves the messages for the next one
      return signal?.aborted ? [] : items.splice(0)
    },
  }
}

/**
 * `read(envelope)` turns a received envelope into a `ChatIn` or null. `spawn`, `later` and `now`
 * are for tests.
 */
export function createRpc({ command, args = [], env, account, read, log, onState, spawn = nodeSpawn, later = setTimeout, now = Date.now, timeoutMs = 60_000 }) {
  const queue = createQueue()
  const pending = new Map()
  let child
  let timer
  let stopped = true
  let delay = FIRST_DELAY
  let nextId = 0
  let order = Promise.resolve()

  function onLine(line) {
    let said
    try {
      said = JSON.parse(line)
    } catch {
      return
    }
    if (said.method === 'receive') {
      const envelope = said.params?.envelope
      if (!envelope) return
      // chained so a slow attachment cannot let a later message overtake it
      order = order
        .then(async () => {
          const item = await read(envelope)
          if (item) queue.push(item)
        })
        .catch(() => log?.warn('could not read a message'))
      return
    }
    const waiting = pending.get(said.id)
    if (!waiting) return
    pending.delete(said.id)
    clearTimeout(waiting.timer)
    if (said.error) waiting.reject(new Error(`Signal refused: ${said.error.message}`))
    else waiting.resolve(said.result)
  }

  function run() {
    const started = now()
    const mine = spawn(command, args, { env, stdio: ['pipe', 'pipe', 'pipe'], windowsHide: true })
    child = mine
    createInterface({ input: mine.stdout }).on('line', onLine)
    mine.stderr.resume()
    mine.stdin.on('error', () => {})
    // 'close' follows 'error' too, so it is the one place a death is handled
    mine.on('error', () => {})
    mine.on('close', () => {
      if (child !== mine) return
      child = undefined
      for (const waiting of pending.values()) {
        clearTimeout(waiting.timer)
        waiting.reject(new Error(NOT_RUNNING))
      }
      pending.clear()
      if (stopped) return
      // one that ran for a minute was healthy, so start the backoff over
      if (now() - started > LAST_DELAY) delay = FIRST_DELAY
      log?.warn(`signal-cli stopped; starting it again in ${delay / 1000} s`)
      onState?.(false)
      timer = later(() => {
        run()
        onState?.(true)
      }, delay)
      delay = Math.min(delay * 2, LAST_DELAY)
    })
  }

  function request(method, params) {
    if (!child) return Promise.reject(new Error(NOT_RUNNING))
    const id = String(++nextId)
    return new Promise((resolve, reject) => {
      const expire = setTimeout(() => {
        pending.delete(id)
        reject(new Error('Signal did not answer in time.'))
      }, timeoutMs)
      pending.set(id, { resolve, reject, timer: expire })
      child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id, method, params })}\n`)
    })
  }

  return {
    queue,
    start() {
      if (!stopped) return
      stopped = false
      delay = FIRST_DELAY
      run()
    },
    /** Resolves once the process is gone, so its files can be deleted. */
    stop() {
      stopped = true
      clearTimeout(timer)
      if (!child) return Promise.resolve()
      const mine = child
      return new Promise((resolve) => {
        mine.once('close', () => resolve())
        mine.kill()
      })
    },
    /** To the owner's own account and nowhere else: there is no recipient to pass. */
    send: ({ message, attachments = [], voice = false }) =>
      request('send', {
        recipient: [account],
        message,
        ...(attachments.length > 0 && { attachments }),
        ...(voice && { voiceNote: true }),
      }),
  }
}
