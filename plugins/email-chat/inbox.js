// SPDX-License-Identifier: AGPL-3.0-only
import { log } from '@alexia/sdk'
import { ImapFlow } from 'imapflow'
import { simpleParser } from 'mailparser'
import { fromOwner, toChatIn } from './trust.js'

/**
 * Watches INBOX of her own mailbox. ImapFlow idles by itself between commands and says `exists`
 * when mail arrives. New mail is marked read; nothing is moved or deleted.
 *
 * Never logs bodies, subjects, addresses or an error object, which can carry them.
 */

/** A whole message past this is not downloaded. Gmail's own limit is below it. */
const MOST_MESSAGE = 40 * 1024 * 1024

const imapClient = ({ host, user, pass }) =>
  new ImapFlow({ host, port: 993, secure: true, auth: { user, pass }, logger: false, maxIdleTime: 10 * 60 * 1000 })

/**
 * @param {object} deps
 * @param {{ get(key: string): Promise<any>, set(key: string, value: any): Promise<void> }} deps.storage
 * @param {(chatIn: object, subject: string) => Promise<void>} deps.deliver
 * @param {(text: string) => unknown} deps.status
 */
export function createInbox({ storage, deliver, status, makeClient = imapClient, parse = simpleParser, retryMs = 2000 }) {
  let client
  let config
  let timer
  let attempts = 0
  let work = Promise.resolve()

  /** One thing at a time, so no message is read twice. */
  const queued = (task) => (work = work.then(task).catch(() => log.warn('could not read the mailbox')))

  function drop() {
    clearTimeout(timer)
    const old = client
    client = undefined
    try {
      old?.close()
    } catch {
      log.warn('could not close the connection')
    }
  }

  function retry() {
    drop()
    timer = setTimeout(() => void open(), Math.min(5 * 60_000, retryMs * 2 ** attempts++))
  }

  /** Reads everything above `last_uid`. A failed download leaves the rest for the next time. */
  async function pull(mine) {
    if (mine !== client) return
    const { uidValidity, uidNext } = mine.mailbox
    const validity = String(uidValidity)
    let last = await storage.get('last_uid')
    if (!last || last.validity !== validity || last.box !== config.user) {
      // A mailbox seen for the first time: what is already there is not answered.
      last = { uid: uidNext - 1, validity, box: config.user }
      await storage.set('last_uid', last)
    }
    // `n:*` also returns the newest message when nothing is at or above n.
    const found = await mine.fetchAll(`${String(last.uid + 1)}:*`, { uid: true, size: true }, { uid: true })
    for (const { uid, size } of found.filter((m) => m.uid > last.uid).sort((a, b) => a.uid - b.uid)) {
      if (mine !== client) return
      if (size <= MOST_MESSAGE) await read(mine, uid)
      last = { ...last, uid }
      await storage.set('last_uid', last)
      await mine.messageFlagsAdd(String(uid), ['\\Seen'], { uid: true })
    }
  }

  async function read(mine, uid) {
    const message = await mine.fetchOne(String(uid), { source: true }, { uid: true })
    if (!message?.source) return
    try {
      const parsed = await parse(message.source)
      // An out-of-office answering her answer would go round for ever.
      const auto = String(parsed.headers?.get('auto-submitted') ?? 'no').toLowerCase()
      if (auto !== 'no' || !parsed.messageId) return
      if (!fromOwner(parsed, config.owners, config.host)) return
      await deliver(toChatIn(parsed), parsed.subject ?? '')
    } catch {
      log.warn('could not read a message')
    }
  }

  async function open() {
    drop()
    const mine = makeClient(config)
    client = mine
    const lost = () => {
      if (mine !== client) return
      void status('▲ Not connected. Trying again.')
      retry()
    }
    mine.on('error', lost)
    mine.on('close', lost)
    mine.on('exists', () => void queued(() => pull(mine)))
    try {
      await mine.connect()
      await mine.mailboxOpen('INBOX')
      if (mine !== client) return
      attempts = 0
      await status('● Watching the mailbox.')
      await queued(() => pull(mine))
    } catch {
      if (mine !== client) return
      await status('▲ Not connected. Check the address, the app password and the IMAP server.')
      retry()
    }
  }

  return {
    /** @param {{ host: string, user: string, pass: string, owners: string[] }} next */
    start(next) {
      config = next
      attempts = 0
      return open()
    },
    stop: drop,
  }
}
