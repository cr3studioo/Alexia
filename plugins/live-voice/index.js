// SPDX-License-Identifier: AGPL-3.0-only
import { realpathSync } from 'node:fs'
import { pathToFileURL } from 'node:url'
import { fromJsonSchema, log, plugin } from '@alexia/sdk'
import { createFetcher } from './fetch.js'
import { createHearing } from './hear.js'
import { sessionResult, startServer } from './server.js'
import { createSpeakerId } from './speaker.js'
import { createSpeaking } from './speak.js'

/**
 * Live voice: the engine behind "Hey Alexia". The hub asks for `voice.session`, gets a loopback
 * port and a token, and then hears and speaks over that socket (server.js). This file is only
 * the tools and the wiring; hearing, speaking and who-is-talking are hear.js, speak.js and
 * speaker.js. `sherpa-onnx-node` is loaded by those, lazily, never here.
 *
 * Sound and transcripts are never logged and never written to disk, speaker prints aside.
 */

const alexia = plugin()

const refuse = (text) => ({ isError: true, content: [{ type: 'text', text }] })
const reply = (text, structuredContent) => ({ content: [{ type: 'text', text }], ...(structuredContent && { structuredContent }) })

/** The local voices that exist once their model is downloaded. Kokoro's list is its v1.0 pack. */
const VOICES = {
  en: ['af_heart', 'af_bella', 'af_nicole', 'af_sarah', 'af_sky', 'am_adam', 'am_michael', 'bf_emma', 'bf_isabella', 'bm_george', 'bm_lewis'],
  cs: ['cs_CZ-jirka-medium'],
}
const VOICE_MODEL = { en: 'kokoro-multi-lang', cs: 'piper-cs-jirka' }

/** The model names this machine needs for the settings it has. Whisper's program is a Windows build. */
const needed = (settings) => [
  ...(process.platform === 'win32' ? ['whisper-cuda', 'whisper-cpu'] : []),
  `stt-${settings.stt_model ?? 'large-v3-turbo'}`,
  'silero-vad',
  'kws-gigaspeech',
  'speaker-embedding',
  'kokoro-multi-lang',
  'piper-cs-jirka',
]

let fetcher
let own
async function files() {
  if (!fetcher) {
    own = (await alexia.host()).paths.ownDir
    fetcher = createFetcher(own)
  }
  return fetcher
}

/**
 * What this plugin's settings are, with what `tune_voice` changed laid over them. A plugin
 * cannot write its own settings (only status lines), so tuning is kept in the plugin's store.
 */
async function settings() {
  const tuned = await alexia.storage.get('tuning').catch(() => undefined)
  return { ...(await alexia.settings()), ...(tuned && typeof tuned === 'object' ? tuned : {}) }
}

async function download(ctx) {
  const f = await files()
  const names = needed(await settings())
  if (f.ready(names)) return
  await alexia.status('ready', '▲ Downloading').catch(() => {})
  try {
    await f.fetch(names, (done, total, message) => alexia.progress(ctx, done, total, message))
  } finally {
    await alexia.status('ready', f.ready(names) ? '● Ready' : '■ Not downloaded').catch(() => {})
  }
}

/** One server, one set of modules, made on the first `session` and kept. */
let running
let speaker
function start() {
  running ??= (async () => {
    const f = await files()
    const paths = { own, path: f.path, ready: f.ready }
    let server
    const send = (object) => server?.send(object)
    speaker = createSpeakerId({ paths, storage: alexia.storage, log })
    const hear = createHearing({ paths, settings, speaker, send, log })
    const speak = createSpeaking({ paths, settings, capability: (cap, args) => alexia.capability(cap, args), send, log })
    const wake = String((await settings()).wake_phrase ?? 'hey alexia')
    server = await startServer({ hear, speak, speaker, log, wake })
    return server
  })().catch((error) => {
    running = undefined
    throw error
  })
  return running
}

alexia.tool(
  'session',
  {
    description: 'Open the loopback socket the hub hears and speaks over. The hub calls this itself.',
    inputSchema: fromJsonSchema({ type: 'object', properties: {} }),
    annotations: { readOnlyHint: false, destructiveHint: false, openWorldHint: false },
    _meta: { 'alexia/provides': ['voice.session'], 'alexia/hub-only': true },
  },
  async (_args, ctx) => {
    try {
      await download(ctx)
      const server = await start()
      return sessionResult({ port: server.port, token: server.token() })
    } catch (error) {
      return refuse(error.message)
    }
  },
)

