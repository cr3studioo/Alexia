// SPDX-License-Identifier: AGPL-3.0-only
import { mkdtemp, rm, writeFile } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, beforeEach, expect, test } from 'vitest'
import { NO_TRANSCRIBER, NOT_YOUTUBE, parseVtt, readVideo, videoId } from '../video.js'

const ID = 'dQw4w9WgXcQ'
const VTT = [
  'WEBVTT',
  'Kind: captions',
  '',
  '00:00:01.000 --> 00:00:03.000 align:start position:0%',
  ' ',
  'hello<00:00:01.500><c> there</c>',
  '',
  '00:00:03.000 --> 00:00:03.010',
  'hello there',
  ' ',
  '',
  '00:00:03.010 --> 00:00:05.000',
  'hello there',
  'general &amp; Kenobi',
  '',
  '01:02:03.000 --> 01:02:05.000',
  'general &amp; Kenobi',
  'the end',
  '',
].join('\n')

let dir
beforeEach(async () => {
  dir = await mkdtemp(join(tmpdir(), 'source-reader-'))
})
afterEach(() => rm(dir, { recursive: true, force: true }))

/** A yt-dlp for a video with no captions: the info file, and the audio when asked for it. */
const uncaptioned = async (args) => {
  if (args.includes('-x')) await writeFile(join(dir, `${ID}.mp3`), 'x')
  else await writeFile(join(dir, `${ID}.info.json`), JSON.stringify({ title: 'T', channel: 'C', duration: 60 }))
}

test('vtt_rolling_lines_deduped', () => {
  expect(parseVtt(VTT)).toEqual([
    { t: 1, text: 'hello there' },
    { t: 3, text: 'general & Kenobi' },
    { t: 3723, text: 'the end' },
  ])
})

test('video_id_from_all_url_forms', () => {
  for (const url of [
    `https://www.youtube.com/watch?v=${ID}&t=4`,
    `https://youtube.com/watch?v=${ID}`,
    `https://m.youtube.com/watch?v=${ID}`,
    `https://youtu.be/${ID}?si=abc`,
    `https://www.youtube.com/shorts/${ID}`,
    `https://www.youtube.com/live/${ID}`,
    `https://www.youtube.com/embed/${ID}`,
  ]) {
    expect(videoId(url)).toBe(ID)
  }
})

test('non_youtube_url_refused', async () => {
  let ran = false
  const run = async () => (ran = true)
  for (const url of [`https://evil.example/watch?v=${ID}`, `https://youtube.com.evil.example/watch?v=${ID}`, '--exec', `file:///youtu.be/${ID}`]) {
    expect(videoId(url)).toBeNull()
    await expect(readVideo({ url, dir, run })).rejects.toThrow(NOT_YOUTUBE)
  }
  expect(ran).toBe(false)
})

test('no_captions_falls_back_to_transcribe', async () => {
  const asked = []
  const capability = async (cap, args) => {
    asked.push([cap, args.file])
    return { content: [{ type: 'text', text: 'heard words' }] }
  }
  const video = await readVideo({ url: `https://youtu.be/${ID}`, dir, run: uncaptioned, capability })
  expect(asked).toEqual([['voice.transcribe', join(dir, `${ID}.mp3`)]])
  expect(video).toMatchObject({ id: ID, title: 'T', channel: 'C', durationS: 60, stamped: false, transcript: 'heard words' })
})

test('no_transcriber_says_so', async () => {
  const capability = async () => {
    throw Object.assign(new Error('not available'), { code: -32050 })
  }
  await expect(readVideo({ url: `https://youtu.be/${ID}`, dir, run: uncaptioned, capability })).rejects.toThrow(NO_TRANSCRIBER)
})
