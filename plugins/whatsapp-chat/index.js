// SPDX-License-Identifier: AGPL-3.0-only
import { realpathSync } from 'node:fs'
import { pathToFileURL } from 'node:url'
import { fromJsonSchema, log, plugin } from '@alexia/sdk'
import { createLink, REFUSAL, Refused } from './link.js'
import { canSendTo } from './self.js'

/**
 * WhatsApp, self-chat only (D217). `poll`, `send` and `react` are for the hub's bridge; `link`
 * and `unlink` are the buttons on the settings screen.
 *
 * It only starts serving when run as the entry point, so importing it (as the tests do) never
 * attaches to stdio.
 */

const SEEN_MS = 7 * 24 * 60 * 60 * 1000
const refuse = (text) => ({ isError: true, content: [{ type: 'text', text }] })
const answer = (text, structuredContent = {}) => ({ content: [{ type: 'text', text }], structuredContent })

const object = (properties, required = []) => fromJsonSchema({ type: 'object', properties, required })
const string = { type: 'string' }

export function register(alexia, link) {
  /** A tool with no `inputSchema` is called `(ctx)`, one with it `(args, ctx)`. */
  const tool = (name, definition, run) =>
    alexia.tool(name, definition, async (...args) => {
      try {
        return await run(...args)
      } catch (error) {
        if (error instanceof Refused) return refuse(error.message)
        log.warn(`${name} failed`)
        return refuse('WhatsApp did not take that.')
      }
    })
  const bound = (cap, extra = {}) => ({ 'alexia/provides': [cap], 'alexia/hub-only': true, ...extra })
  /** D217 again, in front of the link's own check. */
  const own = (chat) => {
    if (!canSendTo(chat, link.me())) throw new Refused(REFUSAL)
  }

  tool(
    'poll',
    {
      description: 'New messages the owner wrote in their own WhatsApp chat. The hub calls this itself.',
      inputSchema: object({ waitMs: { type: 'integer', minimum: 0, maximum: 25_000 } }, ['waitMs']),
      annotations: { readOnlyHint: true },
      _meta: bound('chat.poll', { 'alexia/service': 'whatsapp' }),
    },
    async ({ waitMs }, ctx) => {
      const messages = await link.take(Math.min(25_000, Math.max(0, waitMs)), ctx?.mcpReq?.signal)
      return answer(`${String(messages.length)} new ${messages.length === 1 ? 'message' : 'messages'}.`, { messages })
    },
  )

  tool(
    'send',
    {
      description: 'Write in the owner’s own WhatsApp chat. Any other chat is refused. The hub calls this itself.',
      inputSchema: object(
        {
          chat: string,
          text: string,
          files: { type: 'array', items: { type: 'object', properties: { name: string, mime: string, data: string }, required: ['name', 'mime', 'data'] } },
          voice: { type: 'boolean' },
          replyTo: string,
        },
        ['chat', 'text'],
      ),
      annotations: { readOnlyHint: false, openWorldHint: true },
      _meta: bound('chat.send'),
    },
    async ({ chat, ...out }) => {
      own(chat)
      return answer('Sent.', { id: await link.send(chat, out) })
    },
  )

  tool(
    'react',
    {
      description: 'React to a message in the owner’s own WhatsApp chat. The hub calls this itself.',
      inputSchema: object({ chat: string, id: string, emoji: string }, ['chat', 'id', 'emoji']),
      annotations: { readOnlyHint: false, openWorldHint: true },
      _meta: bound('chat.react'),
    },
    async ({ chat, id, emoji }) => {
      own(chat)
      await link.react(chat, id, emoji)
      return answer('Done.')
    },
  )

  tool(
    'link',
    {
      description: 'Link Alexia to the owner’s WhatsApp with a pairing code.',
      annotations: { readOnlyHint: false, destructiveHint: false, openWorldHint: true },
    },
    async () => {
      await link.link((await alexia.settings()).phone)
      return answer('The pairing code is shown under State. Type it on your phone.')
    },
  )

  tool(
    'unlink',
    {
      description: 'Unlink Alexia from the owner’s WhatsApp and delete the link’s keys.',
      annotations: { readOnlyHint: false, destructiveHint: true, openWorldHint: true },
    },
    async () => {
      await link.unlink()
      return answer('Unlinked.')
    },
  )
}

/** Message ids already handled or sent by us, kept for 7 days. */
export function seenIn(storage, now = Date.now) {
  return {
    has: async (id) => (await storage.count('seen', { message: id })) > 0,
    add: async (id) => {
      await storage.delete('seen', { at: { lt: now() - SEEN_MS } })
      await storage.insert('seen', { message: id, at: now() })
    },
  }
}

if (isEntry()) {
  // The libraries under Baileys print to stdout (the wire), session keys included.
  console.log = console.info = console.debug = console.warn = () => {}
  const alexia = plugin()
  const link = createLink({
    ownDir: async () => (await alexia.host()).paths.ownDir,
    seen: seenIn(alexia.storage),
    status: (text) => alexia.status('status', text),
  })
  register(alexia, link)
  await alexia.start()
  log.info(`${alexia.manifest.name} is ready`)
  void link.start()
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
