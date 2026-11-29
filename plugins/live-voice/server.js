// SPDX-License-Identifier: AGPL-3.0-only
import { randomBytes } from 'node:crypto'
import { createServer } from 'node:net'
import { pcmFromBase64 } from './wav.js'

const MAX_LINE = 1024 * 1024
const HELLO_MS = 10_000
const SRC = /^[a-z0-9:-]{1,40}$/

/** The `voice.session` answer, text and structured the same. */
export function sessionResult({ port, token }) {
  const body = { port, token }
  return { content: [{ type: 'text', text: JSON.stringify(body) }], structuredContent: body }
}

/**
 * The engine's end of the wire (capabilities.md, *P6: voice*): newline-delimited JSON over a
 * loopback socket. Resolves once it is listening.
 *
 * **No line is logged**: they carry sound and what people said. Only the fact that one could not
 * be read is.
 *
 * `send` is on the result because the modules need it before there is a server to ask.
 * ponytail: one connection at a time; a second hub connecting is refused, not queued.
 */
export async function startServer({ hear, speak, speaker, log, wake = 'hey alexia' }) {
  let current = randomBytes(16).toString('hex')
  let used = false
  /** @type {import('node:net').Socket | undefined} */
  let live
  const sockets = new Set()

  /** One door out. `partial` is the only line that may be lost: the `heard` after it says it all. */
  function send(object) {
    const socket = live
    if (!socket || socket.destroyed || !socket.writable) return
    if (object.t === 'partial' && socket.writableLength > MAX_LINE) return
    socket.write(`${JSON.stringify(object)}\n`)
  }

  function dispatch(line) {
    switch (line.t) {
      case 'open':
        if (SRC.test(line.src)) hear.open(line.src, line.mode === 'captions' ? 'captions' : 'converse')
        break
      case 'audio':
        if (SRC.test(line.src) && typeof line.pcm === 'string') hear.audio(line.src, pcmFromBase64(line.pcm))
        break
      case 'close':
        if (SRC.test(line.src)) hear.close(line.src)
        break
      case 'playing':
        if (SRC.test(line.src)) hear.playing(line.src, line.on === true)
        break
      case 'follow':
        if (SRC.test(line.src) && Number.isFinite(line.ms)) hear.follow(line.src, line.ms)
        break
      case 'say':
        if (typeof line.id === 'string' && typeof line.text === 'string') speak.say(line)
        break
      case 'hush':
        speak.hush(typeof line.id === 'string' ? line.id : undefined)
        break
      case 'gpu':
        hear.gpu(line.allowed === true)
        break
      default:
        // An unknown line is ignored, so a newer hub can say more than this engine knows.
        break
    }
  }

  function onConnection(socket) {
    sockets.add(socket)
    let greeted = false
    let chunks = []
    let held = 0
    let skipping = false
    const hello = setTimeout(() => socket.destroy(), HELLO_MS)
    hello.unref()
    socket.on('error', () => socket.destroy())
    socket.on('close', () => {
      clearTimeout(hello)
      sockets.delete(socket)
      if (live === socket) live = undefined
    })

    function onLine(text) {
      let line
      try {
        line = JSON.parse(text)
      } catch {
        log.warn('a line from the hub could not be read and was dropped')
        if (!greeted) socket.destroy()
        return
      }
      if (line === null || typeof line !== 'object' || typeof line.t !== 'string') {
        if (!greeted) socket.destroy()
        return
      }
      if (!greeted) {
        if (line.t !== 'hello' || line.token !== current || used || live) return void socket.destroy()
        greeted = true
        used = true
        live = socket
        clearTimeout(hello)
        send({ t: 'ready', wake, langs: hear.langs(), enrolled: speaker.enrolled() })
        return
      }
      try {
        dispatch(line)
      } catch {
        log.warn('a line from the hub could not be handled')
      }
    }

    socket.on('data', (data) => {
      let rest = data
      while (rest.length > 0 && !socket.destroyed) {
        const end = rest.indexOf(10)
        if (end === -1) {
          held += rest.length
          if (held > MAX_LINE) {
            // Too long to be a line: forget what we hold and skip to the next newline.
            chunks = []
            held = 0
            if (!skipping) log.warn('a line from the hub was over 1 MiB and was dropped')
            skipping = true
          } else if (!skipping) chunks.push(rest)
          return
        }
        const tail = rest.subarray(0, end)
        rest = rest.subarray(end + 1)
        if (skipping) {
          skipping = false
        } else if (held + tail.length > MAX_LINE) {
          log.warn('a line from the hub was over 1 MiB and was dropped')
        } else {
          const text = Buffer.concat([...chunks, tail]).toString('utf8').trim()
          if (text !== '') onLine(text)
        }
        chunks = []
        held = 0
      }
    })
  }

  const server = createServer(onConnection)
  await new Promise((resolve, reject) => {
    server.once('error', reject)
    server.listen(0, '127.0.0.1', resolve)
  })

  return {
    port: server.address().port,
    send,
    /** A new one-time token; whoever held the old one is cut off. */
    token() {
      current = randomBytes(16).toString('hex')
      used = false
      live?.destroy()
      live = undefined
      return current
    },
    close() {
      for (const socket of sockets) socket.destroy()
      return new Promise((resolve) => server.close(() => resolve()))
    },
  }
}
