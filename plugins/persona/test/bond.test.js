// SPDX-License-Identifier: AGPL-3.0-only
import { readFileSync } from 'node:fs'
import { expect, test } from 'vitest'
import {
  bondLine,
  celebrated,
  finished,
  isWin,
  observe,
  reset,
  stage,
  told,
  weeklyWins,
  winLine,
} from '../bond.js'

const DAY = 86_400_000
// Local noon, so a few hours either way stays on the same day.
const NOON = new Date(2026, 0, 1, 12).getTime()

const days = (count, step = 1) => {
  let state = {}
  for (let i = 0; i < count; i += 1) state = observe(state, { said: 'hello', at: NOON + i * step * DAY })
  return state
}

const store = () => {
  const kept = new Map()
  return {
    get: async (key) => kept.get(key),
    set: async (key, value) => void kept.set(key, value),
    remove: async (key) => void kept.delete(key),
  }
}

test('days_counted_once_per_day', () => {
  let state = observe({}, { said: 'hi', at: NOON })
  state = observe(state, { said: 'again', at: NOON + 3_600_000 })
  expect(state.days).toBe(1)
  state = observe(state, { said: 'next', at: NOON + DAY })
  expect(state.days).toBe(2)
  expect([state.first, state.last]).toEqual(['2026-01-01', '2026-01-02'])
})

test('stage_moves_new_familiar_close', () => {
  expect(stage(days(13))).toBe('new')
  expect(bondLine(days(13))).toBeNull()
  expect(stage(days(14))).toBe('familiar')
  expect(bondLine(days(40))).toContain('on 40 days')
  // 90 days talked inside three months is not yet close.
  expect(stage(days(90))).toBe('familiar')
  expect(stage(days(90, 3))).toBe('close')
  expect(bondLine(days(90, 3)).length).toBeLessThanOrEqual(300)
})

test('nickname_from_call_me_en_and_cs', () => {
  const named = (said) => observe({}, { said, at: NOON }).nickname
  expect(named('Call me Vee.')).toBe('Vee')
  expect(named('Prosím, říkej mi Šéfe')).toBe('Šéfe')
  expect(named("Don't call me Vee")).toBeUndefined()
  expect(named('Call me tomorrow.')).toBeUndefined()
  expect(named('Call me when you are done')).toBeUndefined()
})

test('win_detected_and_celebrated_once', () => {
  for (const said of ['I passed!', 'I got the job.', 'We shipped it', 'Udělal jsem zkoušku', 'Vyhrála jsem']) {
    expect(isWin(said), said).toBe(true)
  }
  const state = observe({}, { said: 'Big news. I got the job!', at: NOON })
  expect(winLine(state, NOON + 1000)).toBe('They mentioned: I got the job. Congratulate them once, specifically, then move on.')
  expect(winLine(state, NOON + 2 * DAY)).toBeNull()
  expect(winLine(celebrated(state, NOON + 1000), NOON + 2000)).toBeNull()
  const long = observe({}, { said: `I finished ${'the very long report '.repeat(20)}`, at: NOON })
  expect(long.wins[0].text.length).toBeLessThanOrEqual(80)
})

test('negated_win_ignored', () => {
  for (const said of ["I didn't pass, nothing finished", "I haven't finished it", 'We never won', 'Nepovedlo se', 'My dog passed away']) {
    expect(isWin(said), said).toBe(false)
  }
})

test('question_not_a_win', () => {
  expect(isWin('Have you finished?')).toBe(false)
  expect(isWin('Who won the match?')).toBe(false)
})

test('finished_returns_immediately_without_sampling', async () => {
  const storage = store()
  const remembered = []
  // A memory that never answers must not hold the turn up.
  const remember = (said) => {
    remembered.push(said)
    return new Promise(() => {})
  }
  await finished(storage, { said: 'call me Vee', at: NOON }, remember)
  await finished(storage, { said: 'call me Vee', at: NOON }, remember)
  expect(remembered).toEqual(['The user likes to be called Vee.'])
  expect((await storage.get('bond')).days).toBe(1)
  const source = readFileSync(new URL('../bond.js', import.meta.url), 'utf8')
  expect(source).not.toContain('createMessage')
}, 30_000)

test('weekly_wins_section', () => {
  let state = observe({}, { said: 'I won the race', at: NOON })
  state = observe(state, { said: 'I shipped the app', at: NOON + 9 * DAY })
  expect(weeklyWins(state, NOON + 10 * DAY)).toBe('Wins this week\n- I shipped the app')
  expect(weeklyWins({}, NOON)).toBe('')
})

test('reset_clears', async () => {
  const storage = store()
  await finished(storage, { said: 'I passed', at: NOON }, async () => {})
  await reset(storage)
  expect(await storage.get('bond')).toBeUndefined()
  expect(told(await storage.get('bond'))).toBe('Nothing yet.')
})
