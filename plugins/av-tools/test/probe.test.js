// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { parseProbe } from '../probe.js'

const RECORDED = `Input #0, mov,mp4,m4a,3gp,3g2,mj2, from 'clip.mp4':
  Metadata:
    major_brand     : isom
  Duration: 00:01:02.50, start: 0.000000, bitrate: 4210 kb/s
  Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p(tv, bt709, progressive), 1920x1080 [SAR 1:1 DAR 16:9], 4000 kb/s, 29.97 fps, 29.97 tbr, 30k tbn (default)
  Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706D), 44100 Hz, stereo, fltp, 128 kb/s (default)
At least one output file must be specified
`

test('duration_and_streams_parsed', () => {
  expect(parseProbe(RECORDED)).toEqual({
    durationS: 62.5,
    video: { codec: 'h264', width: 1920, height: 1080, fps: 29.97 },
    audio: { codec: 'aac', channels: 2, rate: 44100 },
  })
})

test('cover_art_is_not_video', () => {
  const song = `  Duration: 00:00:10.00, start: 0.0, bitrate: 128 kb/s
  Stream #0:0: Audio: mp3 (mp3float), 48000 Hz, mono, fltp, 128 kb/s
  Stream #0:1: Video: mjpeg (Baseline), yuvj420p(pc), 600x600, 90k tbr, 90k tbn (attached pic)
`
  expect(parseProbe(song)).toEqual({ durationS: 10, audio: { codec: 'mp3', channels: 1, rate: 48000 } })
  expect(() => parseProbe('x.txt: Invalid data found when processing input')).toThrow(/no video or sound/)
})
