// SPDX-License-Identifier: AGPL-3.0-only
import { createRequire } from 'node:module'
import { toFloat32 } from './wav.js'

const RATE = 16000
const MIN_HEARD = RATE // under 1 s: too little voice to tell whose it is
const MIN_ENROL = 2 * RATE // an enrolment utterance must be at least 2 s
const ENROL_COUNT = 3
const ENROL_TIMEOUT_MS = 5 * 60_000
// ponytail: thresholds are a first guess for wespeaker resnet34; the owner tunes them in P6-22.
const OWNER_AT = 0.55
const OTHER_BELOW = 0.45

/** sherpa-onnx's speaker-embedding extractor, loaded on first use. Takes float samples at 16 kHz. */
function sherpaExtractor(modelPath) {
  let extractor
  return (samples) => {
    if (!extractor) {
      const sherpa = createRequire(import.meta.url)('sherpa-onnx-node')
      extractor = new sherpa.SpeakerEmbeddingExtractor({ model: modelPath, numThreads: 2, debug: false })
    }
    const stream = extractor.createStream()
    stream.acceptWaveform({ sampleRate: RATE, samples })
    return Array.from(extractor.compute(stream))
  }
}

function cosine(a, b) {
  let dot = 0
  let na = 0
  let nb = 0
  for (let i = 0; i < a.length; i++) {
    dot += a[i] * b[i]
    na += a[i] * a[i]
    nb += b[i] * b[i]
  }
  return na && nb ? dot / Math.sqrt(na * nb) : Number.NaN
}

/**
 * Whose voice is it. The print is the owner's mean embedding in the plugin's `prints` table.
 * Neither the embedding nor the audio is ever logged; audio is never stored.
 * `extract(Float32Array) -> number[]` is the seam; tests inject one.
 */
export function createSpeakerId({ paths, storage, log, extract, now = Date.now }) {
  const embed = extract ?? sherpaExtractor(paths.path('speaker-embedding'))
  let print = null
  let enrolment = null
  // Writes to the table go one after another, and `who` waits for the first read.
  let queue = storage
    .select('prints', { where: { id: 'owner' }, limit: 1 })
    .then((rows) => {
      if (Array.isArray(rows[0]?.embedding)) print = rows[0].embedding
    })
    .catch((error) => log.warn(`voice print not read: ${error?.message ?? error}`))
  const later = (work, what) => {
    queue = queue.then(work).catch((error) => log.warn(`voice print ${what} failed: ${error?.message ?? error}`))
  }

  function embedding(pcm16k) {
    try {
      return embed(toFloat32(pcm16k))
    } catch (error) {
      log.warn(`voice embedding failed: ${error?.message ?? error}`)
      return null
    }
  }

  return {
    enrolled: () => print !== null,

    async who(pcm16k) {
      await queue
      if (!print || pcm16k.length < MIN_HEARD) return 'unknown'
      const vector = embedding(pcm16k)
      const similarity = vector ? cosine(vector, print) : Number.NaN
      if (Number.isNaN(similarity)) return 'unknown'
      if (similarity >= OWNER_AT) return 'owner'
      return similarity < OTHER_BELOW ? 'other' : 'unknown'
    },

    startEnrolment() {
      enrolment = { kept: [], until: now() + ENROL_TIMEOUT_MS }
    },

    offer(pcm16k) {
      if (!enrolment) return null
      if (now() > enrolment.until) {
        enrolment = null
        return null
      }
      if (pcm16k.length < MIN_ENROL) return null
      const vector = embedding(pcm16k)
      if (!vector) return null
      enrolment.kept.push(vector)
      if (enrolment.kept.length < ENROL_COUNT) return `kept ${enrolment.kept.length}/${ENROL_COUNT}`
      const mean = enrolment.kept[0].map((_, i) => enrolment.kept.reduce((sum, v) => sum + v[i], 0) / ENROL_COUNT)
      enrolment = null
      print = mean
      later(async () => {
        await storage.delete('prints', { id: 'owner' })
        await storage.insert('prints', { id: 'owner', embedding: mean, at: now() })
      }, 'save')
      return 'enrolled'
    },

    forget() {
      print = null
      enrolment = null
      later(() => storage.delete('prints', { id: 'owner' }), 'delete')
    },
  }
}