alexia.tool(
  'install',
  {
    description: 'Download the speech models now rather than on first use.',
    inputSchema: fromJsonSchema({ type: 'object', properties: {} }),
    annotations: { readOnlyHint: false, destructiveHint: false, openWorldHint: false },
  },
  async (_args, ctx) => {
    try {
      await download(ctx)
      return reply('The speech models are on this PC.')
    } catch (error) {
      return refuse(error.message)
    }
  },
)

alexia.tool(
  'learn_my_voice',
  {
    description: 'Learn the owner’s voice from the next three things they say, so that only they can wake her if they want that.',
    inputSchema: fromJsonSchema({ type: 'object', properties: {} }),
    annotations: { readOnlyHint: false, destructiveHint: false, openWorldHint: false },
  },
  async () => {
    try {
      await start()
      speaker.startEnrolment()
      return reply('Say three sentences to me, one after another.')
    } catch (error) {
      return refuse(error.message)
    }
  },
)

alexia.tool(
  'forget_my_voice',
  {
    description: 'Forget the owner’s learned voice. Everyone is then “unknown” to her again.',
    inputSchema: fromJsonSchema({ type: 'object', properties: {} }),
    annotations: { readOnlyHint: false, destructiveHint: true, openWorldHint: false },
  },
  async () => {
    try {
      await start()
      speaker.forget()
      return reply('I have forgotten your voice.')
    } catch (error) {
      return refuse(error.message)
    }
  },
)

alexia.tool(
  'tune_voice',
  {
    description: 'Change how she speaks: faster or slower, or another voice for a language. Use for “speak slower” or “use a different voice”.',
    inputSchema: fromJsonSchema({
      type: 'object',
      properties: {
        speed: { type: 'number', minimum: 0.5, maximum: 2, description: 'Speaking speed, 1 is normal.' },
        voice: { type: 'string', description: 'A voice name from `voices`.' },
        lang: { type: 'string', enum: ['en', 'cs'], description: 'The language the voice is for. Defaults to en.' },
      },
    }),
    annotations: { readOnlyHint: false, destructiveHint: false, openWorldHint: false },
  },
  async ({ speed, voice, lang = 'en' } = {}) => {
    try {
      if (!VOICES[lang]) return refuse(`${String(lang)} is not a language she speaks; use en or cs.`)
      const change = {}
      if (speed !== undefined) {
        if (!Number.isFinite(speed)) return refuse('Speed must be a number.')
        change.speed = Math.min(2, Math.max(0.5, Math.round(speed * 10) / 10))
      }
      if (voice !== undefined) {
        if (!VOICES[lang].includes(voice)) return refuse(`${String(voice)} is not a ${lang} voice here; the choices are ${VOICES[lang].join(', ')}.`)
        change[`voice_${lang}`] = voice
      }
      if (Object.keys(change).length === 0) return refuse('Say a speed or a voice to change.')
      const before = await alexia.storage.get('tuning').catch(() => undefined)
      await alexia.storage.set('tuning', { ...(before && typeof before === 'object' ? before : {}), ...change })
      return reply(`Done: ${Object.entries(change).map(([key, value]) => `${key} ${String(value)}`).join(', ')}.`, change)
    } catch (error) {
      return refuse(error.message)
    }
  },
)

alexia.tool(
  'voices',
  {
    description: 'The voices on this PC that she can speak with, by language.',
    inputSchema: fromJsonSchema({ type: 'object', properties: {} }),
    annotations: { readOnlyHint: true, openWorldHint: false },
  },
  async () => {
    try {
      const f = await files()
      const found = Object.fromEntries(Object.entries(VOICES).map(([lang, names]) => [lang, f.ready([VOICE_MODEL[lang]]) ? names : []]))
      const text = Object.entries(found).map(([lang, names]) => `${lang}: ${names.length > 0 ? names.join(', ') : 'not downloaded yet'}`).join('\n')
      return reply(text, found)
    } catch (error) {
      return refuse(error.message)
    }
  },
)

if (isEntry()) {
  await alexia.start()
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
