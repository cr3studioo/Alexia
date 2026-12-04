// SPDX-License-Identifier: AGPL-3.0-only
import { realpathSync } from 'node:fs'
import { pathToFileURL } from 'node:url'
import { fromJsonSchema, log, plugin } from '@alexia/sdk'
import { createBot } from './bot.js'

/**
 * Discord: the owner's own bot, direct messages only. The hub's bridge pairs the chat by code and
 * calls these tools; nothing here is chosen by a model. The token is never logged.
 *
 * It only starts serving when run as the entry point, so importing it (as the tests do) never
 * attaches to stdio.
 */

const str = { type: 'string' }
const NO_TOKEN = '■ No bot token yet'
const NOT_CONNECTED = 'Discord is not connected. Check the bot token in its settings.'

/** Registers the tools on `alexia` and returns `connect`, which (re)reads the token. */
export function createService(alexia, { makeBot = createBot } = {}) {
  let bot
  let token
  let connecting = Promise.resolve()

  const report = (text) => alexia.status('status', text).catch(() => {})

  async function reconnect() {
    const next = (await alexia.settings()).bot_token || undefined
    if (bot && next === token) return
    await bot?.close()
    bot = undefined
    token = next
    if (!next) return report(NO_TOKEN)
    try {
      bot = await makeBot({ token: next, log })
      await report('● Connected. Send the pairing code to your bot in a direct message.')
    } catch (error) {
      const why = String(error.message).replaceAll(next, '[token]')
      log.warn('could not connect to Discord', why)
      await report(`▲ Not connected: ${why}`)
    }
  }

  /** One at a time, so two settings changes never leave two connections. */
  const connect = () => (connecting = connecting.then(reconnect).catch((error) => log.warn('could not connect', error.message)))

  function tool(name, description, properties, required, run, meta = {}, annotations = {}) {
    alexia.tool(
      name,
      {
        description,
        inputSchema: fromJsonSchema({ type: 'object', properties, required }),
        annotations: { readOnlyHint: false, destructiveHint: false, openWorldHint: true, ...annotations },
        _meta: { 'alexia/provides': [`chat.${name}`], 'alexia/hub-only': true, ...meta },
      },
      async (args, ctx) => {
        try {
          const { text, data } = await run(args ?? {}, ctx)
          return { content: [{ type: 'text', text }], structuredContent: data }
        } catch (error) {
          return { isError: true, content: [{ type: 'text', text: error.message }] }
        }
      },
    )
  }

  const connected = () => {
    if (!bot) throw new Error(NOT_CONNECTED)
    return bot
  }

  tool(
    'poll',
    'New direct messages to the Discord bot. The hub calls this itself.',
    { waitMs: { type: 'integer', minimum: 0, maximum: 25000 } },
    ['waitMs'],
    async ({ waitMs }, ctx) => {
      const signal = ctx?.mcpReq?.signal
      // with no bot there is still a wait, or the hub would poll in a tight loop
      if (!bot) await new Promise((resolve) => setTimeout(resolve, waitMs))
      const messages = bot ? await bot.queue.take(waitMs, signal) : []
      return { text: `${String(messages.length)} new messages.`, data: { messages } }
    },
    { 'alexia/service': 'discord' },
    { readOnlyHint: true, openWorldHint: false },
  )

  tool(
    'send',
    'Send a direct message from the Discord bot. The hub calls this itself.',
    {
      chat: str,
      text: str,
      files: { type: 'array', items: { type: 'object', properties: { name: str, mime: str, data: str }, required: ['name', 'data'] } },
      voice: { type: 'boolean' },
      replyTo: str,
    },
    ['chat', 'text'],
    // `voice` needs nothing extra: the audio goes as an ordinary file
    async ({ chat, text, files, replyTo }) => ({ text: 'Sent.', data: { id: await connected().send(chat, text, { files, replyTo }) } }),
  )

  tool('edit', 'Change a message the Discord bot sent.', { chat: str, id: str, text: str }, ['chat', 'id', 'text'], async ({ chat, id, text }) => {
    await connected().edit(chat, id, text)
    return { text: 'Edited.', data: {} }
  })

  tool('react', 'React to a direct message with an emoji.', { chat: str, id: str, emoji: str }, ['chat', 'id', 'emoji'], async ({ chat, id, emoji }) => {
    await connected().react(chat, id, emoji)
    return { text: 'Reacted.', data: {} }
  })

  tool('typing', 'Show that an answer is being written.', { chat: str }, ['chat'], async ({ chat }) => {
    await connected().typing(chat)
    return { text: 'Typing.', data: {} }
  })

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
