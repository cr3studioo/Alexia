// SPDX-License-Identifier: AGPL-3.0-only
import { strict as assert } from 'node:assert'
import { test } from 'vitest'
import { createBot, splitText } from '../bot.js'

/** Just enough of discord.js: one client, one DM channel `dm1`. */
function fakeDiscord() {
  const messages = new Map()
  let next = 0
  let onMessage
  const channel = {
    type: 1,
    async send({ content }) {
      const id = String((next += 1))
      const message = {
        id,
        content,
        edit: async (change) => void (message.content = change.content),
        delete: async () => void messages.delete(id),
      }
      messages.set(id, message)
      return message
    },
    messages: { fetch: async (id) => messages.get(id) },
  }
  class Client {
    channels = { fetch: async () => channel }
    on(event, handler) {
      if (event === 'messageCreate') onMessage = handler
    }
    async login() {}
    async destroy() {}
  }
  const lib = { Client, GatewayIntentBits: {}, Partials: {}, ChannelType: { DM: 1 }, AttachmentBuilder: class {} }
  return { lib, messages, receive: (message) => onMessage(message) }
}

const dmMessage = (over = {}) => ({
  id: 'm1',
  channelId: 'dm1',
  channel: { type: 1 },
  author: { id: 'u1', bot: false },
  content: '',
  createdTimestamp: 1000,
  attachments: new Map(),
  ...over,
})

const start = async (options = {}) => {
  const discord = fakeDiscord()
  const bot = await createBot({ token: 'test', lib: discord.lib, ...options })
  return { bot, discord }
}

test('dm_message_queued', async () => {
  const { bot, discord } = await start()
  const waiting = bot.queue.take(20_000)
  discord.receive(dmMessage({ content: 'hello', reference: { messageId: '7' } }))
  assert.deepEqual(await waiting, [
    { chat: 'dm1', id: 'm1', fromSelf: false, sender: 'u1', text: 'hello', files: [], at: 1000, replyTo: '7' },
  ])
})

test('guild_message_ignored', async () => {
  const { bot, discord } = await start()
  discord.receive(dmMessage({ channel: { type: 0 }, content: 'in a server' }))
  discord.receive(dmMessage({ author: { id: 'b', bot: true }, content: 'a bot' }))
  discord.receive(dmMessage({ id: 'm2', content: 'direct' }))
  const messages = await bot.queue.take(20_000)
  assert.deepEqual(messages.map((m) => m.text), ['direct'])
})

test('split_at_2000_on_words', () => {
  const text = 'word '.repeat(900).trim()
  const parts = splitText(text, 2000)
  assert.ok(parts.length > 1)
  assert.ok(parts.every((part) => part.length <= 2000 && part.split(' ').every((w) => w === 'word')))
  assert.equal(parts.join(' '), text)
  const paragraphs = `${'a'.repeat(1500)}\n\n${'b'.repeat(1500)}`
  assert.deepEqual(splitText(paragraphs, 2000), ['a'.repeat(1500), 'b'.repeat(1500)])
  assert.deepEqual(splitText('x'.repeat(4100), 2000).map((p) => p.length), [2000, 2000, 100])
})

test('attachment_over_10mb_skipped', async () => {
  const fetched = []
  const fetchFile = async (url) => {
    fetched.push(url)
    return new globalThis.Response('hi')
  }
  const { bot, discord } = await start({ fetchFile })
  const attachments = new Map([
    ['1', { name: 'big.bin', size: 10 * 1024 * 1024 + 1, url: 'https://cdn.test/big' }],
    ['2', { name: 'a.txt', size: 2, url: 'https://cdn.test/a', contentType: 'text/plain' }],
  ])
  discord.receive(dmMessage({ attachments }))
  const [message] = await bot.queue.take(20_000)
  assert.deepEqual(fetched, ['https://cdn.test/a'])
  assert.deepEqual(message.files, [{ name: 'a.txt', mime: 'text/plain', data: Buffer.from('hi').toString('base64') }])
})

test('long_edit_spills_into_more_messages', async () => {
  const { bot, discord } = await start()
  const id = await bot.send('dm1', 'draft')
  await bot.edit('dm1', id, 'x'.repeat(4100))
  await bot.edit('dm1', id, 'y'.repeat(4100))
  assert.equal(discord.messages.size, 3)
  await bot.edit('dm1', id, 'short')
  assert.deepEqual([...discord.messages.values()].map((m) => m.content), ['short'])
})
