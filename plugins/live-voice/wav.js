// SPDX-License-Identifier: AGPL-3.0-only

/** Sound as the wire carries it: base64 of 16-bit little-endian mono samples. */
export function pcmFromBase64(b64) {
  const bytes = Buffer.from(b64, 'base64')
  const out = new Int16Array(bytes.length >> 1)
  for (let i = 0; i < out.length; i++) out[i] = bytes.readInt16LE(i * 2)
  return out
}

export function base64FromPcm(pcm) {
  const bytes = Buffer.alloc(pcm.length * 2)
  for (let i = 0; i < pcm.length; i++) bytes.writeInt16LE(pcm[i], i * 2)
  return bytes.toString('base64')
}

export function toFloat32(pcm) {
  const out = new Float32Array(pcm.length)
  for (let i = 0; i < pcm.length; i++) out[i] = pcm[i] / 32768
  return out
}

export function fromFloat32(samples) {
  const out = new Int16Array(samples.length)
  for (let i = 0; i < samples.length; i++) {
    const s = Math.max(-1, Math.min(1, samples[i]))
    out[i] = s < 0 ? Math.round(s * 32768) : Math.round(s * 32767)
  }
  return out
}

/** A complete 16-bit mono WAV file, which is what whisper-server's /inference takes. */
export function wavBytes(pcm, rate) {
  const data = pcm.length * 2
  const head = Buffer.alloc(44)
  head.write('RIFF', 0)
  head.writeUInt32LE(36 + data, 4)
  head.write('WAVEfmt ', 8)
  head.writeUInt32LE(16, 16)
  head.writeUInt16LE(1, 20) // PCM
  head.writeUInt16LE(1, 22) // mono
  head.writeUInt32LE(rate, 24)
  head.writeUInt32LE(rate * 2, 28)
  head.writeUInt16LE(2, 32)
  head.writeUInt16LE(16, 34)
  head.write('data', 36)
  head.writeUInt32LE(data, 40)
  return Buffer.concat([head, Buffer.from(pcm.buffer, pcm.byteOffset, data)])
}

/**
 * Linear interpolation: good enough for speech going to a recogniser or a speaker. It does not
 * low-pass first, so a large downsampling aliases a little.
 * ponytail: linear, no filter; a windowed-sinc if recognition shows it matters.
 */
export function resample(samples, from, to) {
  if (from === to) return samples
  const length = Math.max(0, Math.round((samples.length * to) / from))
  const out = new Float32Array(length)
  const step = from / to
  for (let i = 0; i < length; i++) {
    const at = i * step
    const lo = Math.floor(at)
    const hi = Math.min(lo + 1, samples.length - 1)
    out[i] = samples[lo] + (samples[hi] - samples[lo]) * (at - lo)
  }
  return out
}
