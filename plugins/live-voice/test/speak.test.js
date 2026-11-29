// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { createSpeaking } from '../speak.js'
import { pcmFromBase64, wavBytes } from '../wav.js'

const WAIT = 20_000
const quiet = { info() {}, warn() {}, error() {} }

async function until(check, what) {
  const end = Date.now() + WAIT
  while (Date.now() < end) {
    if (check()) return
    await new Promise((resolve) => setTimeout(resolve, 5))
  }
  throw new Error(`timed out waiting for ${what}`)
}

/** A speaking module over a fake renderer. `gate` holds renders until released. */
function rig({ settings = {}, capability, samples = 1200, gate } = {}) {
  const sent = []
  const renders = []
  const release = []
  const tts = {
    async render(text, options) {
      renders.push({ text, ...options })
      if (gate) await new Promise((resolve) => release.push(resolve))
      return { pcm: Int16Array.from({ length: samples }, (_, i) => i % 1000), rate: 1000 }
    },
    voices: () => ({}),
  }
  const config = { speaker: 'local', speed: 1, voice_en: 'af_heart', voice_cs: 'cs_CZ-jirka-medium', ...settings }
  const speak = createSpeaking({ paths: {}, settings: async () => config, capability, send: (o) => sent.push(o), log: quiet, tts })
  return { speak, sent, renders, release }
}

const kinds = (sent, id) => sent.filter((o) => o.id === id).map((o) => o.t)
const saids = (sent) => sent.filter((o) => o.t === 'said')

test('say_sends_chunks_then_said', async () => {
  const { speak, sent } = rig()
  speak.say({ id: 'a', text: 'Hello there' })
  await until(() => saids(sent).length === 1, 'said')
  expect(kinds(sent, 'a')).toEqual(['audio', 'audio', 'audio', 'said'])
  const total = sent.filter((o) => o.t === 'audio').reduce((n, o) => n + pcmFromBase64(o.pcm).length, 0)
  expect(total).toBe(1200)
})

test('chunks_at_most_half_a_second', async () => {
  const { speak, sent } = rig({ samples: 2300 })
  speak.say({ id: 'a', text: 'Long' })
  await until(() => saids(sent).length === 1, 'said')
  const chunks = sent.filter((o) => o.t === 'audio')
  expect(chunks.length).toBeGreaterThan(1)
  for (const chunk of chunks) {
    expect(chunk.rate).toBe(1000)
    expect(pcmFromBase64(chunk.pcm).length).toBeLessThanOrEqual(500)
  }
})

test('says_in_order', async () => {
  const { speak, sent, renders } = rig({ samples: 100 })
  for (const id of ['a', 'b', 'c']) speak.say({ id, text: `line ${id}` })
  await until(() => saids(sent).length === 3, 'three said')
  expect(renders.map((r) => r.text)).toEqual(['line a', 'line b', 'line c'])
  expect(sent.map((o) => `${o.t}:${o.id}`)).toEqual(['audio:a', 'said:a', 'audio:b', 'said:b', 'audio:c', 'said:c'])
})

test('hush_one_stops_it_without_said', async () => {
  const { speak, sent, renders, release } = rig({ gate: true, samples: 100 })
  speak.say({ id: 'a', text: 'first' })
  speak.say({ id: 'b', text: 'second' })
  speak.say({ id: 'c', text: 'third' })
  await until(() => renders.length === 1, 'a rendering')
  speak.hush('a') // the running one
  speak.hush('b') // a queued one
  release.shift()()
  await until(() => renders.length === 2, 'c rendering')
  release.shift()()
  await until(() => saids(sent).length === 1, 'said')
  expect(sent.filter((o) => o.id === 'a' || o.id === 'b')).toEqual([])
  expect(kinds(sent, 'c')).toEqual(['audio', 'said'])
  expect(renders.map((r) => r.text)).toEqual(['first', 'third'])
})

test('hush_all', async () => {
  const { speak, sent, renders, release } = rig({ gate: true, samples: 100 })
  speak.say({ id: 'a', text: 'first' })
  speak.say({ id: 'b', text: 'second' })
  await until(() => renders.length === 1, 'a rendering')
  speak.hush()
  release.shift()()
  speak.say({ id: 'z', text: 'after' })
  await until(() => renders.length === 2, 'z rendering')
  release.shift()()
  await until(() => saids(sent).length === 1, 'said')
  expect(sent.filter((o) => o.id !== 'z')).toEqual([])
  expect(kinds(sent, 'z')).toEqual(['audio', 'said'])
})

