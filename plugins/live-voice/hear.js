// SPDX-License-Identifier: AGPL-3.0-only
import { createStt } from './stt.js'
import { createVad } from './vad.js'
import { createSpotter } from './wake.js'
import { fromFloat32, toFloat32 } from './wav.js'

const PARTIAL_EVERY = 11_200 // 700 ms of 16 kHz sound
const AROUND_WAKE = 24_000 // 1.5 s
const NOT_INSTALLED = 'Speech recognition isn’t installed on this PC yet.'

/** "[BLANK_AUDIO]", "(silence)", "*music*", or nothing but punctuation: whisper saying there was nothing. */
const blank = (text) => !/[\p{L}\p{N}]/u.test(text) || /^\s*[[(*][^\])*]*[\])*]\s*$/.test(text)

const concat = (chunks) => {
  const out = new Float32Array(chunks.reduce((sum, chunk) => sum + chunk.length, 0))
  let at = 0
  for (const chunk of chunks) {
    out.set(chunk, at)
    at += chunk.length
  }
  return out
}

/** The last `AROUND_WAKE` samples of `old` followed by `pcm`. */
function tail(old, pcm) {
  const all = new Int16Array(old.length + pcm.length)
  all.set(old)
  all.set(pcm, old.length)
  return all.length > AROUND_WAKE ? all.slice(all.length - AROUND_WAKE) : all
}

/**
 * Hearing: for each open source, speech is found (VAD), the wake phrase and "stop" are spotted
 * (KWS), and what follows is recognised by whisper. Sound is only ever held in memory.
 *
 * Per source: `{mode, vad, kws, state, buffer}` (`state` is `idle` or `woken`; `buffer` the last
 * 1.5 s), plus what the rest needs. Audio for a source is handled in order, one chunk at a time;
 * recognition runs beside it and never holds it up. `deps` are seams for tests.
 */
