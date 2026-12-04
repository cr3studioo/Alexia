// SPDX-License-Identifier: AGPL-3.0-only
import { randomBytes } from 'node:crypto'
import { rm } from 'node:fs/promises'
import { join } from 'node:path'
import { log } from '@alexia/sdk'
import { canSendTo, mediaOf, toChatIn } from './self.js'

/**
 * The linked-device connection: the Baileys socket, the queue `chat.poll` drains, and the one
 * place anything is written to WhatsApp, which checks `canSendTo` first.
 *
 * Never logs message text, numbers, jids or the pairing code, and never logs a Baileys error
 * object, which can carry any of them.
 */

export const NOT_LINKED = 'Not linked'
export const REFUSAL = 'I only write in your own WhatsApp chat.'
export const MOST_BYTES = 10 * 1024 * 1024
/** A message older than this when it reaches us is not answered. Well inside the 7 days `seen` keeps. */
const MOST_AGE_MS = 24 * 60 * 60 * 1000
const MOST_QUEUED = 100
// Baileys' DisconnectReason, written out so nothing has to load Baileys to read them.
const LOGGED_OUT = 401
const RESTART_REQUIRED = 515

/** A sentence that is safe to hand back to the caller. */
export class Refused extends Error {}

const quiet = () => {}
// Baileys' default logger writes to stdout, which is the plugin's wire.
const silent = { level: 'silent', child: () => silent, trace: quiet, debug: quiet, info: quiet, warn: quiet, error: quiet, fatal: quiet }

const linked = (creds) => Boolean(creds?.registered || creds?.account)
const masked = (jid) => `+•••${String(jid ?? '').split(/[:@]/)[0].slice(-3)}`

/**
 * @param {object} deps
 * @param {() => Promise<string>} deps.ownDir the plugin's own folder
 * @param {{ has(id: string): Promise<boolean>, add(id: string): Promise<void> }} deps.seen
 * @param {(text: string) => Promise<void>} deps.status
 */
