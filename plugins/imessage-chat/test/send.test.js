// SPDX-License-Identifier: AGPL-3.0-only
import { EventEmitter } from 'node:events'
import { setImmediate } from 'node:timers'
import { expect, test } from 'vitest'
import { canSendTo, REFUSAL, SCRIPT, send } from '../send.js'

const ME = '+10000000001'
const OTHER = '+10000000002'
const OWN = [ME, 'me@example.com']

function fake(code = 0) {
  const calls = []
  const spawn = (command, args, options) => {
    calls.push({ command, args, options })
    const child = new EventEmitter()
    setImmediate(() => child.emit('close', code))
    return child
  }
  return { calls, spawn }
}

test('send_to_other_handle_refused', async () => {
  const { calls, spawn } = fake()
  await expect(send(OTHER, 'hi', spawn, OWN)).rejects.toThrow(REFUSAL)
  await expect(send(ME, 'hi', spawn, [])).rejects.toThrow(REFUSAL)
  expect(canSendTo('', OWN)).toBe(false)
  expect(calls).toEqual([])
})

test('text_goes_by_env_not_argv', async () => {
  const { calls, spawn } = fake()
  const text = '" & do shell script "rm -rf ~" & "'
  await send(ME, text, spawn, OWN)
  const [{ command, args, options }] = calls
  expect(command).toBe('/usr/bin/osascript')
  expect(args).toEqual(['-e', SCRIPT])
  expect(args.join(' ')).not.toContain(text)
  expect(args.join(' ')).not.toContain(ME)
  expect(options.env.ALEXIA_TEXT).toBe(text)
  expect(options.env.ALEXIA_TO).toBe(ME)
})

test('send_to_own_handle_ok', async () => {
  const { spawn } = fake()
  expect((await send('ME@example.com', 'hi', spawn, OWN)).id).toMatch(/^\d+$/)
  await expect(send(ME, 'hi', fake(1).spawn, OWN)).rejects.toThrow(/Automation/)
})
