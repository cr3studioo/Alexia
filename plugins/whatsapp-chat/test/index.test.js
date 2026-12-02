// SPDX-License-Identifier: AGPL-3.0-only
import { EventEmitter } from 'node:events'
import { mkdtemp, readFile, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { afterEach, expect, test } from 'vitest'
import { register, seenIn } from '../index.js'
import { createLink, REFUSAL } from '../link.js'

const SELF = '420600000001@s.whatsapp.net'
const made = []

afterEach(async () => {
  for (const { link, dir } of made.splice(0)) {
    link.stop()
    await rm(dir, { recursive: true, force: true })
  }
})

async function until(done) {
  for (let i = 0; i < 4000 && !done(); i += 1) await new Promise((resolve) => setTimeout(resolve, 5))
  expect(done()).toBeTruthy()
}

/** A fake Baileys under the real link and the real tools. No socket, no WhatsApp. */
async function start({ linked = true } = {}) {
  const dir = await mkdtemp(join(tmpdir(), 'wa-'))
  const sent = []
  const statuses = []
  const sockets = []
  const ids = new Set()
  const baileys = {
    useMultiFileAuthState: async () => ({ state: { creds: linked ? { registered: true } : {} }, saveCreds: async () => {} }),
    downloadMediaMessage: async () => Buffer.from('opus bytes'),
    default: () => {
      const socket = {
        ev: new EventEmitter(),
        user: { id: '420600000001:3@s.whatsapp.net' },
        end() {},
        async requestPairingCode() {
          return 'ABCD2345'
        },
        async sendMessage(jid, content, options) {
          sent.push({ jid, content, options })
        },
      }
      sockets.push(socket)
      // After the link has attached its listeners.
      setTimeout(() => socket.ev.emit('connection.update', linked ? { connection: 'open' } : { qr: 'x' }), 0)
      return socket
    },
  }
  const link = createLink({
    ownDir: async () => dir,
    seen: { has: async (id) => ids.has(id), add: async (id) => void ids.add(id) },
    status: async (text) => void statuses.push(text),
    load: async () => baileys,
  })
  made.push({ link, dir })
  const tools = new Map()
  register({ tool: (name, definition, run) => tools.set(name, { definition, run }), settings: async () => ({ phone: '+420 600 000 001' }) }, link)
  if (linked) {
    await link.start()
    await until(() => statuses.length > 0)
  }
  const incoming = (message, key = {}) =>
    sockets.at(-1).ev.emit('messages.upsert', {
      type: 'notify',
      messages: [{ key: { remoteJid: SELF, fromMe: true, id: 'IN1', ...key }, message, messageTimestamp: Math.floor(Date.now() / 1000) }],
    })
  const call = (name, args) => tools.get(name).run(args)
  return { link, tools, call, incoming, sent, statuses }
}

test('poll_returns_queued_and_waits', async () => {
  const { call, incoming } = await start()
  const waiting = call('poll', { waitMs: 25_000 })
  incoming({ conversation: 'one' })
  expect((await waiting).structuredContent.messages.map((m) => m.text)).toEqual(['one'])
  incoming({ conversation: 'two' }, { id: 'IN2' })
  incoming({ conversation: 'two again' }, { id: 'IN2' })
  incoming({ conversation: 'not mine' }, { id: 'IN3', remoteJid: '420600000002@s.whatsapp.net' })
  incoming({ conversation: 'three' }, { id: 'IN4' })
  const got = []
  while (got.length < 2) got.push(...(await call('poll', { waitMs: 25_000 })).structuredContent.messages)
  expect(got.map((m) => m.text)).toEqual(['two', 'three'])
  expect((await call('poll', { waitMs: 20 })).structuredContent.messages).toEqual([])
})

test('send_refuses_other_jid_without_calling_link', async () => {
  const touched = []
  const link = { me: () => ({ id: SELF }), send: async () => touched.push('send'), react: async () => touched.push('react') }
  const tools = new Map()
  register({ tool: (name, _definition, run) => tools.set(name, run) }, link)
  for (const chat of ['420600000002@s.whatsapp.net', '1@g.us', 'status@broadcast']) {
    const sent = await tools.get('send')({ chat, text: 'hi' })
    const reacted = await tools.get('react')({ chat, id: 'x', emoji: '👍' })
    for (const result of [sent, reacted]) {
      expect(result.isError).toBe(true)
      expect(result.content[0].text).toBe(REFUSAL)
    }
  }
  expect(touched).toEqual([])
})

test('the link itself also refuses another chat', async () => {
  const { link, sent } = await start()
  await expect(link.send('420600000002@s.whatsapp.net', { text: 'hi' })).rejects.toThrow(REFUSAL)
  await expect(link.react('420600000002@s.whatsapp.net', 'x', '👍')).rejects.toThrow(REFUSAL)
  expect(sent).toEqual([])
})

test('what she sends does not come back as a message from the owner', async () => {
  const { call, incoming, sent } = await start()
  const { id } = (await call('send', { chat: SELF, text: 'answer' })).structuredContent
  expect(sent).toEqual([{ jid: SELF, content: { text: 'answer' }, options: { messageId: id } }])
  incoming({ conversation: 'answer' }, { id })
  expect((await call('poll', { waitMs: 50 })).structuredContent.messages).toEqual([])
})

test('a voice reply goes out as a voice note', async () => {
  const { call, sent } = await start()
  const data = Buffer.from('ogg').toString('base64')
  await call('send', { chat: SELF, text: 'spoken words', voice: true, files: [{ name: 'a.ogg', mime: 'audio/ogg', data }] })
  expect(sent.map((s) => s.content)).toEqual([{ audio: Buffer.from('ogg'), ptt: true, mimetype: 'audio/ogg; codecs=opus' }])
})

test('voice_note_arrives_as_file', async () => {
  const { call, incoming } = await start()
  incoming({ audioMessage: { mimetype: 'audio/ogg; codecs=opus', ptt: true, fileLength: 10 } })
  const [message] = (await call('poll', { waitMs: 25_000 })).structuredContent.messages
  expect(message.files).toEqual([{ name: 'voice.ogg', mime: 'audio/ogg', data: Buffer.from('opus bytes').toString('base64') }])
})

test('linking shows the code in the status and not in the answer', async () => {
  const { call, statuses } = await start({ linked: false })
  const result = await call('link')
  expect(statuses.at(-1)).toBe('Enter ABCD2345 on your phone: WhatsApp → Linked devices → Link with phone number')
  expect(result.content[0].text).not.toContain('ABCD2345')
})

test('the status masks the number', async () => {
  const { statuses } = await start()
  expect(statuses.at(-1)).toBe('Linked as +•••001')
})

test('tools_carry_service_and_provides_meta', async () => {
  const { tools } = await start()
  const manifest = JSON.parse(await readFile(join(dirname(fileURLToPath(import.meta.url)), '..', 'plugin.json'), 'utf8'))
  const meta = (name) => tools.get(name).definition._meta
  expect(meta('poll')).toEqual({ 'alexia/provides': ['chat.poll'], 'alexia/hub-only': true, 'alexia/service': 'whatsapp' })
  expect(meta('send')).toEqual({ 'alexia/provides': ['chat.send'], 'alexia/hub-only': true })
  expect(meta('react')).toEqual({ 'alexia/provides': ['chat.react'], 'alexia/hub-only': true })
  expect(manifest.provides).toEqual(['chat.poll', 'chat.send', 'chat.react', 'channel.chat'])
  expect(tools.get('poll').definition.annotations.readOnlyHint).toBe(true)
  expect(tools.get('send').definition.annotations.openWorldHint).toBe(true)
  expect(tools.get('unlink').definition.annotations.destructiveHint).toBe(true)
})

test('seen ids are remembered for seven days', async () => {
  const rows = []
  let now = 0
  const seen = seenIn(
    {
      count: async (_table, { message }) => rows.filter((row) => row.message === message).length,
      insert: async (_table, row) => void rows.push(row),
      delete: async (_table, { at }) => void rows.splice(0, rows.length, ...rows.filter((row) => !(row.at < at.lt))),
    },
    () => now,
  )
  await seen.add('a')
  expect(await seen.has('a')).toBe(true)
  now = 8 * 24 * 60 * 60 * 1000
  await seen.add('b')
  expect(await seen.has('a')).toBe(false)
})
