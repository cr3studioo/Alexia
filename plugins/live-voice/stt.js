// SPDX-License-Identifier: AGPL-3.0-only
import { spawn as nodeSpawn } from 'node:child_process'
import { readdir } from 'node:fs/promises'
import { createServer } from 'node:net'
import { dirname, join } from 'node:path'
import { wavBytes } from './wav.js'

const PROGRAM = process.platform === 'win32' ? 'whisper-server.exe' : 'whisper-server'
const READY_MS = 180_000
const RESTART_MS = 60_000

/** whisper.cpp's `verbose_json` names the language in full; the wire wants ISO 639-1. */
const CODES = {
  english: 'en', czech: 'cs', slovak: 'sk', german: 'de', polish: 'pl', spanish: 'es', french: 'fr',
  russian: 'ru', ukrainian: 'uk', italian: 'it', portuguese: 'pt', dutch: 'nl', hungarian: 'hu',
  slovenian: 'sl', croatian: 'hr', serbian: 'sr', bulgarian: 'bg', romanian: 'ro', swedish: 'sv',
  danish: 'da', norwegian: 'no', finnish: 'fi', turkish: 'tr', greek: 'el', japanese: 'ja',
  chinese: 'zh', korean: 'ko', arabic: 'ar', hindi: 'hi',
}
const isoOf = (name) => {
  const text = String(name ?? '').trim().toLowerCase()
  return /^[a-z]{2}$/.test(text) ? text : (CODES[text] ?? 'en')
}

const freePort = () =>
  new Promise((resolve, reject) => {
    const probe = createServer()
    probe.once('error', reject)
    probe.listen(0, '127.0.0.1', () => {
      const { port } = probe.address()
      probe.close(() => resolve(port))
    })
  })

/** The `whisper-server` inside an unpacked release, wherever the zip put it. */
async function findProgram(dir) {
  const queue = [dir]
  while (queue.length > 0) {
    const here = queue.shift()
    for (const entry of await readdir(here, { withFileTypes: true }).catch(() => [])) {
      if (entry.isFile() && entry.name === PROGRAM) return join(here, entry.name)
      if (entry.isDirectory()) queue.push(join(here, entry.name))
    }
  }
  throw new Error('Speech recognition isn’t installed on this PC yet.')
}

/**
 * Whisper as a program that stays running: `whisper-server` (cuBLAS build) on 127.0.0.1 on a
 * free port, with the chosen model and the language left to it (`-l auto`). While a game holds
 * the GPU (`gpu(false)`) the CPU build with `ggml-base.bin` answers instead. A server that died
 * is started again at most once a minute, and CPU answers meanwhile.
 *
 * The options after `log` are seams for tests; nothing else is configurable.
 */
export function createStt(paths, { model = 'large-v3-turbo', log, spawn = nodeSpawn, now = Date.now, find = findProgram, readyMs = READY_MS, retryMs = RESTART_MS } = {}) {
  let allowed = true
  let stopped = false
  const servers = { gpu: undefined, cpu: undefined }
  const pending = { gpu: undefined, cpu: undefined }
  let lastGpuTry

  function dead(server) {
    if (!server.alive) return
    server.alive = false
    if (servers[server.kind] === server) servers[server.kind] = undefined
    if (!stopped) log?.warn?.(`the ${server.kind} speech recogniser stopped`)
  }

  function kill(kind) {
    const server = servers[kind]
    servers[kind] = undefined
    if (!server) return
    server.alive = false
    try {
      server.child.kill()
    } catch {
      // already gone
    }
  }

  async function waitReady(server) {
    // Wall clock, not `now`: that one is a test's to move.
    const give = Date.now() + readyMs
    while (server.alive && Date.now() < give) {
      try {
        await fetch(`http://127.0.0.1:${server.port}/`, { signal: AbortSignal.timeout(2000) })
        return
      } catch {
        await new Promise((resolve) => setTimeout(resolve, 100))
      }
    }
    throw new Error(`the ${server.kind} speech recogniser did not start`)
  }

  async function launch(kind) {
    const gpu = kind === 'gpu'
    const program = await find(paths.path(gpu ? 'whisper-cuda' : 'whisper-cpu'))
    const modelFile = paths.path(gpu ? `stt-${model}` : 'stt-base')
    const port = await freePort()
    const child = spawn(program, ['-m', modelFile, '--host', '127.0.0.1', '--port', String(port), '-l', 'auto'], {
      cwd: dirname(program),
      windowsHide: true,
      stdio: 'ignore',
    })
    const server = { kind, port, child, alive: true }
    child.once('error', () => dead(server))
    child.once('exit', () => dead(server))
    try {
      await waitReady(server)
    } catch (error) {
      server.alive = false
      try {
        child.kill()
      } catch {
        // already gone
      }
      throw error
    }
    if (stopped || (gpu && !allowed)) {
      server.alive = false
      child.kill()
      throw new Error('the speech recogniser was stopped while it started')
    }
    servers[kind] = server
    if (gpu) kill('cpu')
    return server
  }

  function launchOnce(kind) {
    pending[kind] ??= launch(kind).finally(() => {
      pending[kind] = undefined
    })
    return pending[kind]
  }

  async function pick() {
    if (allowed) {
      if (servers.gpu?.alive) return servers.gpu
      const due = pending.gpu || lastGpuTry === undefined || now() - lastGpuTry >= retryMs
      if (due) {
        if (!pending.gpu) lastGpuTry = now()
        try {
          return await launchOnce('gpu')
        } catch (error) {
          log?.warn?.(`the GPU speech recogniser did not start: ${error.message}`)
        }
      }
    }
    return servers.cpu?.alive ? servers.cpu : launchOnce('cpu')
  }

  async function post(server, pcm) {
    const form = new FormData()
    form.append('file', new Blob([wavBytes(pcm, 16000)], { type: 'audio/wav' }), 'speech.wav')
    form.append('response_format', 'verbose_json')
    form.append('temperature', '0')
    const response = await fetch(`http://127.0.0.1:${server.port}/inference`, { method: 'POST', body: form, signal: AbortSignal.timeout(60_000) })
    if (!response.ok) throw new Error(`the speech recogniser answered ${response.status}`)
    return response.json()
  }

  return {
    /** Starts what `gpu` allows, and waits for it. Never throws: a later `transcribe` says why. */
    async start() {
      stopped = false
      await pick().catch((error) => log?.warn?.(error.message))
    },
    stop() {
      stopped = true
      kill('gpu')
      kill('cpu')
    },
    /** Which build would answer now: 'gpu', 'cpu', or undefined when none is running. */
    running() {
      return servers.gpu?.alive ? 'gpu' : servers.cpu?.alive ? 'cpu' : undefined
    },
    gpu(on) {
      allowed = on === true
      if (!allowed) kill('gpu')
      else lastGpuTry = undefined
    },
    async transcribe(pcm) {
      const server = await pick()
      let body
      try {
        body = await post(server, pcm)
      } catch (error) {
        // A server that cannot be reached has died; one that answered badly is left alone.
        if (error instanceof TypeError || error.name === 'TimeoutError') dead(server)
        throw error
      }
      return { text: String(body.text ?? '').trim(), lang: isoOf(body.language ?? body.detected_language) }
    },
  }
}
