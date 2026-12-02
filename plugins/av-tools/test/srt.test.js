// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { fromSegments, validate } from '../srt.js'

test('segments_to_srt_timecodes', () => {
  const srt = fromSegments([
    { start: 0, end: 2.5, text: ' Hello\nthere ' },
    { start: 2.5, end: 3, text: '' },
    { start: 3661.007, end: 3662, text: 'Bye' },
  ])
  expect(srt).toBe('1\n00:00:00,000 --> 00:00:02,500\nHello there\n\n2\n01:01:01,007 --> 01:01:02,000\nBye\n')
  expect(validate(`\uFEFF${srt.replaceAll('\n', '\r\n')}`)).toBe(srt)
  expect(() => validate('just words')).toThrow(/no timed lines/)
})
