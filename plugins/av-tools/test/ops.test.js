// SPDX-License-Identifier: AGPL-3.0-only
import { mkdirSync, mkdtempSync, realpathSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, test } from 'vitest'
import { argv, outputName, shrinkRates, within } from '../ops.js'

const info = { durationS: 100, video: { codec: 'h264', width: 1920, height: 1080, fps: 30 }, audio: { codec: 'aac', channels: 2, rate: 48000 } }
const dir = join(tmpdir(), 'my videos & more')
const source = join(dir, 'a "b".mp4')
const out = join(dir, 'out.mp4')
const after = (line, flag) => line[line.indexOf(flag) + 1]

test('trim_uses_ss_and_to', () => {
  expect(argv({ type: 'trim', from: 5, to: 12.5, info }, source, out)).toEqual([
    '-hide_banner', '-nostdin', '-n',
    '-ss', '5', '-to', '12.5',
    '-protocol_whitelist', 'file,crypto,data', '-i', source,
    '-vf', 'scale=trunc(iw/2)*2:trunc(ih/2)*2',
    '-c:v', 'libx264', '-preset', 'veryfast', '-crf', '20', '-pix_fmt', 'yuv420p', '-c:a', 'aac', '-b:a', '160k',
    out,
  ])
  expect(() => argv({ type: 'trim', from: 12, to: 5, info }, source, out)).toThrow(/after/)
  expect(() => argv({ type: 'trim', from: '1; rm', to: 5, info }, source, out)).toThrow(/number/)
})

test('cut_joins_the_two_sides', () => {
  const graph = after(argv({ type: 'cut', from: 10, to: 20, info }, source, out), '-filter_complex')
  expect(graph).toContain('trim=end=10')
  expect(graph).toContain('atrim=start=20')
  expect(graph).toContain('concat=n=2:v=1:a=1')
})

test('speed_chains_atempo_beyond_2x', () => {
  const fast = argv({ type: 'speed', factor: 4, info }, source, out)
  expect(after(fast, '-filter:a')).toBe('atempo=2,atempo=2')
  expect(after(fast, '-filter:v')).toContain('setpts=PTS/4')
  expect(after(argv({ type: 'speed', factor: 0.25, info }, source, out), '-filter:a')).toBe('atempo=0.5,atempo=0.5')
  expect(after(argv({ type: 'speed', factor: 3, info }, source, out), '-filter:a')).toBe('atempo=2,atempo=1.5')
  expect(() => argv({ type: 'speed', factor: 5, info }, source, out)).toThrow()
})

test('shrink_bitrate_from_size', () => {
  // 10 MB over 100 s is 800 kbit/s; 95% of it is 760, less 128 for sound.
  expect(shrinkRates(10, 100, true)).toEqual({ video: 632, audio: 128 })
  const op = { type: 'shrink', targetMb: 10, info, passlog: 'log' }
  const first = argv({ ...op, pass: 1 }, source, out)
  expect(after(first, '-b:v')).toBe('632k')
  expect(first.slice(-4)).toEqual(['-an', '-f', 'null', '-'])
  const second = argv({ ...op, pass: 2 }, source, out)
  expect(after(second, '-pass')).toBe('2')
  expect(second.at(-1)).toBe(out)
  expect(() => shrinkRates(0.1, 1000, true)).toThrow(/too small/)
})

test('gif_uses_palette', () => {
  const line = argv({ type: 'gif', from: 1, to: 3, width: 320, fps: 10, info }, source, join(dir, 'x.gif'))
  expect(after(line, '-filter_complex')).toMatch(/^fps=10,scale='min\(320,iw\)'.*palettegen.*paletteuse$/)
  expect(() => argv({ type: 'gif', from: 1, to: 3, width: 900, info }, source, out)).toThrow()
  expect(() => argv({ type: 'gif', from: 1, to: 3, fps: 30, info }, source, out)).toThrow()
})

test('never_overwrites_output', () => {
  for (const type of ['trim', 'cut']) {
    const line = argv({ type, from: 1, to: 2, info }, source, out)
    expect(line).toContain('-n')
    expect(line).not.toContain('-y')
  }
  const first = join(dir, 'a "b" (trimmed).mp4')
  const second = join(dir, 'a "b" (trimmed) (2).mp4')
  expect(outputName({ type: 'trim', info }, source, () => false)).toBe(first)
  expect(outputName({ type: 'trim', info }, source, (p) => p === first)).toBe(second)
})

test('paths_are_separate_argv_items', () => {
  const line = argv({ type: 'convert', to: 'webm', info }, source, join(dir, 'y z.webm'))
  expect(line).toContain(source)
  expect(line.at(-1)).toBe(join(dir, 'y z.webm'))
})

test('input_outside_roots_refused', async () => {
  const base = realpathSync(mkdtempSync(join(tmpdir(), 'av-roots-')))
  const root = join(base, 'root')
  mkdirSync(root)
  writeFileSync(join(root, 'in.mp4'), '')
  writeFileSync(join(base, 'out.mp4'), '')
  expect(await within(join(root, 'in.mp4'), [{ uri: root }])).toBe(join(root, 'in.mp4'))
  await expect(within(join(base, 'out.mp4'), [{ uri: root }])).rejects.toThrow(/outside/)
  await expect(within(join(root, '..', 'out.mp4'), [{ uri: root }])).rejects.toThrow(/outside/)
  await expect(within('in.mp4', [{ uri: root }])).rejects.toThrow(/full path/)
})