test('speed_multiplies_and_clamps', async () => {
  const { speak, sent, renders } = rig({ settings: { speed: 1.5 }, samples: 10 })
  speak.say({ id: 'a', text: 'x', speed: 1.2 })
  speak.say({ id: 'b', text: 'y', speed: 0.1 })
  speak.say({ id: 'c', text: 'z' })
  await until(() => saids(sent).length === 3, 'three said')
  expect(renders[0].speed).toBeCloseTo(1.8)
  expect(renders[1].speed).toBe(0.5) // 0.15 clamps up
  expect(renders[2].speed).toBeCloseTo(1.5)

  const fast = rig({ settings: { speed: 2 }, samples: 10 })
  fast.speak.say({ id: 'a', text: 'x', speed: 1.5 })
  await until(() => saids(fast.sent).length === 1, 'said')
  expect(fast.renders[0].speed).toBe(2)
})

test('missing_language_falls_back_with_one_error', async () => {
  const { speak, sent, renders } = rig({ samples: 10 })
  speak.say({ id: 'a', text: 'Bonjour', lang: 'fr' })
  speak.say({ id: 'b', text: 'Encore', lang: 'fr' })
  speak.say({ id: 'c', text: 'Ahoj', lang: 'cs' })
  await until(() => saids(sent).length === 3, 'three said')
  expect(sent.filter((o) => o.t === 'error')).toEqual([
    { t: 'error', id: 'a', text: "I don't have a French voice yet, so I used English." },
  ])
  expect(renders.map((r) => [r.lang, r.voice])).toEqual([
    ['en', 'af_heart'],
    ['en', 'af_heart'],
    ['cs', 'cs_CZ-jirka-medium'],
  ])
})

test('chosen_uses_voice_render_wav', async () => {
  const pcm = Int16Array.from([1, -2, 3, -4, 5])
  const calls = []
  const capability = async (name, args) => {
    calls.push([name, args])
    return { content: [{ type: 'audio', data: wavBytes(pcm, 22050).toString('base64'), mimeType: 'audio/wav' }] }
  }
  const { speak, sent, renders } = rig({ settings: { speaker: 'chosen' }, capability })
  speak.say({ id: 'a', text: 'Hello' })
  await until(() => saids(sent).length === 1, 'said')
  expect(calls).toEqual([['voice.render', { text: 'Hello', format: 'wav' }]])
  expect(renders).toHaveLength(0)
  const audio = sent.filter((o) => o.t === 'audio')
  expect(audio).toHaveLength(1)
  expect(audio[0].rate).toBe(22050)
  expect(Array.from(pcmFromBase64(audio[0].pcm))).toEqual(Array.from(pcm))
})

test('chosen_failure_falls_back_to_local', async () => {
  const cases = [
    async () => ({ isError: true, content: [{ type: 'text', text: 'no' }] }),
    async () => {
      throw new Error('nobody provides voice.render')
    },
    async () => ({ content: [{ type: 'audio', data: Buffer.from('OggS....').toString('base64'), mimeType: 'audio/ogg' }] }),
    async () => ({ content: [{ type: 'text', text: 'words only' }] }),
  ]
  for (const capability of cases) {
    const { speak, sent, renders } = rig({ settings: { speaker: 'chosen' }, capability, samples: 10 })
    speak.say({ id: 'a', text: 'Hello' })
    await until(() => saids(sent).length === 1, 'said')
    expect(renders).toHaveLength(1)
    expect(kinds(sent, 'a')).toEqual(['audio', 'said'])
  }
})

test('mood_only_on_chosen', async () => {
  const calls = []
  const capability = async (_name, args) => {
    calls.push(args)
    return { isError: true, content: [] }
  }
  const chosen = rig({ settings: { speaker: 'chosen' }, capability, samples: 10 })
  chosen.speak.say({ id: 'a', text: 'Hello', mood: 'warm' })
  await until(() => saids(chosen.sent).length === 1, 'said')
  expect(calls[0]).toEqual({ text: 'Hello', format: 'wav', mood: 'warm' })

  const local = rig({ capability, samples: 10 })
  local.speak.say({ id: 'a', text: 'Hello', mood: 'warm' })
  await until(() => saids(local.sent).length === 1, 'said')
  expect(calls).toHaveLength(1)
  expect(local.renders[0]).not.toHaveProperty('mood')
})

test('emoji_dropped', async () => {
  const { speak, sent, renders } = rig({ samples: 10 })
  speak.say({ id: 'a', text: 'Great 🎉 job 👍🏽 team ❤️!' })
  speak.say({ id: 'b', text: '🎉🎉' })
  await until(() => saids(sent).length === 2, 'two said')
  expect(renders.map((r) => r.text)).toEqual(['Great job team !'])
  expect(kinds(sent, 'b')).toEqual(['said'])
})
