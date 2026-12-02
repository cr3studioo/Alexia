// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { canSendTo, isNoteToSelf, toChatIn } from '../self.js'

const ME = '+10000000001'
const OTHER = '+10000000002'
const sync = (to, more = {}) => ({
  sourceNumber: ME,
  timestamp: 5,
  syncMessage: { sentMessage: { destination: to, destinationNumber: to, timestamp: 5, message: 'hi', ...more } },
})

test('note_to_self_sync_kept', () => {
  expect(isNoteToSelf(sync(ME), ME)).toBe(true)
  expect(toChatIn(sync(ME), ME)).toEqual({ chat: ME, id: '5', fromSelf: true, sender: ME, text: 'hi', files: [], at: 5 })
  expect(isNoteToSelf({ sourceNumber: ME, dataMessage: { timestamp: 6, message: 'hi' } }, ME)).toBe(true)
})

test('message_from_contact_dropped', () => {
  const incoming = { sourceNumber: OTHER, dataMessage: { timestamp: 7, message: 'hi' } }
  expect(toChatIn(incoming, ME)).toBe(null)
  // and what the owner writes to a contact from the phone
  expect(toChatIn(sync(OTHER), ME)).toBe(null)
  expect(toChatIn(incoming, undefined)).toBe(null)
})

test('group_message_dropped', () => {
  const groupInfo = { groupId: 'g' }
  expect(toChatIn(sync(ME, { groupInfo }), ME)).toBe(null)
  expect(toChatIn(sync(null, { groupInfo }), ME)).toBe(null)
  expect(toChatIn({ sourceNumber: ME, dataMessage: { timestamp: 8, message: 'hi', groupInfo } }, ME)).toBe(null)
})

test('send_to_contact_refused', () => {
  expect(canSendTo(OTHER, ME)).toBe(false)
  expect(canSendTo(undefined, undefined)).toBe(false)
  expect(canSendTo(ME, ME)).toBe(true)
})
