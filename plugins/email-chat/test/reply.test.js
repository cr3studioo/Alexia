// SPDX-License-Identifier: AGPL-3.0-only
import { readFile } from 'node:fs/promises'
import { expect, test } from 'vitest'
import { createService, REFUSAL } from '../index.js'
import { buildReply } from '../reply.js'

test('threads_with_in_reply_to', () => {
  const mail = buildReply({ to: 'owner@gmail.com', subject: 'Plan', text: 'ok', inReplyTo: '<2@x>', references: ['<1@x>'] })
  expect(mail).toMatchObject({ subject: 'Re: Plan', inReplyTo: '<2@x>', references: ['<1@x>', '<2@x>'] })
})

test('subject_re_once', () => {
  for (const subject of ['Plan', 'Re: Plan', 'RE: re: Plan']) {
    expect(buildReply({ to: 'o@x.example', subject, text: '', inReplyTo: '<1@x>' }).subject).toBe('Re: Plan')
  }
})

function service() {
  const tools = new Map()
  const sent = []
  const kv = new Map([['threads', { '<1@x>': 'Plan' }]])
  createService(
    {
      tool: (name, definition, run) => tools.set(name, { definition, run }),
      status: async () => {},
      settings: async () => ({ address: 'her@gmail.com', password: 'x', owner_addresses: 'Owner@gmail.com, her@gmail.com' }),
      storage: { get: async (key) => kv.get(key), set: async (key, value) => void kv.set(key, value) },
    },
    {
      makeInbox: () => ({ start: async () => {}, stop() {} }),
      makeTransport: () => ({ sendMail: async (mail) => (sent.push(mail), { messageId: '<out@x>' }) }),
    },
  )
  return { tools, sent }
}

test('send_to_stranger_refused', async () => {
  const { tools, sent } = service()
  for (const chat of ['stranger@gmail.com', 'her@gmail.com', 'owner@gmail.com, stranger@gmail.com']) {
    const result = await tools.get('send').run({ chat, text: 'hi' })
    expect(result.isError).toBe(true)
    expect(result.content[0].text).toBe(REFUSAL)
  }
  expect(sent).toEqual([])
  const ok = await tools.get('send').run({ chat: 'owner@gmail.com', text: 'hi', replyTo: '<1@x>' })
  expect(ok.structuredContent).toEqual({ id: '<out@x>' })
  expect(sent[0]).toMatchObject({ to: 'owner@gmail.com', subject: 'Re: Plan', inReplyTo: '<1@x>' })
})

test('tools carry the service and provides meta', async () => {
  const { tools } = service()
  expect(tools.get('poll').definition._meta).toEqual({
    'alexia/provides': ['chat.poll'],
    'alexia/hub-only': true,
    'alexia/service': 'email',
  })
  expect(tools.get('send').definition._meta).toEqual({ 'alexia/provides': ['chat.send'], 'alexia/hub-only': true })
  const manifest = JSON.parse(await readFile(new URL('../plugin.json', import.meta.url), 'utf8'))
  expect(manifest.provides).toEqual(['chat.poll', 'chat.send', 'channel.chat'])
})
