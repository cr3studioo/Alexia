// SPDX-License-Identifier: AGPL-3.0-only
import { Worker } from 'node:worker_threads'
import { parse } from 'mathjs'

/**
 * Exact maths for the tutor: no model call, no I/O. The work runs in one long-lived worker
 * (maths-worker.js), so an expression that runs too long or grows too big only costs the worker.
 */

const TIME_LIMIT_MS = 5000
const HEAP_MB = 256

export class MathsError extends Error {}

/** For LaTeX only: parsing, never evaluating. */
export function tex(value) {
  try {
    return parse(value).toTex()
  } catch {
    return value
  }
}

let current

function start() {
  const worker = new Worker(new URL('./maths-worker.js', import.meta.url), { resourceLimits: { maxOldGenerationSizeMb: HEAP_MB } })
  const started = { worker, ready: false }
  // A crash is reported to the request waiting for it; unheard, it would end the process.
  worker.on('error', () => {})
  worker.on('exit', () => {
    if (current === started) current = undefined
  })
  return started
}

/** One request. The time limit starts once the worker has loaded mathjs. */
function ask(op, args) {
  current ??= start()
  const running = current
  const { worker } = running
  return new Promise((resolve, reject) => {
    let timer
    let crash
    const done = () => {
      clearTimeout(timer)
      worker.off('message', onMessage).off('error', onError).off('exit', onExit)
      // An idle worker must not keep the process alive.
      worker.unref()
    }
    const stop = (why) => {
      done()
      if (current === running) current = undefined
      worker.terminate()
      reject(new MathsError(why))
    }
    const send = () => {
      timer = setTimeout(() => stop('That took too long to work out, so I stopped.'), TIME_LIMIT_MS)
      worker.postMessage({ op, args })
    }
    const onMessage = (reply) => {
      if (reply === 'ready') {
        running.ready = true
        return send()
      }
      done()
      if ('result' in reply) resolve(reply.result)
      else reject(reply.maths ? new MathsError(reply.error) : new Error(reply.error))
    }
    const onError = (error) => {
      crash = error
    }
    const onExit = () =>
      stop(
        crash?.code === 'ERR_WORKER_OUT_OF_MEMORY'
          ? 'That was too big to work out, so I stopped.'
          : 'That took too long to work out, so I stopped.',
      )
    worker.ref()
    worker.on('message', onMessage).on('error', onError).on('exit', onExit)
    if (running.ready) send()
  })
}

// One at a time, so a request's time limit never counts another's work.
let queue = Promise.resolve()

function run(op, ...args) {
  const result = queue.then(() => ask(op, args))
  queue = result.catch(() => {})
  return result
}

export const calc = (expr) => run('calc', expr)
export const simplify = (expr) => run('simplify', expr)
export const derivative = (expr, variable) => run('derivative', expr, variable)
export const solve = (equation, variable) => run('solve', equation, variable)
