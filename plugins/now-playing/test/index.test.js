// SPDX-License-Identifier: AGPL-3.0-only
import { EventEmitter } from 'node:events'
import { PassThrough } from 'node:stream'
import { expect, test } from 'vitest'
import { createMac, runningScript, trackScript } from '../macos.js'
import { ARGS, createWindows, parseLine, SCRIPT } from '../windows.js'

/** A PowerShell that answers every line on stdin with `line`. */
function fake(line) {
  const child = new EventEmitter()
  child.stdin = new PassThrough()
  child.stdout = new PassThrough()
  child.kill = () => child.emit('close', 1)
  child.stdin.on('data', () => child.stdout.write(`${line}\n`))
  return child
}

const PLAYING = '{"status":"Playing","title":"A Song","artist":"A Band","app":"Spotify.exe"}'

test('windows_line_parsed', async () => {
  const answer = { playing: true, title: 'A Song', artist: 'A Band', app: 'Spotify.exe' }
  expect(parseLine(PLAYING)).toEqual(answer)
  let started = 0
  const windows = createWindows({ start: () => (started++, fake(PLAYING)) })
  expect(await windows.now()).toEqual(answer)
  expect(await windows.now()).toEqual(answer)
  expect(started).toBe(1)
})

test('paused_is_not_playing', () => {
  expect(parseLine(PLAYING.replace('"Playing"', '"Paused"'))).toEqual({ playing: false })
})

test('no_session_is_not_playing', () => {
  expect(parseLine('{"status":null}')).toEqual({ playing: false })
  expect(parseLine('not json')).toEqual({ playing: false })
})

test('script_has_no_interpolation', async () => {
  expect(Buffer.from(ARGS.at(-1), 'base64').toString('utf16le')).toBe(SCRIPT)
  expect(ARGS).toContain('-EncodedCommand')
  // What is written to the helper is a constant too.
  const child = fake(PLAYING)
  let written = ''
  child.stdin.on('data', (chunk) => (written += String(chunk)))
  await createWindows({ start: () => child }).now()
  expect(written).toBe('now\n')
})

test('mac_only_running_players_asked', async () => {
  const asked = []
  const mac = createMac({
    run: async (script) => {
      asked.push(script)
      if (script === runningScript('Spotify')) return 'false\n'
      if (script === runningScript('Music')) return 'true\n'
      return 'A Song\nA Band\n'
    },
  })
  expect(await mac.now()).toEqual({ playing: true, title: 'A Song', artist: 'A Band', app: 'Music' })
  expect(asked).toEqual([runningScript('Spotify'), runningScript('Music'), trackScript('Music')])
})
