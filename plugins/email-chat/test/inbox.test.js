// SPDX-License-Identifier: AGPL-3.0-only
import { EventEmitter } from 'node:events'
import { expect, test } from 'vitest'
import { createInbox } from '../inbox.js'
import { MOST_BYTES, toChatIn, unquoted } from '../trust.js'

test('quoted_history_stripped_en_and_cs', () => {
  expect(unquoted('Yes please.\n\nOn Tue, 1 Dec 2026 at 10:00, Alexia <a@x.example> wrote:\n> Shall I?')).toBe('Yes please.')
  expect(unquoted('Yes.\n\nOn Tue, 1 Dec 2026 at 10:00, Alexia\n<a@x.example> wrote:\n> Shall I?')).toBe('Yes.')
  expect(unquoted('Ano.\n\ndne 1. 12. 2026 v 10:00 Alexia napsal(a):\n> Mám?')).toBe('Ano.')
  expect(unquoted('Ano.\n\nút 1. 12. 2026 v 10:00 odesílatel Alexia <a@x.example>\nnapsal:\n> Mám?')).toBe('Ano.')
  expect(unquoted('> Shall I?\nYes.')).toBe('Yes.')
  expect(unquoted('Sraz v 5\ndne 1. 12. 2026 Alexia napsal(a):\n> Kdy?')).toBe('Sraz v 5')
  expect(unquoted('On second thought, no.\nKeep this.')).toBe('On second thought, no.\nKeep this.')
})

test('attachments_over_10mb_skipped', () => {
  const part = (filename, size) => ({ filename, contentType: 'application/pdf', content: Buffer.alloc(size) })
  const message = toChatIn({
    from: { value: [{ address: 'Owner@gmail.com' }] },
    messageId: '<1@x>',
    inReplyTo: '<0@x>',
    text: 'see files',
    attachments: [part('ok.pdf', MOST_BYTES), part('big.pdf', MOST_BYTES + 1)],
  })
  expect(message.files.map((file) => file.name)).toEqual(['ok.pdf'])
  expect(message).toMatchObject({ chat: 'owner@gmail.com', id: '<1@x>', replyTo: '<0@x>', fromSelf: false })
  expect(message.text).toContain('left out')
})

async function until(done) {
  for (let i = 0; i < 4000 && !done(); i += 1) await new Promise((resolve) => setTimeout(resolve, 5))
  expect(done()).toBeTruthy()
}

test('only_new_uids_fetched', async () => {
  const mails = new Map()
  const add = (uid, from) =>
    mails.set(
      uid,
      `Authentication-Results: mx.google.com; dkim=pass header.d=gmail.com\r\nFrom: ${from}\r\nMessage-ID: <${uid}@x>\r\n\r\nmail ${uid}`,
    )
  add(4, 'owner@gmail.com')
  const fetched = []
  const seen = []
  const delivered = []
  const kv = new Map()
  const client = Object.assign(new EventEmitter(), {
    mailbox: { uidValidity: 7n, uidNext: 5 },
    connect: async () => {},
    mailboxOpen: async () => {},
    close() {},
    // As IMAP does for `n:*`: the newest message comes back even when it is below n.
    fetchAll: async (range) => {
      const from = Number(range.split(':')[0])
      const newest = Math.max(...mails.keys())
      return [...mails.keys()].filter((uid) => uid >= from || uid === newest).map((uid) => ({ uid, size: 100 }))
    },
    fetchOne: async (uid) => {
      fetched.push(Number(uid))
      return { source: Buffer.from(mails.get(Number(uid))) }
    },
    messageFlagsAdd: async (uid) => void seen.push(Number(uid)),
  })
  const inbox = createInbox({
    storage: { get: async (key) => kv.get(key), set: async (key, value) => void kv.set(key, value) },
    deliver: async (message) => void delivered.push(message.text),
    status: async () => {},
    makeClient: () => client,
  })
  await inbox.start({ host: 'imap.gmail.com', user: 'her@gmail.com', pass: 'x', owners: ['owner@gmail.com'] })
  expect(fetched).toEqual([])
  add(5, 'owner@gmail.com')
  add(6, 'stranger@gmail.com')
  client.emit('exists')
  await until(() => seen.length === 2)
  // Nothing new: nothing fetched again.
  client.emit('exists')
  add(7, 'owner@gmail.com')
  client.emit('exists')
  await until(() => seen.length === 3)
  expect(fetched).toEqual([5, 6, 7])
  expect(delivered).toEqual(['mail 5', 'mail 7'])
  expect(kv.get('last_uid').uid).toBe(7)
  inbox.stop()
})