export function createLink({ ownDir, seen, status, load = () => import('baileys'), retryMs = 1000, pairingMs = 30_000 }) {
  let sock
  let baileys
  let open = false
  let timer
  let generation = 0
  let attempts = 0
  let pairing
  let inbound = Promise.resolve()
  const queue = []
  const waiters = new Set()
  /** Recent messages by id, for quoting a reply. */
  const recent = new Map()

  const authDir = async () => join(await ownDir(), 'auth')
  const wipe = async () => rm(await authDir(), { recursive: true, force: true })
  const say = (text) => status(text).catch(() => log.warn('could not show the state'))
  const backoff = () => Math.min(60_000, retryMs * 2 ** attempts++)

  function drop() {
    generation += 1
    clearTimeout(timer)
    const old = sock
    sock = undefined
    open = false
    try {
      old?.end(undefined)
    } catch {
      log.warn('could not close the connection')
    }
  }

  function retry(delay, options) {
    clearTimeout(timer)
    timer = setTimeout(() => {
      connect(options).catch(() => {
        log.warn('could not connect to WhatsApp, trying again')
        retry(backoff(), options)
      })
    }, delay)
  }

  /** Opens a socket. With `onlyIfLinked`, does nothing until the owner has paired once. */
  async function connect({ onlyIfLinked = false } = {}) {
    drop()
    const mine = generation
    baileys ??= await load()
    const { state, saveCreds } = await baileys.useMultiFileAuthState(await authDir())
    if (mine !== generation) return
    if (onlyIfLinked && !linked(state.creds)) return say(NOT_LINKED)
    const s = baileys.default({
      auth: state,
      logger: silent,
      // Otherwise the phone stops getting notifications while this is connected.
      markOnlineOnConnect: false,
      syncFullHistory: false,
      shouldSyncHistoryMessage: () => false,
    })
    sock = s
    s.ev.on('creds.update', () => {
      if (s === sock) saveCreds().catch(() => log.warn('could not keep the link keys'))
    })
    s.ev.on('connection.update', (update) => {
      if (s === sock) onConnection(s, state.creds, update).catch(() => log.warn('could not follow the connection'))
    })
    s.ev.on('messages.upsert', ({ messages }) => {
      // One at a time, so order holds and the same id is never queued twice.
      inbound = inbound.then(async () => {
        for (const msg of messages) await receive(s, msg).catch(() => log.warn('could not read a message'))
      })
    })
  }

  async function onConnection(s, creds, { connection, lastDisconnect, qr }) {
    // The first QR offer is the moment the socket will take a pairing-code request instead.
    if (qr) pairing?.ready()
    if (connection === 'open') {
      open = true
      attempts = 0
      await say(`Linked as ${masked(s.user?.id)}`)
    }
    if (connection !== 'close') return
    open = false
    const code = lastDisconnect?.error?.output?.statusCode
    // WhatsApp asks for this right after a code is accepted.
    if (code === RESTART_REQUIRED) return retry(0)
    pairing?.fail()
    if (code === LOGGED_OUT) {
      drop()
      await wipe()
      return say(NOT_LINKED)
    }
    if (linked(creds)) return retry(backoff())
    drop()
    await say(NOT_LINKED)
  }

  async function receive(s, msg) {
    if (s !== sock) return
    const chatIn = toChatIn(msg, s.user)
    if (!chatIn || Date.now() - chatIn.at > MOST_AGE_MS || (await seen.has(chatIn.id))) return
    await seen.add(chatIn.id)
    const media = mediaOf(msg)
    if (media) {
      try {
        if (media.size > MOST_BYTES) throw new Error('too large')
        const bytes = await baileys.downloadMediaMessage(msg, 'buffer', {})
        if (bytes.length > MOST_BYTES) throw new Error('too large')
        chatIn.files.push({ name: media.name, mime: media.mime, data: bytes.toString('base64') })
      } catch {
        chatIn.text = [chatIn.text, '(A file came with this, but it could not be fetched or is over 10 MB.)'].filter(Boolean).join('\n')
      }
    }
    recent.set(chatIn.id, msg)
    if (recent.size > MOST_QUEUED) recent.delete(recent.keys().next().value)
    queue.push(chatIn)
    if (queue.length > MOST_QUEUED) queue.shift()
    for (const wake of waiters) wake()
  }

  /** Everything queued, waiting up to `waitMs` for the first. A cancelled wait takes nothing. */
  async function take(waitMs, signal) {
    if (queue.length === 0 && waitMs > 0 && !signal?.aborted) {
      await new Promise((resolve) => {
        const done = () => {
          clearTimeout(limit)
          waiters.delete(done)
          signal?.removeEventListener('abort', done)
          resolve()
        }
        const limit = setTimeout(done, waitMs)
        waiters.add(done)
        signal?.addEventListener('abort', done)
      })
    }
    return signal?.aborted ? [] : queue.splice(0)
  }

  /** D217. Called before anything at all is written. */
  function guard(chat) {
    if (!canSendTo(chat, sock?.user)) throw new Refused(REFUSAL)
    if (!open) throw new Refused('WhatsApp is not connected right now.')
  }

  /** The id is chosen and remembered first: our own message comes back as an incoming one. */
  async function write(chat, content, options = {}) {
    guard(chat)
    const messageId = baileys.generateMessageIDV2?.(sock.user.id) ?? `3EB0${randomBytes(9).toString('hex').toUpperCase()}`
    await seen.add(messageId)
    // Again: the account may have changed while that was written.
    guard(chat)
    await sock.sendMessage(chat, content, { ...options, messageId })
    return messageId
  }

  async function send(chat, { text = '', files = [], voice = false, replyTo } = {}) {
    guard(chat)
    const parts = files.map(({ name, mime, data }) => {
      const bytes = Buffer.from(String(data), 'base64')
      if (bytes.length > MOST_BYTES) throw new Refused('That file is over 10 MB.')
      return { name: String(name), mime: String(mime), bytes }
    })
    // WhatsApp plays a voice note only from Ogg/Opus; anything else goes as an ordinary file.
    const note = voice ? parts.find((part) => part.mime.startsWith('audio/ogg')) : undefined
    // The voice note is the text spoken, so the text is not sent beside it.
    const contents = note ? [{ audio: note.bytes, ptt: true, mimetype: 'audio/ogg; codecs=opus' }] : text ? [{ text }] : []
    for (const part of parts) {
      if (part === note) continue
      if (part.mime.startsWith('image/')) contents.push({ image: part.bytes, mimetype: part.mime })
      else if (part.mime.startsWith('audio/')) contents.push({ audio: part.bytes, mimetype: part.mime })
      else contents.push({ document: part.bytes, mimetype: part.mime, fileName: part.name })
    }
    if (contents.length === 0) throw new Refused('There is nothing to send.')
    const quoted = recent.get(replyTo)
    const ids = []
    for (const content of contents) ids.push(await write(chat, content, ids.length === 0 && quoted ? { quoted } : {}))
    return ids[0]
  }

  async function react(chat, id, emoji) {
    await write(chat, { react: { text: emoji, key: { remoteJid: chat, id, fromMe: true } } })
  }

  /** Asks WhatsApp for a pairing code for `phone` and shows it in the status. */
  async function link(phone) {
    const digits = String(phone ?? '').replace(/[\s()+-]/g, '')
    if (!/^[1-9]\d{7,14}$/.test(digits)) throw new Refused('Enter your number in international form first, such as +420 600 000 000.')
    if (open) throw new Refused('Already linked. Unlink first to link again.')
    drop()
    let limit
    try {
      // Keys left by a code that was never typed would be offered as if they were a link.
      await wipe()
      const ready = new Promise((resolve, reject) => {
        const fail = () => reject(new Error('no pairing offer'))
        limit = setTimeout(fail, pairingMs)
        pairing = { ready: resolve, fail }
      })
      // Awaited below; this keeps an early failure from counting as unhandled.
      ready.catch(quiet)
      await connect()
      await ready
      const code = await sock.requestPairingCode(digits)
      await say(`Enter ${code} on your phone: WhatsApp → Linked devices → Link with phone number`)
    } catch {
      drop()
      await say(NOT_LINKED)
      throw new Refused('WhatsApp did not give a pairing code. Try again.')
    } finally {
      clearTimeout(limit)
      pairing = undefined
    }
  }

  async function unlink() {
    try {
      if (open) await sock.logout()
    } catch {
      log.warn('WhatsApp could not be told; remove the device on your phone')
    }
    drop()
    queue.length = 0
    recent.clear()
    await wipe()
    await say(NOT_LINKED)
  }

  return {
    start: () => connect({ onlyIfLinked: true }).catch(() => retry(retryMs, { onlyIfLinked: true })),
    stop: drop,
    me: () => sock?.user,
    take,
    send,
    react,
    link,
    unlink,
  }
}
