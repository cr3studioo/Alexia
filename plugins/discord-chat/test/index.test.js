// SPDX-License-Identifier: AGPL-3.0-only
import { strict as assert } from 'node:assert'
import { test } from 'vitest'
import { createBot, DM_ONLY } from '../bot.js'
import { createService } from '../index.js'

/** The plugin's side of Alexia, and a discord.js whose one channel has the type asked for. */
async function start({ token = 'test', channelType = 1 } = {}) {
  const tools = new Map()
  const statuses = []
  const calls = []
  const alexia = {
    tool: (name, config, handler) => tools.set(name, { config, handler }),
    settings: async () => ({ bot_token: token }),
    status: async (key, value) => void statuses.push([key, value]),
  }
  const message = {
    edit: async ({ content }) => void calls.push(['edit', content]),
    react: async (emoji) => void calls.push(['react', emoji]),
  }
  const channel = {
    type: channelType,
    send: async () => {
      calls.push(['send'])
      return { id: '1' }
    },
    messages: { fetch: async () => message },
  }
  class Client {
    channels = { fetch: async () => channel }
    on() {}
    async login() {}
    async destroy() {}
  }
  const lib = { Client, GatewayIntentBits: {}, Partials: {}, ChannelType: { DM: 1 }, AttachmentBuilder: class {} }
  const service = createService(alexia, { makeBot: (options) => createBot({ ...options, lib }) })
  await service.connect()
  const call = (name, args) => tools.get(name).handler(args, {})
  return { tools, statuses, calls, call }
}

test('send_to_guild_channel_refused', async () => {
  const { call, calls } = await start({ channelType: 0 })
  const result = await call('send', { chat: 'guild1', text: 'hi' })
  assert.equal(result.isError, true)
  assert.equal(result.content[0].text, DM_ONLY)
  assert.deepEqual(calls, [])
})

test('edit_and_react_reach_client', async () => {
  const { call, calls } = await start()
  await call('edit', { chat: 'dm1', id: '1', text: 'new' })
  await call('react', { chat: 'dm1', id: '1', emoji: '👍' })
  assert.deepEqual(calls, [['edit', 'new'], ['react', '👍']])
})

test('no_token_status_says_so', async () => {
  const { statuses, call } = await start({ token: '' })
  assert.deepEqual(statuses, [['status', '■ No bot token yet']])
  assert.equal((await call('send', { chat: 'dm1', text: 'hi' })).isError, true)
  assert.deepEqual((await call('poll', { waitMs: 0 })).structuredContent, { messages: [] })
})

test('tools_carry_service_meta', async () => {
  const { tools } = await start()
  assert.deepEqual([...tools.keys()], ['poll', 'send', 'edit', 'react', 'typing'])
  for (const [name, { config }] of tools) {
    assert.deepEqual(config._meta['alexia/provides'], [`chat.${name}`])
    assert.equal(config._meta['alexia/hub-only'], true)
    assert.equal(config._meta['alexia/service'], name === 'poll' ? 'discord' : undefined)
  }
  assert.equal(tools.get('poll').config.annotations.readOnlyHint, true)
})
