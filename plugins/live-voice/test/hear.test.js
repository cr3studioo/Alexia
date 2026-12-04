// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { createHearing } from '../hear.js'

const WAIT = 20_000
const SRC = 'hub'
const quiet = { info() {}, warn() {}, error() {} }

// What a chunk of "sound" means to the fake spotter: its first sample.
const WAKE = 1000
const STOP = 2000
const LAST = 3000
const chunk = (marker = 0, length = 320) => {
  const out = new Int16Array(length)
  out[0] = marker
  return out
}
const speech = () => Float32Array.from({ length: 1600 }, (_, i) => Math.sin(i / 10) / 2)

async function until(check, what) {
  const end = Date.now() + WAIT
  while (Date.now() < end) {
    if (check()) return
    await new Promise((resolve) => setTimeout(resolve, 5))
  }
  throw new Error(`timed out waiting for ${what}`)
}
const settle = () => new Promise((resolve) => setTimeout(resolve, 100))

/** Hearing over fakes: a VAD and a spotter the test drives, a recogniser that answers from `say`. */
function rig({ settings = {}, who = 'unknown', enrolled = false } = {}) {
  const sent = []
  const state = {
    sent,
    segments: [], // what the VAD will hand over next
    speaking: false,
    vadFed: 0,
    kwsFed: 0,
    say: { text: 'turn on the lights', lang: 'en' }, // an answer, or a function that gives the next one
    transcribed: 0,
    who,
    enrolled,
    offered: [],
    clock: 1_000_000,
  }
  const vad = {
    accept() {
      state.vadFed++
    },
    segments: () => state.segments.splice(0),
    speaking: () => state.speaking,
    reset() {},
  }
  const kws = {
    accept(samples) {
      state.kwsFed++
      return { [WAKE]: 'wake', [STOP]: 'stop', [LAST]: 'last' }[Math.round(samples[0] * 32768)] ?? null
    },
  }
  const stt = {
    gpu() {},
    start: async () => {},
    stop() {},
    async transcribe() {
      state.transcribed++
      return typeof state.say === 'function' ? state.say() : state.say
    },
  }
  const speaker = {
    enrolled: () => state.enrolled,
    who: async () => state.who,
    offer: (pcm, text) => void state.offered.push(text),
  }
  state.hear = createHearing({
    paths: {},
    settings: async () => ({ wake_phrase: 'hey alexia', wake_threshold: 0.25, ...settings }),
    speaker,
    send: (line) => void sent.push(line),
    log: quiet,
    deps: { createVad: () => vad, createSpotter: () => kws, createStt: () => stt, now: () => state.clock },
  })
  state.kinds = () => sent.map((line) => line.t)
  return state
}

test('wake_then_speech_is_heard', async () => {
  const r = rig()
  r.hear.open(SRC, 'converse')
  r.hear.audio(SRC, chunk(WAKE))
  await until(() => r.kinds().includes('wake'), 'wake')
  r.segments.push(speech())
  r.hear.audio(SRC, chunk())
  await until(() => r.kinds().includes('heard'), 'heard')
  expect(r.sent).toEqual([
    { t: 'wake', src: SRC },
    { t: 'heard', src: SRC, text: 'turn on the lights', lang: 'en', speaker: 'unknown' },
  ])
  expect(r.offered).toEqual(['turn on the lights'])

  // One utterance per wake: the next speech needs the wake word again.
  r.segments.push(speech())
  r.hear.audio(SRC, chunk())
  await settle()
  expect(r.kinds().filter((t) => t === 'heard')).toHaveLength(1)
})

test('speech_without_wake_is_not_heard', async () => {
  const r = rig()
  r.hear.open(SRC, 'converse')
  r.segments.push(speech())
  r.hear.audio(SRC, chunk())
  r.hear.audio(SRC, chunk())
  await settle()
  expect(r.sent).toEqual([])
  expect(r.transcribed).toBe(0)
  expect(r.kwsFed).toBe(2)
  expect(r.vadFed).toBe(0)
})

test('partials_while_speaking', async () => {
  const r = rig()
  r.say = { text: 'turn on', lang: 'en' }
  r.hear.open(SRC, 'converse')
  r.hear.audio(SRC, chunk(WAKE))
  await until(() => r.kinds().includes('wake'), 'wake')
  r.speaking = true
  // 800 ms of sound in one chunk is past the 700 ms a partial waits for.
  r.hear.audio(SRC, chunk(0, 12_800))
  await until(() => r.kinds().includes('partial'), 'partial')
  expect(r.sent.at(-1)).toEqual({ t: 'partial', src: SRC, text: 'turn on' })
  r.speaking = false
})

test('stop_while_playing_barges', async () => {
  const r = rig()
  r.hear.open(SRC, 'converse')
  r.hear.playing(SRC, true)
  r.hear.audio(SRC, chunk(STOP))
  await until(() => r.kinds().includes('barge'), 'barge')
  expect(r.sent).toEqual([{ t: 'barge', src: SRC }])
})

test('stop_when_not_playing_does_nothing', async () => {
  const r = rig()
  r.hear.open(SRC, 'converse')
  r.hear.audio(SRC, chunk(STOP))
  await settle()
  expect(r.sent).toEqual([])
})

