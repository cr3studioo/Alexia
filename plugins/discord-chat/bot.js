// SPDX-License-Identifier: AGPL-3.0-only
/**
 * The Discord side: a gateway connection that queues direct messages and answers only in them.
 * Guild channels are neither read nor written (D217). Message text and the token are never logged.
 */

const MAX_BYTES = 10 * 1024 * 1024
const LIMIT = 2000
const MAX_FILES = 10
// shortcut: oldest messages are dropped past this; raise it if the hub ever stops polling for long.
const MAX_QUEUE = 200
const MAX_TRACKED = 100

export const DM_ONLY = 'I only answer in direct messages.'

/** Pieces of at most `limit` characters, cut at a paragraph, line or word boundary where there is one. */
export function splitText(text, limit = LIMIT) {
  const parts = []
  let rest = String(text)
  while (rest.length > limit) {
    const window = rest.slice(0, limit + 1)
    let cut = window.lastIndexOf('\n\n', limit)
    if (cut <= 0) cut = window.lastIndexOf('\n', limit)
    if (cut <= 0) cut = window.lastIndexOf(' ', limit)
    if (cut <= 0) {
      cut = limit
      // never between the two halves of a surrogate pair
      const code = rest.charCodeAt(cut - 1)
      if (code >= 0xd800 && code <= 0xdbff) cut -= 1
    }
    const part = rest.slice(0, cut).trimEnd()
    if (part) parts.push(part)
    rest = rest.slice(cut).replace(/^\s+/, '')
  }
  if (rest) parts.push(rest)
  return parts
}

async function download(attachment, fetchFile) {
  if (attachment.size > MAX_BYTES) return null
  const response = await fetchFile(attachment.url, { signal: AbortSignal.timeout(30_000) })
  if (!response.ok) return null
  const bytes = Buffer.from(await response.arrayBuffer())
  if (bytes.length > MAX_BYTES) return null
  return {
    name: attachment.name ?? 'file',
    mime: attachment.contentType ?? 'application/octet-stream',
    data: bytes.toString('base64'),
  }
}

/** The `ChatIn` for a direct message from a person, or null for anything else. */
export async function toChatIn(message, { fetchFile = fetch, log, dmType = 1 } = {}) {
  if (message.channel?.type !== dmType || message.author?.bot) return null
  const files = []
  for (const attachment of [...(message.attachments?.values() ?? [])].slice(0, MAX_FILES)) {
    const file = await download(attachment, fetchFile).catch(() => null)
    if (file) files.push(file)
    else log?.warn('an attachment was skipped (over 10 MB or not downloadable)')
  }
  const replyTo = message.reference?.messageId
  return {
    chat: String(message.channelId),
    id: String(message.id),
    fromSelf: false,
    sender: String(message.author.id),
    text: message.content ?? '',
    files,
    at: message.createdTimestamp,
    ...(replyTo && { replyTo: String(replyTo) }),
  }
}

function createQueue() {
  const items = []
  const waiters = new Set()
  return {
    push(item) {
      items.push(item)
      if (items.length > MAX_QUEUE) items.shift()
      for (const wake of waiters) wake()
    },
    /** Everything queued, at once if there is any, else after at most `waitMs`. */
    async take(waitMs, signal) {
      if (items.length === 0 && waitMs > 0 && !signal?.aborted) {
        await new Promise((resolve) => {
          const done = () => {
            clearTimeout(timer)
            waiters.delete(done)
            signal?.removeEventListener('abort', done)
            resolve()
          }
          const timer = setTimeout(done, waitMs)
          waiters.add(done)
          signal?.addEventListener('abort', done)
        })
      }
      // a cancelled poll leaves the messages for the next one
      return signal?.aborted ? [] : items.splice(0)
    },
  }
}

/** `lib` and `fetchFile` are for tests; discord.js is loaded only when a bot is really made. */
export async function createBot({ token, log, lib, fetchFile }) {
  const { Client, GatewayIntentBits, Partials, ChannelType, AttachmentBuilder } = lib ?? (await import('discord.js'))
  const client = new Client({
    intents: [GatewayIntentBits.DirectMessages, GatewayIntentBits.MessageContent],
    partials: [Partials.Channel],
    // nothing she writes may ping anybody
    allowedMentions: { parse: [] },
  })
  const queue = createQueue()
  /** The extra messages a long edit spilled into, by the first message's id. */
  const spill = new Map()
  let order = Promise.resolve()

  client.on('messageCreate', (message) => {
    // chained so a slow download cannot let a later message overtake it
    order = order
      .then(async () => {
        const chatIn = await toChatIn(message, { fetchFile, log, dmType: ChannelType.DM })
        if (chatIn) queue.push(chatIn)
      })
      .catch((error) => log?.warn('could not read a message', error.message))
  })
  client.on('error', (error) => log?.warn('Discord connection error', error.message))

  try {
    await client.login(token)
  } catch (error) {
    await client.destroy()
    throw error
  }

  async function dm(chat) {
    const channel = await client.channels.fetch(String(chat))
    if (channel?.type !== ChannelType.DM) throw new Error(DM_ONLY)
    return channel
  }

  return {
    queue,
    async send(chat, text, { files = [], replyTo } = {}) {
      const channel = await dm(chat)
      const parts = splitText(text ?? '')
      if (parts.length === 0 && files.length === 0) throw new Error('There is nothing to send.')
      const attachments = files.map((file) => new AttachmentBuilder(Buffer.from(file.data, 'base64'), { name: file.name }))
      let first
      for (let i = 0; i < Math.max(parts.length, 1); i += 1) {
        const sent = await channel.send({
          ...(parts[i] && { content: parts[i] }),
          ...(i === 0 && attachments.length > 0 && { files: attachments }),
          ...(i === 0 && replyTo && { reply: { messageReference: String(replyTo), failIfNotExists: false } }),
        })
        first ??= String(sent.id)
      }
      return first
    },
    /** A draft that outgrows 2000 characters continues in further messages, edited along with it. */
    async edit(chat, id, text) {
      const channel = await dm(chat)
      const [head, ...tail] = splitText(text)
      if (head === undefined) throw new Error('There is nothing to write.')
      await (await channel.messages.fetch(String(id))).edit({ content: head })
      const extra = spill.get(String(id)) ?? []
      spill.set(String(id), extra)
      if (spill.size > MAX_TRACKED) spill.delete(spill.keys().next().value)
      for (let i = 0; i < tail.length; i += 1) {
        if (extra[i]) await (await channel.messages.fetch(extra[i])).edit({ content: tail[i] })
        else extra.push(String((await channel.send({ content: tail[i] })).id))
      }
      while (extra.length > tail.length) await (await channel.messages.fetch(extra.pop())).delete()
    },
    async react(chat, id, emoji) {
      const channel = await dm(chat)
      await (await channel.messages.fetch(String(id))).react(emoji)
    },
    async typing(chat) {
      await (await dm(chat)).sendTyping()
    },
    async close() {
      await client.destroy()
    },
  }
}
