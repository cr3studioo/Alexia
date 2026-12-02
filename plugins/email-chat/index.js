// SPDX-License-Identifier: AGPL-3.0-only
import { realpathSync } from 'node:fs'
import { pathToFileURL } from 'node:url'
import { fromJsonSchema, log, plugin } from '@alexia/sdk'
import nodemailer from 'nodemailer'
import { createInbox } from './inbox.js'
import { buildReply, canSendTo } from './reply.js'
import { MOST_BYTES, ownersOf } from './trust.js'

/**
 * Email: a mailbox made for her, answering the owner's own addresses only (D217). `poll` and
 * `send` are for the hub's bridge. Nothing here logs bodies, subjects or addresses.
 *
 * It only starts serving when run as the entry point, so importing it (as the tests do) never
 * attaches to stdio.
 */

export const REFUSAL = 'I only write to your own addresses.'
const MOST_THREADS = 500
const MOST_QUEUED = 100

const str = { type: 'string' }
const answer = (text, structuredContent) => ({ content: [{ type: 'text', text }], structuredContent })
const refuse = (text) => ({ isError: true, content: [{ type: 'text', text }] })

const smtp = ({ host, user, pass }) => nodemailer.createTransport({ host, port: 465, secure: true, auth: { user, pass } })

/** Registers the tools on `alexia` and returns `connect`, which (re)reads the settings. */
export function createService(alexia, { makeInbox = createInbox, makeTransport = smtp } = {}) {
  const queue = []
  const waiters = new Set()
  /** The newest message id of each chat, for an answer that names none. */
  const latest = new Map()
  let connecting = Promise.resolve()
  let current

  const status = (text) => alexia.status('status', text).catch(() => log.warn('could not show the state'))

  async function settings() {
    const s = await alexia.settings()
    const user = String(s.address ?? '').trim().toLowerCase()
    return {
      user,
      pass: String(s.password ?? '').replace(/\s/g, ''),
      host: String(s.imap_host || 'imap.gmail.com').trim(),
      smtpHost: String(s.smtp_host || 'smtp.gmail.com').trim(),
      // Never her own mailbox: she would answer herself.
      owners: ownersOf(s.owner_addresses).filter((address) => address !== user),
    }
  }

  async function deliver(message, subject) {
    const threads = { ...(await alexia.storage.get('threads')) }
    threads[message.id] = subject.slice(0, 80)
    const ids = Object.keys(threads)
    // The count the spec allows, and the 64 KB a stored value may be.
    while (ids.length > MOST_THREADS || Buffer.byteLength(JSON.stringify(threads)) > 60_000) delete threads[ids.shift()]
    await alexia.storage.set('threads', threads)
    latest.set(message.chat, message.id)
    // shortcut: queued mail is lost if the plugin stops before the hub polls; persist it if that happens.
    queue.push(message)
    if (queue.length > MOST_QUEUED) queue.shift()
    for (const wake of waiters) wake()
  }

  const inbox = makeInbox({ storage: alexia.storage, deliver, status })

  async function reconnect() {
    const next = await settings()
    const key = JSON.stringify(next)
    if (key === current) return
    current = key
    inbox.stop()
    // Mail already accepted from an address that is no longer the owner's must not get through.
    queue.length = 0
    latest.clear()
    if (!next.user || !next.pass || next.owners.length === 0) {
      return status('■ Enter her address, its app password and your own addresses.')
    }
    // Not awaited: a server that hangs must not hold up the next settings change.
    void inbox.start(next)
  }
  const connect = () => (connecting = connecting.then(reconnect).catch(() => log.warn('could not connect')))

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

  alexia.tool(
    'poll',
    {
      description: 'New mail the owner sent to her mailbox. The hub calls this itself.',
      inputSchema: fromJsonSchema({
        type: 'object',
        properties: { waitMs: { type: 'integer', minimum: 0, maximum: 25_000 } },
        required: ['waitMs'],
      }),
      annotations: { readOnlyHint: true },
      _meta: { 'alexia/provides': ['chat.poll'], 'alexia/hub-only': true, 'alexia/service': 'email' },
    },
    async ({ waitMs }, ctx) => {
      const messages = await take(Math.min(25_000, Math.max(0, waitMs)), ctx?.mcpReq?.signal)
      return answer(`${String(messages.length)} new ${messages.length === 1 ? 'message' : 'messages'}.`, { messages })
    },
  )

  alexia.tool(
    'send',
    {
      description: 'Mail the owner at one of their own addresses. Anyone else is refused. The hub calls this itself.',
      inputSchema: fromJsonSchema({
        type: 'object',
        properties: {
          chat: str,
          text: str,
          files: {
            type: 'array',
            items: { type: 'object', properties: { name: str, mime: str, data: str }, required: ['name', 'mime', 'data'] },
          },
          voice: { type: 'boolean' },
          replyTo: str,
        },
        required: ['chat', 'text'],
      }),
      annotations: { readOnlyHint: false, openWorldHint: true },
      _meta: { 'alexia/provides': ['chat.send'], 'alexia/hub-only': true },
    },
    async ({ chat, text, files = [], replyTo }) => {
      try {
        const now = await settings()
        if (!canSendTo(chat, now.owners)) return refuse(REFUSAL)
        if (files.some((file) => Buffer.from(file.data, 'base64').length > MOST_BYTES)) return refuse('That file is over 10 MB.')
        const to = chat.toLowerCase()
        const inReplyTo = replyTo ?? latest.get(to)
        const subject = (await alexia.storage.get('threads'))?.[inReplyTo]
        const mail = buildReply({ to, subject: subject ?? 'Alexia', text, inReplyTo, files })
        const transport = makeTransport({ host: now.smtpHost, user: now.user, pass: now.pass })
        const sent = await transport.sendMail({ from: { name: 'Alexia', address: now.user }, ...mail })
        return answer('Sent.', { id: sent.messageId })
      } catch {
        log.warn('send failed')
        return refuse('The mail server did not take that.')
      }
    },
  )

  return { connect }
}

if (isEntry()) {
  const alexia = plugin()
  const service = createService(alexia)
  alexia.onSettingsChanged(() => void service.connect())
  await alexia.start()
  void service.connect()
  log.info(`${alexia.manifest.name} is ready`)
}

/** True when run as the entry point (argv[1] resolved through links, as Node resolves import.meta.url). */
function isEntry() {
  if (!process.argv[1]) return false
  try {
    return import.meta.url === pathToFileURL(realpathSync(process.argv[1])).href
  } catch {
    return false
  }
}
