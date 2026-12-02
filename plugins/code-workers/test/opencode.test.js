// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { argsFor, parseEvents } from '../opencode.js'

test('model_flag_only_when_set', () => {
  expect(argsFor('')).toEqual(['run', '--format', 'json'])
  expect(argsFor(undefined)).not.toContain('--model')
  expect(argsFor('opencode/big-pickle').slice(-2)).toEqual(['--model', 'opencode/big-pickle'])
})

test('events_parsed', () => {
  // the shape OpenCode 1.19.6's run.ts writes
  const lines = [
    '{"type":"step_start","timestamp":1,"sessionID":"s","part":{"type":"step-start"}}',
    '{"type":"tool_use","timestamp":2,"sessionID":"s","part":{"type":"tool","tool":"edit","state":{"status":"completed","title":"a.js"}}}',
    '{"type":"text","timestamp":3,"sessionID":"s","part":{"type":"text","text":"All done.\\n"}}',
    'noise',
  ]
  expect(parseEvents(lines)).toEqual({ final: 'All done.', progress: ['edit a.js'], error: '' })
  expect(parseEvents(['{"type":"error","error":{"name":"APIError","data":{"message":"quota"}}}']).error).toBe('quota')
})
