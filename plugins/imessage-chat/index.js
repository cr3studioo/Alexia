// SPDX-License-Identifier: AGPL-3.0-only
import { realpathSync } from 'node:fs'
import { readFile, stat } from 'node:fs/promises'
import { homedir } from 'node:os'
import { join, resolve, sep } from 'node:path'
import { pathToFileURL } from 'node:url'
import { fromJsonSchema, log, plugin } from '@alexia/sdk'
import { createEchoes, FULL_DISK_ACCESS, LAST_QUERY, lastRowid, parseHandles, parseRows, queryAfter, runQuery } from './db.js'
import { canSendTo, REFUSAL, send } from './send.js'

/**
 * iMessage, the owner's own self-chat only (D217). `poll` and `send` are for the hub's bridge.
 * Message text and handles are never logged.
 */

const EVERY_MS = 2000
const MAX_BYTES = 10 * 1024 * 1024
const NOT_A_MAC = 'iMessage works only on a Mac.'
const NO_HANDLES = 'Add your own phone number or Apple ID in the iMessage settings.'

const alexia = plugin()
const echoes = createEchoes()
const str = { type: 'string' }
let said

const report = async (value) => {
  if (value === said) return
  said = value
  await alexia.status('status', value).catch(() => {})
}

const pause = (ms, signal) =>
  new Promise((done) => {
    if (signal?.aborted) return done()
    const end = () => {
      clearTimeout(timer)
      signal?.removeEventListener('abort', end)
      done()
    }
    const timer = setTimeout(end, ms)
    signal?.addEventListener('abort', end)
  })

const handles = async () => parseHandles((await alexia.settings()).handles)

/** The attachments that are really inside Messages' own folder and small enough. */
async function load(files) {
  const inside = join(homedir(), 'Library', 'Messages') + sep
  const loaded = []
  for (const { name, mime, path } of files) {
    try {
      if (!resolve(path).startsWith(inside) || (await stat(path)).size > MAX_BYTES) continue
      loaded.push({ name, mime, data: (await readFile(path)).toString('base64') })
    } catch {
      log.warn('an attachment could not be read')
    }
  }
  return loaded
}

/** What arrived since the last look. The first look only notes where the history ends. */
async function look(own) {
  const before = await alexia.storage.get('last_rowid')
  if (!Number.isSafeInteger(before)) {
    const [{ last }] = JSON.parse(await runQuery(LAST_QUERY))
    await alexia.storage.set('last_rowid', last)
    return []
  }
  const json = await runQuery(queryAfter(before))
  const messages = []
  for (const message of parseRows(json, own)) {
    if (!echoes.take(message)) continue
    const said = { ...message, files: await load(message.files) }
    delete said.fromMe
    messages.push(said)
  }
  const after = lastRowid(json, before)
  if (after !== before) await alexia.storage.set('last_rowid', after)
  return messages
}

async function poll(waitMs, signal) {
  const until = Date.now() + waitMs
  const own = await handles()
  if (process.platform !== 'darwin' || own.length === 0) {
    // wait first, or the hub would poll in a tight loop
    await pause(waitMs, signal)
    if (process.platform !== 'darwin') throw new Error(NOT_A_MAC)
    await report(NO_HANDLES)
    return []
  }
  while (!signal?.aborted) {
    let messages
    try {
      messages = await look(own)
      await report('Reading')
    } catch (error) {
      await report(error.message === FULL_DISK_ACCESS ? 'Waiting for Full Disk Access' : 'Messages could not be read')
      await pause(until - Date.now(), signal)
      throw error
    }
    if (messages.length > 0 || Date.now() >= until) return messages
    await pause(Math.min(EVERY_MS, until - Date.now()), signal)
  }
  return []
}

function tool(name, description, properties, required, annotations, meta, run) {
  alexia.tool(
    name,
    {
      description,
      inputSchema: fromJsonSchema({ type: 'object', properties, required }),
      annotations,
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

tool(
  'poll',
  'New messages in your iMessage chat with yourself. The hub calls this itself.',
  { waitMs: { type: 'integer', minimum: 0, maximum: 25000 } },
  ['waitMs'],
  { readOnlyHint: true },
  { 'alexia/service': 'imessage' },
  async ({ waitMs }, ctx) => {
    const messages = await poll(Math.min(25_000, Math.max(0, waitMs)), ctx?.mcpReq?.signal)
    return { text: `${String(messages.length)} new messages.`, data: { messages } }
  },
)

tool(
  'send',
  'Write in your own iMessage chat with yourself. Any other chat is refused. The hub calls this itself.',
  { chat: str, text: str },
  ['chat', 'text'],
  { readOnlyHint: false, destructiveHint: false, openWorldHint: true },
  {},
  async ({ chat, text }) => {
    if (process.platform !== 'darwin') throw new Error(NOT_A_MAC)
    const own = await handles()
    if (!canSendTo(chat, own)) throw new Error(REFUSAL)
    if (!text.trim()) throw new Error('There is nothing to send.')
    const failed = echoes.sending(text)
    try {
      return { text: 'Sent.', data: await send(chat, text, undefined, own) }
    } catch (error) {
      failed()
      throw error
    }
  },
)

if (isEntry()) {
  await alexia.start()
  if (process.platform !== 'darwin') void report(NOT_A_MAC)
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

export default alexia
