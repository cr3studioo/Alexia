// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { heartbeat } from '../heartbeat.js'

beforeEach(() => vi.useFakeTimers())
afterEach(() => vi.useRealTimers())

test('heartbeat_until_stopped', () => {
  const send = vi.fn()
  const stop = heartbeat(send)
  expect(send).not.toHaveBeenCalled()
  vi.advanceTimersByTime(70_000)
  expect(send).toHaveBeenCalledTimes(2)
  stop()
  vi.advanceTimersByTime(120_000)
  expect(send).toHaveBeenCalledTimes(2)
})

test('a throwing send does not stop the beat', () => {
  const send = vi.fn(() => {
    throw new Error('no host')
  })
  const stop = heartbeat(send, 1_000)
  vi.advanceTimersByTime(3_000)
  expect(send).toHaveBeenCalledTimes(3)
  stop()
})
