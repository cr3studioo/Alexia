// SPDX-License-Identifier: AGPL-3.0-only
import { createRequire } from 'node:module'
import { join } from 'node:path'
import { fromFloat32 } from './wav.js'

/** Kokoro v1.0's speakers, in the order of its voices.bin: the index is the speaker id. */
const KOKORO = [
  'af_alloy', 'af_aoede', 'af_bella', 'af_heart', 'af_jessica', 'af_kore', 'af_nicole', 'af_nova', 'af_river', 'af_sarah', 'af_sky',
  'am_adam', 'am_echo', 'am_eric', 'am_fenrir', 'am_liam', 'am_michael', 'am_onyx', 'am_puck', 'am_santa',
  'bf_alice', 'bf_emma', 'bf_isabella', 'bf_lily', 'bm_daniel', 'bm_fable', 'bm_george', 'bm_lewis',
]

/** Which download speaks which language, and with what. Czech (and any later Piper voice) is Piper. */
const ENGINES = {
  en: { model: 'kokoro-multi-lang', kind: 'kokoro', voices: KOKORO },
  cs: { model: 'piper-cs-jirka', kind: 'piper', voices: ['cs_CZ-jirka-medium'], file: 'cs_CZ-jirka-medium.onnx' },
}

const config = (kind, dir, file) =>
  kind === 'kokoro'
    ? {
        kokoro: {
          model: join(dir, 'model.onnx'),
          voices: join(dir, 'voices.bin'),
          tokens: join(dir, 'tokens.txt'),
          dataDir: join(dir, 'espeak-ng-data'),
          lexicon: `${join(dir, 'lexicon-us-en.txt')},${join(dir, 'lexicon-zh.txt')}`,
          dictDir: join(dir, 'dict'),
        },
      }
    : { vits: { model: join(dir, file), tokens: join(dir, 'tokens.txt'), dataDir: join(dir, 'espeak-ng-data') } }

/**
 * Local speech: sherpa-onnx's offline TTS, one engine per model, made on first use and kept
 * resident. `paths.path(name)` is the model's folder; `paths.ready([name])` says it is there.
 * `load` is the seam: it returns the sherpa-onnx-node module (a test passes a fake).
 */
export function createLocalTts(paths, { log, load } = {}) {
  const engines = new Map()
  let sherpa
  const module = () => (sherpa ??= load ? load() : createRequire(import.meta.url)('sherpa-onnx-node'))

  function engine(spec) {
    if (!engines.has(spec.model)) {
      if (!paths.ready([spec.model])) throw new Error(`The ${spec.model} voice is not downloaded yet.`)
      const model = config(spec.kind, paths.path(spec.model), spec.file)
      const tts = new (module().OfflineTts)({ model: { ...model, numThreads: 2, provider: 'cpu' }, maxNumSentences: 1 })
      log?.info?.(`loaded the ${spec.model} voice`)
      engines.set(spec.model, tts)
    }
    return engines.get(spec.model)
  }

  return {
    async render(text, { lang = 'en', voice, speed = 1 } = {}) {
      const spec = ENGINES[lang]
      if (!spec) throw new Error(`There is no local voice for ${String(lang)}.`)
      const found = spec.voices.indexOf(voice)
      const sid = spec.kind === 'kokoro' ? Math.max(0, found) : 0
      const tts = engine(spec)
      const made = await (tts.generateAsync ?? tts.generate).call(tts, { text, sid, speed })
      return { pcm: fromFloat32(made.samples), rate: made.sampleRate }
    },
    /** The voices whose model is on this PC, by language. */
    voices() {
      return Object.fromEntries(Object.entries(ENGINES).map(([lang, spec]) => [lang, paths.ready([spec.model]) ? [...spec.voices] : []]))
    },
  }
}
