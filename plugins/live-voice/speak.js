// SPDX-License-Identifier: AGPL-3.0-only
import { createLocalTts } from './tts.js'
import { base64FromPcm } from './wav.js'

const CHUNK_SECONDS = 0.5
const clamp = (n) => Math.min(2, Math.max(0.5, n))

/** Emoji, joiners, variation selectors and control characters: nothing a voice can read. */
const UNREADABLE = /\p{Extended_Pictographic}|\p{Emoji_Modifier}|\u200d|\ufe0e|\ufe0f|\u20e3|\p{Cc}/gu
const readable = (text) => text.replace(UNREADABLE, ' ').replace(/\s+/g, ' ').trim()

/** The first 16-bit (or float) PCM of a WAV file, as mono Int16 samples; undefined when it is not one. */
export function decodeWav(bytes) {
  if (bytes.length < 44 || bytes.toString('latin1', 0, 4) !== 'RIFF' || bytes.toString('latin1', 8, 12) !== 'WAVE') return undefined
  let format
  for (let at = 12; at + 8 <= bytes.length; ) {
    const name = bytes.toString('latin1', at, at + 4)
    const size = bytes.readUInt32LE(at + 4)
    const body = at + 8
    if (name === 'fmt ') {
      format = { tag: bytes.readUInt16LE(body), channels: bytes.readUInt16LE(body + 2), rate: bytes.readUInt32LE(body + 4), bits: bytes.readUInt16LE(body + 14) }
    } else if (name === 'data' && format) {
      const { tag, channels, rate, bits } = format
      const width = bits >> 3
      const end = Math.min(bytes.length, body + size)
      const frames = Math.floor((end - body) / (width * channels))
      const float = tag === 3 && bits === 32
      if (!channels || !rate || !(float || (tag === 1 && bits === 16))) return undefined
      const pcm = new Int16Array(frames)
      for (let i = 0; i < frames; i++) {
        const offset = body + i * width * channels
        pcm[i] = float ? Math.round(Math.max(-1, Math.min(1, bytes.readFloatLE(offset))) * 32767) : bytes.readInt16LE(offset)
      }
      return { pcm, rate }
    }
    at = body + size + (size & 1)
  }
  return undefined
}

const languageName = (lang) => {
  try {
    return new Intl.DisplayNames(['en'], { type: 'language' }).of(lang) ?? lang
  } catch {
    return lang
  }
}

/**
 * Speaking. `say` lines are rendered one at a time, in the order they came; each becomes
 * `audio` chunks of at most half a second and one `said`. `tts` is the seam a test replaces.
 */
export function createSpeaking({ paths, settings, capability, send, log, tts = createLocalTts(paths, { log }) }) {
  const queue = []
  let running
  let stopped = false
  const warned = new Set()
  let oggLogged = false

  async function chosen(text, mood) {
    try {
      const answer = await capability('voice.render', { text, format: 'wav', ...(mood ? { mood } : {}) })
      if (!answer || answer.isError) return undefined
      const block = (answer.content ?? []).find((b) => b?.type === 'audio' && typeof b.data === 'string' && String(b.mimeType ?? 'audio/').startsWith('audio/'))
      if (!block) return undefined
      const wav = decodeWav(Buffer.from(block.data, 'base64'))
      if (!wav && !oggLogged) {
        oggLogged = true
        log?.warn?.('the chosen voice did not return WAV; speaking with the local voice instead')
      }
      return wav
    } catch (error) {
      log?.warn?.(`the chosen voice failed (${error.message}); speaking with the local voice instead`)
      return undefined
    }
  }

  async function local(item, text, config) {
    let lang = typeof item.line.lang === 'string' && item.line.lang ? item.line.lang.toLowerCase() : 'en'
    let voice = config[`voice_${lang}`]
    if (!voice) {
      if (!warned.has(lang)) {
        warned.add(lang)
        send({ t: 'error', id: item.id, text: `I don't have a ${languageName(lang)} voice yet, so I used English.` })
      }
      lang = 'en'
      voice = config.voice_en
    }
    const lineSpeed = Number(item.line.speed)
    const speed = clamp((Number.isFinite(lineSpeed) && lineSpeed > 0 ? lineSpeed : 1) * (Number(config.speed) > 0 ? Number(config.speed) : 1))
    return tts.render(text, { lang, voice, speed })
  }

  async function speak(item) {
    const text = readable(String(item.line.text ?? ''))
    if (text) {
      const config = await settings()
      let sound = config.speaker === 'chosen' ? await chosen(text, item.line.mood) : undefined
      if (item.cancelled) return
      try {
        sound ??= await local(item, text, config)
      } catch (error) {
        log?.warn?.(`could not speak: ${error.message}`)
        if (!item.cancelled) send({ t: 'error', id: item.id, text: error.message })
        sound = undefined
      }
      if (item.cancelled) return
      if (sound) {
        const step = Math.max(1, Math.floor(sound.rate * CHUNK_SECONDS))
        for (let at = 0; at < sound.pcm.length; at += step) {
          send({ t: 'audio', id: item.id, pcm: base64FromPcm(sound.pcm.subarray(at, at + step)), rate: sound.rate })
        }
      }
    }
    if (!item.cancelled) send({ t: 'said', id: item.id })
  }

  async function drain() {
    while (queue.length > 0 && !stopped) {
      running = queue.shift()
      try {
        await speak(running)
      } catch (error) {
        log?.error?.(`speaking failed: ${error.message}`)
        if (!running.cancelled) send({ t: 'said', id: running.id })
      }
      running = undefined
    }
  }
  let draining
  const kick = () => {
    draining ??= drain().finally(() => {
      draining = undefined
      if (queue.length > 0 && !stopped) kick()
    })
  }

  return {
    say(line) {
      if (stopped) return
      queue.push({ id: line.id, line, cancelled: false })
      kick()
    },
    hush(id) {
      for (const item of queue.splice(0)) {
        if (id !== undefined && item.id !== id) queue.push(item)
      }
      if (running && (id === undefined || running.id === id)) running.cancelled = true
    },
    stop() {
      stopped = true
      this.hush()
    },
  }
}
