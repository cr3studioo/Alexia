// SPDX-License-Identifier: AGPL-3.0-only
import { readdirSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { loadSherpa } from './vad.js'

/**
 * Turns a phrase into the model's tokens, as sherpa's keyword file wants them: each word is a
 * "▁" and its letters, in upper case, cut greedily into the longest tokens the model has. This
 * is a valid spelling of the phrase, not necessarily the BPE one; the spotter only needs tokens
 * that concatenate to it. Throws if a letter has no token.
 */
export function encodePhrase(phrase, tokens) {
  const set = new Set(tokens)
  const out = []
  for (const word of phrase.toUpperCase().split(/\s+/).filter(Boolean)) {
    let rest = `▁${word}`
    while (rest.length > 0) {
      let n = rest.length
      while (n > 0 && !set.has(rest.slice(0, n))) n--
      if (n === 0) throw new Error(`the wake phrase has a letter this model cannot spell: ${word}`)
      out.push(rest.slice(0, n))
      rest = rest.slice(n)
    }
  }
  return out
}

/** The keyword lines: the phrase (`wake`), its last word alone (`last`, only if there are two or more), and `stop`. */
export function keywordLines(phrase, tokens, threshold) {
  const words = phrase.trim().split(/\s+/).filter(Boolean)
  const line = (text, tag) => `${encodePhrase(text, tokens).join(' ')} :2.0 #${threshold} @${tag}`
  return [line(words.join(' '), 'WAKE'), ...(words.length > 1 ? [line(words.at(-1), 'LAST')] : []), line('stop', 'STOP')].join('\n')
}

const pick = (files, prefix) => {
  const all = files.filter((name) => name.startsWith(prefix) && name.endsWith('.onnx'))
  return all.find((name) => !name.includes('int8')) ?? all[0]
}

/**
 * Wake-word and "stop" spotting over sherpa-onnx's keyword spotter (open vocabulary, no
 * training). `accept(Float32Array)` returns `'wake'`, `'last'`, `'stop'` or null.
 */
export function createSpotter(paths, { phrase = 'hey alexia', threshold = 0.25 } = {}) {
  const sherpa = loadSherpa()
  const dir = paths.path('kws-gigaspeech')
  const files = readdirSync(dir)
  const tokens = readFileSync(join(dir, 'tokens.txt'), 'utf8').split('\n').map((line) => line.trim().split(/\s+/)[0]).filter(Boolean)
  const encoder = pick(files, 'encoder')
  const decoder = pick(files, 'decoder')
  const joiner = pick(files, 'joiner')
  if (!encoder || !decoder || !joiner) throw new Error('the keyword model is incomplete')
  const spotter = new sherpa.KeywordSpotter({
    featConfig: { sampleRate: 16000, featureDim: 80 },
    modelConfig: { transducer: { encoder: join(dir, encoder), decoder: join(dir, decoder), joiner: join(dir, joiner) }, tokens: join(dir, 'tokens.txt'), numThreads: 1, provider: 'cpu', debug: 0 },
    maxActivePaths: 4,
    numTrailingBlanks: 1,
    keywordsScore: 1.0,
    keywordsThreshold: threshold,
  })
  const stream = spotter.createStream(keywordLines(phrase, tokens, threshold))
  return {
    accept(samples) {
      stream.acceptWaveform({ sampleRate: 16000, samples })
      let hit = null
      while (spotter.isReady(stream)) {
        spotter.decode(stream)
        const keyword = String(spotter.getResult(stream).keyword ?? '').replace(/^@/, '').toLowerCase()
        if (keyword !== '') {
          hit ??= keyword
          spotter.reset(stream)
        }
      }
      return hit
    },
  }
}
