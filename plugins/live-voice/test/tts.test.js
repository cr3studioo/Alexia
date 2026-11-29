// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { createLocalTts } from '../tts.js'

function fakes(ready) {
  const made = []
  const calls = []
  class OfflineTts {
    constructor(config) {
      this.config = config
      made.push(config)
    }
    generate(args) {
      calls.push(args)
      return { samples: new Float32Array([0, 0.5, -0.5, 1]), sampleRate: 24000 }
    }
  }
  const paths = { path: (name) => `/models/${name}`, ready: (names) => names.every((n) => ready.includes(n)) }
  return { made, calls, paths, load: () => ({ OfflineTts }) }
}

test('kokoro_for_english_piper_for_czech', async () => {
  const { made, calls, paths, load } = fakes(['kokoro-multi-lang', 'piper-cs-jirka'])
  const tts = createLocalTts(paths, { load })

  const en = await tts.render('Hello', { lang: 'en', voice: 'af_bella', speed: 1.5 })
  expect(made).toHaveLength(1)
  expect(made[0].model.kokoro).toBeDefined()
  expect(made[0].model.vits).toBeUndefined()
  expect(calls[0]).toEqual({ text: 'Hello', sid: 2, speed: 1.5 })
  expect(en.rate).toBe(24000)
  expect(Array.from(en.pcm)).toEqual([0, 16384, -16384, 32767])

  await tts.render('Ahoj', { lang: 'cs', voice: 'cs_CZ-jirka-medium' })
  expect(made).toHaveLength(2)
  expect(made[1].model.vits.model).toContain('cs_CZ-jirka-medium.onnx')
  expect(made[1].model.kokoro).toBeUndefined()

  // One engine per model, kept.
  await tts.render('Again', { lang: 'en', voice: 'af_heart' })
  await tts.render('Znovu', { lang: 'cs', voice: 'cs_CZ-jirka-medium' })
  expect(made).toHaveLength(2)
})

test('voices_lists_by_language', async () => {
  const { load } = fakes([])
  const some = createLocalTts(fakes(['kokoro-multi-lang']).paths, { load })
  const found = some.voices()
  expect(found.en).toContain('af_heart')
  expect(found.cs).toEqual([])

  const all = createLocalTts(fakes(['kokoro-multi-lang', 'piper-cs-jirka']).paths, { load })
  expect(all.voices().cs).toEqual(['cs_CZ-jirka-medium'])

  const none = createLocalTts(fakes([]).paths, { load })
  await expect(none.render('Hi', { lang: 'en', voice: 'af_heart' })).rejects.toThrow(/not downloaded/)
})
