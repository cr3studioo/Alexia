// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test, vi } from 'vitest'
import { renderAudio } from '../render.js'

const picked = { voice: 'cloud:abc', key: 'k', expressive: false }
const bytes = Buffer.from('some audio bytes')

const seams = () => ({
  say: vi.fn(async () => bytes),
  annotate: vi.fn(async (words) => `[calm] ${words}`),
})
const asked = (say) => say.mock.calls[0][1]

test('ogg_by_default', async () => {
  const deps = seams()
  const result = await renderAudio({ picked, text: '  Hello  ' }, deps)
  expect(deps.say).toHaveBeenCalledWith('k', { text: 'Hello', id: 'abc', format: 'opus', signal: undefined })
  expect(result.content[0].mimeType).toBe('audio/ogg')
})

test('wav_when_asked', async () => {
  const deps = seams()
  const result = await renderAudio({ picked, text: 'Hello', format: 'wav' }, deps)
  expect(asked(deps.say).format).toBe('wav')
  expect(result.isError).toBeUndefined()
  expect(result.content).toEqual([{ type: 'audio', data: bytes.toString('base64'), mimeType: 'audio/wav' }])
})

test('mood_marker_leads_the_words', async () => {
  const deps = seams()
  await renderAudio({ picked: { ...picked, expressive: true }, text: 'Hello', mood: 'happy' }, deps)
  expect(asked(deps.say).text).toBe('[happy] Hello')
  expect(deps.annotate).not.toHaveBeenCalled()
})

test('unknown_mood_ignored', async () => {
  const deps = seams()
  await renderAudio({ picked, text: 'Hello', mood: 'warm' }, deps)
  expect(asked(deps.say).text).toBe('Hello')
  expect(deps.annotate).not.toHaveBeenCalled()
})

test('expressive_without_mood_annotates', async () => {
  const deps = seams()
  await renderAudio({ picked: { ...picked, expressive: true }, text: 'Hello' }, deps)
  expect(deps.annotate).toHaveBeenCalledTimes(1)
  expect(asked(deps.say).text).toBe('[calm] Hello')
})

async function refused(input, sentence) {
  const deps = seams()
  const result = await renderAudio({ picked, text: 'Hello', ...input }, deps)
  expect(result.isError).toBe(true)
  expect(result.content[0].text).toMatch(sentence)
  expect(deps.say).not.toHaveBeenCalled()
}

test('bad_format_refused', () => refused({ format: 'mp3' }, 'format is ogg or wav.'))

test('no_cloned_voice_refused', async () => {
  for (const other of [{ ...picked, voice: 'lessac' }, { ...picked, voice: undefined }, { ...picked, key: undefined }]) {
    await refused({ picked: other }, /^Only a cloned voice/)
  }
})

test('empty_text_refused', () => refused({ text: '   ' }, 'There was nothing to say.'))

test('say_failure_is_an_error', async () => {
  const say = async () => {
    throw new Error('socket closed')
  }
  const result = await renderAudio({ picked, text: 'Hello' }, { ...seams(), say })
  expect(result).toEqual({ isError: true, content: [{ type: 'text', text: 'fish.audio could not say it: socket closed' }] })
})
