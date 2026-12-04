// SPDX-License-Identifier: AGPL-3.0-only
import { spawn } from 'node:child_process'

/** What a file is, read from what `ffmpeg -i` says on stderr, so no ffprobe is needed. */

const CHANNELS = { mono: 1, stereo: 2, '2.1': 3, quad: 4, '5.0': 5, '5.1': 6, '7.1': 8 }

export function parseProbe(stderr) {
  const out = { durationS: 0 }
  let found = false
  for (const line of String(stderr).split(/\r?\n/)) {
    const duration = /^\s*Duration: (\d+):(\d\d):(\d\d(?:\.\d+)?)/.exec(line)
    if (duration) out.durationS = Number(duration[1]) * 3600 + Number(duration[2]) * 60 + Number(duration[3])
    const stream = /^\s*Stream #\d+:\d+.*?: (Video|Audio): ([^\s,]+)(.*)$/.exec(line)
    if (!stream) continue
    found = true
    const [, kind, codec, rest] = stream
    // Cover art is a "video" stream that is not a video.
    if (kind === 'Video' && !out.video && !rest.includes('(attached pic)')) {
      const size = /, (\d+)x(\d+)(?=[\s,]|$)/.exec(rest)
      const fps = /, ([\d.]+) fps/.exec(rest)
      out.video = { codec, width: Number(size?.[1] ?? 0), height: Number(size?.[2] ?? 0), fps: Number(fps?.[1] ?? 0) }
    }
    if (kind === 'Audio' && !out.audio) {
      const heard = /, (\d+) Hz, ([^,]+)/.exec(rest)
      const layout = heard?.[2].replace(/\(.*\)/, '').trim() ?? ''
      out.audio = { codec, channels: CHANNELS[layout] ?? (Number.parseInt(layout, 10) || 0), rate: Number(heard?.[1] ?? 0) }
    }
  }
  if (!found) throw new Error('ffmpeg found no video or sound in that file.')
  return out
}

export function probe(ffmpeg, path, { signal } = {}) {
  return new Promise((resolve, reject) => {
    const args = ['-hide_banner', '-nostdin', '-protocol_whitelist', 'file,crypto,data', '-i', path]
    const child = spawn(ffmpeg, args, { stdio: ['ignore', 'ignore', 'pipe'], windowsHide: true, signal, timeout: 60_000 })
    let said = ''
    child.stderr.setEncoding('utf8')
    child.stderr.on('data', (chunk) => (said += chunk))
    child.on('error', reject)
    // It exits 1 for want of an output file; what it said first is the answer.
    child.on('close', () => {
      try {
        resolve(parseProbe(said))
      } catch (error) {
        reject(error)
      }
    })
  })
}