export function createHearing({ paths, settings, speaker, send, log, deps = {} }) {
  const makeVad = deps.createVad ?? createVad
  const makeSpotter = deps.createSpotter ?? createSpotter
  const makeStt = deps.createStt ?? createStt
  const now = deps.now ?? Date.now
  const sources = new Map()
  let gpuAllowed = true
  let broken = false
  let stt

  function fail(error) {
    log?.warn?.(`speech recognition could not start: ${error.message}`)
    if (broken) return
    broken = true
    send({ t: 'error', text: NOT_INSTALLED })
  }

  async function recogniser() {
    if (!stt) {
      const set = await settings()
      stt = makeStt(paths, { model: set.stt_model ?? 'large-v3-turbo', log })
      stt.gpu(gpuAllowed)
      void stt.start()
    }
    return stt
  }

  async function init(s) {
    try {
      const set = await settings()
      s.vad = makeVad(paths)
      if (s.mode === 'converse') {
        s.kws = makeSpotter(paths, { phrase: String(set.wake_phrase ?? 'hey alexia'), threshold: Number(set.wake_threshold ?? 0.25) })
        s.onlyOwner = set.only_owner_wakes === true
      }
      await recogniser()
    } catch (error) {
      fail(error)
      s.dead = true
    }
  }

  const listening = (s) => s.state === 'woken' || now() < s.followUntil

  /** Recognise one stretch of speech and say what was heard, in order with the source's other finals. */
  function final(s, src, segment, gate) {
    s.finals = s.finals
      .then(async () => {
        if (!(await gate)) return
        const pcm = fromFloat32(segment)
        const { text, lang } = await (await recogniser()).transcribe(pcm)
        if (s.closed || blank(text)) return
        const converse = s.mode === 'converse'
        const who = converse ? await speaker.who(pcm) : 'unknown'
        if (s.closed) return
        send({ t: 'heard', src, text, lang, speaker: who })
        if (converse) speaker.offer(pcm, text)
      })
      .catch(() => log?.warn?.('a stretch of speech could not be recognised'))
  }

  function partial(s, src) {
    if (s.partialBusy || s.growing.length === 0) return
    const epoch = s.epoch
    const pcm = fromFloat32(concat(s.growing))
    s.partialBusy = true
    recogniser()
      .then((r) => r.transcribe(pcm))
      .then(({ text }) => {
        if (!s.closed && s.epoch === epoch && !blank(text)) send({ t: 'partial', src, text })
      })
      .catch(() => {})
      .finally(() => {
        s.partialBusy = false
      })
  }

  /** A wake by someone who is not the owner is dropped, when only the owner may wake her. */
  function wake(s, src) {
    s.state = 'woken'
    s.vad.reset?.()
    const check =
      s.onlyOwner && speaker.enrolled()
        ? Promise.resolve(speaker.who(s.buffer)).then((who) => who !== 'other', () => true)
        : Promise.resolve(true)
    s.gate = check
    void check.then((ok) => {
      if (s.closed) return
      if (ok) send({ t: 'wake', src })
      else if (s.gate === check) s.state = 'idle'
    })
  }

  function barge(s, src) {
    s.barged = true
    s.state = 'woken'
    s.gate = Promise.resolve(true)
    s.vad.reset?.()
    s.growing = []
    s.epoch++
    send({ t: 'barge', src })
  }

  function handle(s, src, pcm) {
    const samples = toFloat32(pcm)
    s.buffer = tail(s.buffer, pcm)

    if (s.mode === 'converse') {
      const hit = s.kws.accept(samples)
      if (s.playing && !s.barged) {
        if (hit === 'wake' || hit === 'stop' || (hit === 'last' && now() < s.followUntil)) barge(s, src)
        return
      }
      if (hit === 'wake' && !listening(s)) wake(s, src)
      // Not listening: nothing here is for her, so the VAD never sees it.
      if (!listening(s)) return
    }

    s.vad.accept(samples)
    if (s.vad.speaking()) {
      s.growing.push(samples)
      s.sinceLast += samples.length
      if (s.sinceLast >= PARTIAL_EVERY) {
        s.sinceLast = 0
        partial(s, src)
      }
    }
    for (const segment of s.vad.segments()) {
      s.growing = []
      s.sinceLast = 0
      s.epoch++
      if (s.mode === 'captions') {
        final(s, src, segment, Promise.resolve(true))
      } else if (listening(s)) {
        final(s, src, segment, s.gate)
        if (now() >= s.followUntil) s.state = 'idle'
      }
    }
  }

  /** Runs `job` after everything already queued for this source. */
  const later = (s, job) => {
    s.chain = s.chain.then(job).catch(() => log?.warn?.('a piece of sound could not be handled'))
  }

  return {
    open(src, mode) {
      if (broken || sources.has(src)) return
      const s = {
        mode: mode === 'captions' ? 'captions' : 'converse',
        vad: undefined,
        kws: undefined,
        state: 'idle',
        buffer: new Int16Array(0),
        playing: false,
        barged: false,
        followUntil: 0,
        onlyOwner: false,
        gate: Promise.resolve(true),
        growing: [],
        sinceLast: 0,
        epoch: 0,
        partialBusy: false,
        finals: Promise.resolve(),
        closed: false,
        dead: false,
        chain: Promise.resolve(),
      }
      // Everything for this source waits on its setup, so early audio is neither lost nor reordered.
      // ponytail: the queue is unbounded while a source starts, which is well under a second.
      s.chain = init(s)
      sources.set(src, s)
    },
    audio(src, pcm) {
      const s = sources.get(src)
      if (s)
        later(s, () => {
          if (!s.dead && !s.closed) handle(s, src, pcm)
        })
    },
    close(src) {
      const s = sources.get(src)
      if (!s) return
      s.closed = true
      sources.delete(src)
    },
    playing(src, on) {
      const s = sources.get(src)
      if (s)
        later(s, () => {
          s.playing = on === true
          s.barged = false
          if (s.playing && !s.dead) {
            s.vad.reset?.()
            s.growing = []
            s.state = 'idle'
          }
        })
    },
    follow(src, ms) {
      const s = sources.get(src)
      if (s)
        later(s, () => {
          s.followUntil = ms > 0 ? now() + ms : 0
          if (!(ms > 0)) s.state = 'idle'
        })
    },
    gpu(allowed) {
      gpuAllowed = allowed === true
      stt?.gpu(gpuAllowed)
    },
    langs() {
      return ['en', 'cs']
    },
    stop() {
      for (const s of sources.values()) s.closed = true
      sources.clear()
      stt?.stop()
    },
  }
}
