// SPDX-License-Identifier: AGPL-3.0-only
import { spawn } from 'node:child_process'
import { realpathSync } from 'node:fs'
import { readFile, rm, stat } from 'node:fs/promises'
import { basename, join } from 'node:path'
import { createInterface } from 'node:readline'
import { pathToFileURL } from 'node:url'
import { fromJsonSchema, log, plugin } from '@alexia/sdk'
import QRCode from 'qrcode'
import { createFetcher, needed } from './fetch.js'
import { createRpc } from './rpc.js'
import { attachmentsOf, canSendTo, isNoteToSelf, toChatIn } from './self.js'

/**
 * Signal: the owner's own Note to Self, through signal-cli linked as a secondary device. Numbers,
 * message text and the link address are never logged.
 */

const MAX_BYTES = 10 * 1024 * 1024
const MAX_FILES = 10
const OWN_ONLY = 'I only write in your own Signal Note to Self.'
const NOT_CONNECTED = 'Signal is not connected. Install and link it in its settings.'
const NOT_INSTALLED = 'signal-cli is not installed yet. Press Install first.'

const alexia = plugin()
const str = { type: 'string' }

let rpc
let account
let connecting = Promise.resolve()
let linking
let ownDir
let fetcher

const report = (key, value) => alexia.status(key, value).catch(() => {})

async function files() {
  if (!fetcher) {
    ownDir = (await alexia.host()).paths.ownDir
    fetcher = createFetcher(ownDir)
  }
  return fetcher
}

/** How to run signal-cli: its jars on the downloaded Java, with its keys in our own folder. */
async function program() {
  const f = await files()
  const names = needed()
  if (!f.ready(names)) throw new Error(NOT_INSTALLED)
  const jre = f.path(names[1])
  const home = process.platform === 'darwin' ? join(jre, 'Contents', 'Home') : jre
  const data = join(ownDir, 'data')
  return {
    data,
    command: join(home, 'bin', process.platform === 'win32' ? 'java.exe' : 'java'),
    // java directly, not signal-cli's .bat or shell script: no shell, no quoting
    args: ['--enable-native-access=ALL-UNNAMED', '-classpath', join(f.path('signal-cli'), 'lib', '*'), 'org.asamk.signal.Main', '--config', data],
    env: { ...process.env, JAVA_HOME: home },
  }
}

/**
 * The `ChatIn` for an envelope. signal-cli saves the attachments of everything the account
 * receives, so each one is deleted here, read first only if it is from Note to Self.
 */
async function read(envelope, data) {
  const mine = isNoteToSelf(envelope, account)
  const found = []
  for (const attachment of attachmentsOf(envelope)) {
    if (!attachment.id) continue
    const path = join(data, 'attachments', basename(attachment.id))
    try {
      if (mine && found.length < MAX_FILES && (await stat(path)).size <= MAX_BYTES) {
        found.push({
          name: attachment.filename ?? basename(attachment.id),
          mime: attachment.contentType ?? 'application/octet-stream',
          data: (await readFile(path)).toString('base64'),
        })
      }
    } catch {
      log.warn('an attachment could not be read')
    }
    await rm(path, { force: true }).catch(() => {})
  }
  return toChatIn(envelope, account, found)
}

/** Starts `jsonRpc` if the plugin is installed and linked, and says where things stand. */
async function start() {
  if (rpc || linking) return
  const f = await files()
  if (!f.ready(needed())) return report('status', '■ Not installed')
  account = await alexia.storage.get('account')
  if (!account) return report('status', '■ Not linked')
  const { command, args, env, data } = await program()
  const up = `● Linked as ••••${account.slice(-3)}`
  rpc = createRpc({
    command,
    args: [...args, '-a', account, '--output=json', 'jsonRpc'],
    env,
    account,
    log,
    read: (envelope) => read(envelope, data),
    onState: (running) => void report('status', running ? up : '▲ Signal stopped; trying again'),
  })
  rpc.start()
  await report('status', up)
}

/** One at a time, so two callers never start two signal-cli on one folder. */
const connect = () => (connecting = connecting.then(start).catch(() => log.warn('could not connect to Signal')))

async function install(ctx) {
  const f = await files()
  const names = needed()
  if (!f.ready(names)) {
    await report('status', '▲ Downloading')
    try {
      await f.fetch(names, (done, total, message) => alexia.progress(ctx, done, total, message))
    } finally {
      await report('status', f.ready(names) ? '■ Not linked' : '■ Not installed')
    }
  }
  await connect()
  return 'signal-cli and Java are on this computer.'
}

