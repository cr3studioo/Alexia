// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { canSendTo, isSelfChat, mediaOf, toChatIn } from '../self.js'

const me = { id: '420600000001:7@s.whatsapp.net', lid: '99887766:7@lid' }
const SELF = '420600000001@s.whatsapp.net'
const msg = (remoteJid, { fromMe = true, message = { conversation: 'hello' } } = {}) => ({
  key: { remoteJid, fromMe, id: 'A1' },
  message,
  messageTimestamp: 1_700_000_000,
})

test('self_chat_message_kept', () => {
  expect(toChatIn(msg(SELF), me)).toEqual({ chat: SELF, id: 'A1', fromSelf: true, sender: SELF, text: 'hello', files: [], at: 1_700_000_000_000 })
})

test('other_chat_dropped', () => {
  // The owner writing to somebody else is `fromMe` too, and still not their own chat.
  expect(toChatIn(msg('420600000002@s.whatsapp.net'), me)).toBeNull()
  expect(toChatIn(msg('420600000002@s.whatsapp.net', { fromMe: false }), me)).toBeNull()
  expect(toChatIn(msg(SELF, { fromMe: false }), me)).toBeNull()
  expect(toChatIn(msg(SELF), undefined)).toBeNull()
})

test('group_dropped', () => {
  expect(toChatIn(msg('420600000001-1600000000@g.us'), me)).toBeNull()
  expect(toChatIn(msg('123456@newsletter'), me)).toBeNull()
})

test('status_broadcast_dropped', () => {
  expect(toChatIn(msg('status@broadcast'), me)).toBeNull()
})

test('lid_self_id_kept', () => {
  expect(toChatIn(msg('99887766@lid'), me)?.chat).toBe('99887766@lid')
  // The same digits under the other server are somebody else.
  expect(isSelfChat('420600000001@lid', me)).toBe(false)
  expect(isSelfChat('99887766@s.whatsapp.net', me)).toBe(false)
})

test('send_to_contact_refused', () => {
  const others = ['420600000002@s.whatsapp.net', '4206000000011@s.whatsapp.net', 'status@broadcast', '1@g.us', `${SELF}.example`, me.id, '', undefined]
  for (const jid of others) expect(canSendTo(jid, me)).toBe(false)
  expect(canSendTo(SELF, {})).toBe(false)
  expect(canSendTo(undefined, undefined)).toBe(false)
})

test('send_to_self_allowed', () => {
  expect(canSendTo(SELF, me)).toBe(true)
  expect(canSendTo('99887766@lid', me)).toBe(true)
})

test('wrapped media is read, and reactions are not messages', () => {
  const voice = msg(SELF, { message: { ephemeralMessage: { message: { audioMessage: { mimetype: 'audio/ogg; codecs=opus', fileLength: '12' } } } } })
  expect(toChatIn(voice, me)?.text).toBe('')
  expect(mediaOf(voice)).toEqual({ name: 'voice.ogg', mime: 'audio/ogg', size: 12 })
  expect(toChatIn(msg(SELF, { message: { reactionMessage: { text: 'x' } } }), me)).toBeNull()
  expect(toChatIn(msg(SELF, { message: { extendedTextMessage: { text: 'yes', contextInfo: { stanzaId: 'Q' } } } }), me)?.replyTo).toBe('Q')
})
