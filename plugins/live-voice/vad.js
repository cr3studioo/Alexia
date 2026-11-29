// SPDX-License-Identifier: AGPL-3.0-only
import { createRequire } from 'node:module'

let loaded
/** `sherpa-onnx-node`, loaded on first use and kept; throws if it is not installed. */
export function loadSherpa() {
  loaded ??= createRequire(import.meta.url)('sherpa-onnx-node')
  return loaded
}

/**
 * Silero voice-activity detection over sherpa-onnx: 16 kHz, a segment ends after 0.5 s of
 * silence or at 20 s.
 *
 * `accept` takes sound, `segments()` hands over (and forgets) the finished stretches of speech,
 * `speaking()` is true while one is going on. `reset()` forgets everything held.
 */
export function createVad(paths) {
  const sherpa = loadSherpa()
  const vad = new sherpa.Vad(
    {
      sileroVad: { model: paths.path('silero-vad'), threshold: 0.5, minSpeechDuration: 0.25, minSilenceDuration: 0.5, maxSpeechDuration: 20, windowSize: 512 },
      sampleRate: 16000,
      numThreads: 1,
      provider: 'cpu',
      debug: false,
    },
    60,
  )
  return {
    accept(samples) {
      vad.acceptWaveform(samples)
    },
    segments() {
      const out = []
      while (!vad.isEmpty()) {
        out.push(Float32Array.from(vad.front(false).samples))
        vad.pop()
      }
      return out
    },
    speaking: () => vad.isDetected(),
    reset() {
      vad.reset()
    },
  }
}