/** Runs `signal-cli link`, shows its address as a QR code, and connects once the phone has scanned it. */
async function link() {
  if (await alexia.storage.get('account')) return 'Already linked. Unlink first to link again.'
  if (linking) return 'A code is already waiting in the pane. Press Unlink to start over.'
  const { command, args, env } = await program()
  const child = spawn(command, [...args, 'link', '-n', 'Alexia'], { env, stdio: ['ignore', 'pipe', 'pipe'], windowsHide: true })
  linking = child
  child.stderr.resume()
  child.on('error', () => {})
  let linked
  let drawn = Promise.resolve()
  const code = new Promise((resolve, reject) => {
    createInterface({ input: child.stdout }).on('line', (line) => {
      const said = line.trim()
      linked = said.match(/^Associated with: (\+\d+)$/)?.[1] ?? linked
      if (!said.startsWith('sgnl://linkdevice')) return
      drawn = QRCode.toString(said, { type: 'utf8' }).then(async (qr) => {
        if (linking !== child) return
        await report('link_qr', qr)
        await report('status', '▲ Scan the code with Signal on your phone')
        resolve(qr)
      }, reject)
    })
    child.on('close', () => {
      reject(new Error('Signal gave no link code. Check the connection and try again.'))
      void finish()
    })
  })

  async function finish() {
    await drawn
    // unlink cleared it: whatever this attempt did is thrown away
    if (linking !== child) return
    linking = undefined
    await report('link_qr', '')
    try {
      if (linked) await alexia.storage.set('account', linked)
      await connect()
    } catch {
      log.warn('could not connect after linking')
    }
  }

  return `On your phone: Signal, Settings, Linked devices, +. Then scan:\n${await code}`
}

async function unlink() {
  await files()
  const child = linking
  linking = undefined
  if (child && child.exitCode === null) {
    const gone = new Promise((resolve) => child.once('close', resolve))
    child.kill()
    await gone
  }
  await connecting
  await rpc?.stop()
  rpc = undefined
  account = undefined
  await rm(join(ownDir, 'data'), { recursive: true, force: true, maxRetries: 5 })
  await alexia.storage.remove('account')
  await report('link_qr', '')
  await report('status', '■ Not linked')
  return 'Unlinked here. Also remove "Alexia" in Signal on your phone, under Linked devices.'
}

function tool(name, description, properties, required, run, { meta, annotations } = {}) {
  alexia.tool(
    name,
    {
      description,
      inputSchema: fromJsonSchema({ type: 'object', properties, required }),
      annotations: { readOnlyHint: false, destructiveHint: false, openWorldHint: true, ...annotations },
      ...(meta && { _meta: meta }),
    },
    async (args, ctx) => {
      try {
        const { text, data } = await run(args ?? {}, ctx)
        return { content: [{ type: 'text', text }], ...(data && { structuredContent: data }) }
      } catch (error) {
        return { isError: true, content: [{ type: 'text', text: error.message }] }
      }
    },
  )
}

const bound = (name, more) => ({ 'alexia/provides': [`chat.${name}`], 'alexia/hub-only': true, ...more })

tool(
  'poll',
  'New messages in your Signal Note to Self. The hub calls this itself.',
  { waitMs: { type: 'integer', minimum: 0, maximum: 25000 } },
  ['waitMs'],
  async ({ waitMs }, ctx) => {
    // not connected still waits, or the hub would poll in a tight loop
    if (!rpc) await new Promise((resolve) => setTimeout(resolve, waitMs))
    const messages = rpc ? await rpc.queue.take(waitMs, ctx?.mcpReq?.signal) : []
    return { text: `${String(messages.length)} new messages.`, data: { messages } }
  },
  { meta: bound('poll', { 'alexia/service': 'signal' }), annotations: { readOnlyHint: true, openWorldHint: false } },
)

tool(
  'send',
  'Write in your own Signal Note to Self. The hub calls this itself.',
  {
    chat: str,
    text: str,
    files: { type: 'array', items: { type: 'object', properties: { name: str, mime: str, data: str }, required: ['name', 'data'] } },
    voice: { type: 'boolean' },
    replyTo: str,
  },
  ['chat', 'text'],
  async ({ chat, text, files: out = [], voice }) => {
    if (!rpc) throw new Error(NOT_CONNECTED)
    if (!canSendTo(chat, account)) throw new Error(OWN_ONLY)
    if (!text && out.length === 0) throw new Error('There is nothing to send.')
    // `;` and `,` would end the name early inside a data URI
    const attachments = out.map((file) => `data:${file.mime || 'application/octet-stream'};filename=${file.name.replace(/[;,]/g, '_')};base64,${file.data}`)
    const result = await rpc.send({ message: text, attachments, voice })
    return { text: 'Sent.', data: { id: String(result?.timestamp) } }
  },
  { meta: bound('send') },
)

tool('install', 'Download signal-cli and the Java it runs on.', {}, [], async (_args, ctx) => ({ text: await install(ctx) }))
tool('link', 'Link to your Signal as a second device, with a code you scan.', {}, [], async () => ({ text: await link() }))
tool('unlink', 'Forget the link to your Signal and delete its keys from this computer.', {}, [], async () => ({ text: await unlink() }), {
  annotations: { destructiveHint: true },
})

if (isEntry()) {
  await alexia.start()
  void report('link_qr', '')
  void connect()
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
