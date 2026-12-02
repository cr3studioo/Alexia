// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { appended, choose, inForce, STYLES, styleLine } from '../styles.js'

test('channel_style_beats_global', () => {
  const settings = { style: 'formal', channels: { telegram: 'brief' } }
  expect(styleLine(settings, 'Telegram')).toBe(STYLES.brief)
  expect(styleLine(settings, '')).toBe(STYLES.formal)
  for (const line of Object.values(STYLES)) expect(line.length).toBeLessThanOrEqual(200)
})

test('default_clears', () => {
  let kept = choose(undefined, 'default', 'teacher')
  kept = choose(kept, 'default', 'brief', 'telegram')
  expect(styleLine(inForce('default', kept), 'telegram')).toBe(STYLES.brief)
  kept = choose(kept, 'default', 'default', 'telegram')
  expect(styleLine(inForce('default', kept), 'telegram')).toBe(STYLES.teacher)
  kept = choose(kept, 'default', 'default')
  expect(styleLine(inForce('default', kept), 'telegram')).toBeNull()
  // `/style default` also beats a settings choice, until that choice is changed.
  kept = choose(kept, 'casual', 'default')
  expect(styleLine(inForce('casual', kept), '')).toBeNull()
  expect(styleLine(inForce('formal', kept), '')).toBe(STYLES.formal)
})

test('small_length_gets_style_only', () => {
  const result = {
    content: [{ type: 'text', text: 'long' }],
    structuredContent: { high: 'long', medium: 'mid', small: 'short' },
  }
  const got = appended(result, STYLES.brief, 'BOND')
  expect(got.content[0].text).toBe(`long\n\n${STYLES.brief}\n\nBOND`)
  expect(got.structuredContent.high).toBe(got.content[0].text)
  expect(got.structuredContent.medium).toBe(`mid\n\n${STYLES.brief}\n\nBOND`)
  expect(got.structuredContent.small).toBe(`short\n\n${STYLES.brief}`)
  // With no personality, the lines are all there is.
  const bare = appended({ content: [{ type: 'text', text: '' }] }, STYLES.brief, 'BOND')
  expect(bare.content[0].text).toBe(`${STYLES.brief}\n\nBOND`)
  expect(bare.structuredContent.small).toBe(STYLES.brief)
})