test('wake_while_playing_barges', async () => {
  const r = rig()
  r.hear.open(SRC, 'converse')
  r.hear.playing(SRC, true)
  r.hear.audio(SRC, chunk(WAKE))
  await until(() => r.kinds().includes('barge'), 'barge')
  // Then what she is told is heard, even though her voice is still marked as playing.
  r.segments.push(speech())
  r.hear.audio(SRC, chunk())
  await until(() => r.kinds().includes('heard'), 'heard')
  expect(r.kinds()).toEqual(['barge', 'heard'])
})

test('speech_while_playing_is_not_heard', async () => {
  const r = rig()
  r.hear.open(SRC, 'converse')
  r.hear.audio(SRC, chunk(WAKE))
  await until(() => r.kinds().includes('wake'), 'wake')
  r.hear.playing(SRC, true)
  r.segments.push(speech())
  r.hear.audio(SRC, chunk())
  await settle()
  expect(r.kinds()).toEqual(['wake'])
  expect(r.transcribed).toBe(0)
})

test('follow_listens_without_wake', async () => {
  const r = rig()
  r.hear.open(SRC, 'converse')
  r.hear.follow(SRC, 60_000)
  r.segments.push(speech())
  r.hear.audio(SRC, chunk())
  await until(() => r.kinds().includes('heard'), 'heard')
  // Still following: a second utterance is heard too, with no wake word.
  r.segments.push(speech())
  r.hear.audio(SRC, chunk())
  await until(() => r.kinds().filter((t) => t === 'heard').length === 2, 'second heard')
  expect(r.kinds()).not.toContain('wake')

  r.hear.follow(SRC, 0)
  r.segments.push(speech())
  r.hear.audio(SRC, chunk())
  await settle()
  expect(r.kinds().filter((t) => t === 'heard')).toHaveLength(2)

  // And it ends by itself when the time passes.
  r.hear.follow(SRC, 1000)
  await settle()
  r.clock += 2000
  r.segments.push(speech())
  r.hear.audio(SRC, chunk())
  await settle()
  expect(r.kinds().filter((t) => t === 'heard')).toHaveLength(2)
})

test('captions_mode_never_wakes', async () => {
  const r = rig({ who: 'owner', enrolled: true })
  r.hear.open(SRC, 'captions')
  r.hear.audio(SRC, chunk(WAKE))
  r.segments.push(speech())
  r.hear.audio(SRC, chunk())
  await until(() => r.kinds().includes('heard'), 'heard')
  expect(r.kinds()).toEqual(['heard'])
  expect(r.sent[0]).toEqual({ t: 'heard', src: SRC, text: 'turn on the lights', lang: 'en', speaker: 'unknown' })
  expect(r.kwsFed).toBe(0)

  // Every stretch of speech is captioned, with no wake word in between.
  r.segments.push(speech())
  r.hear.audio(SRC, chunk())
  await until(() => r.kinds().filter((t) => t === 'heard').length === 2, 'second caption')
})

test('blank_transcripts_dropped', async () => {
  const r = rig()
  const answers = ['[BLANK_AUDIO]', '  ', '(silence)', '*music*', ' . ', '', 'hello there']
  r.say = () => ({ text: answers.shift(), lang: 'en' })
  r.hear.open(SRC, 'converse')
  r.hear.follow(SRC, 60_000)
  for (let i = 0; i < answers.length; i++) {
    r.segments.push(speech())
    r.hear.audio(SRC, chunk())
  }
  await until(() => r.kinds().includes('heard'), 'heard')
  expect(r.sent).toEqual([{ t: 'heard', src: SRC, text: 'hello there', lang: 'en', speaker: 'unknown' }])
  expect(r.transcribed).toBe(7)
})

test('language_passes_through', async () => {
  const r = rig()
  r.say = { text: 'rozsviť světlo', lang: 'cs' }
  r.hear.open(SRC, 'converse')
  r.hear.follow(SRC, 60_000)
  r.segments.push(speech())
  r.hear.audio(SRC, chunk())
  await until(() => r.kinds().includes('heard'), 'heard')
  expect(r.sent[0]).toMatchObject({ t: 'heard', text: 'rozsviť světlo', lang: 'cs' })
})

test('stranger_wake_dropped_when_only_owner', async () => {
  const r = rig({ settings: { only_owner_wakes: true }, who: 'other', enrolled: true })
  r.hear.open(SRC, 'converse')
  r.hear.audio(SRC, chunk(WAKE))
  r.segments.push(speech())
  r.hear.audio(SRC, chunk())
  await settle()
  expect(r.sent).toEqual([])

  // The owner can still wake her straight after.
  r.who = 'owner'
  r.hear.audio(SRC, chunk(WAKE))
  await until(() => r.kinds().includes('wake'), 'wake')
  r.segments.push(speech())
  r.hear.audio(SRC, chunk())
  await until(() => r.kinds().includes('heard'), 'heard')
  expect(r.sent[1]).toMatchObject({ t: 'heard', speaker: 'owner' })
})

test('missing_models_say_so_once', async () => {
  const sent = []
  const hear = createHearing({
    paths: {},
    settings: async () => ({}),
    speaker: { enrolled: () => false, who: async () => 'unknown', offer() {} },
    send: (line) => void sent.push(line),
    log: quiet,
    deps: {
      createVad() {
        throw new Error('Cannot find module sherpa-onnx-node')
      },
    },
  })
  hear.open('hub', 'converse')
  hear.open('other', 'captions')
  hear.audio('hub', chunk())
  await settle()
  expect(sent).toEqual([{ t: 'error', text: 'Speech recognition isn’t installed on this PC yet.' }])
})
