// SPDX-License-Identifier: AGPL-3.0-only
import { EventEmitter } from 'node:events'
import { setImmediate } from 'node:timers'
import { PassThrough } from 'node:stream'
import { join } from 'node:path'
import { expect, test } from 'vitest'
import { createEchoes, decodeAttributedBody, FULL_DISK_ACCESS, lastRowid, parseRows, QUERY, queryAfter, runQuery } from '../db.js'

const ME = '+10000000001'
const MAIL = 'me@example.com'
const OTHER = '+10000000002'
const OWN = ['+1 (000) 000-0001', 'Me@Example.com']

const row = (more = {}) => ({
  rowid: 1,
  guid: 'g1',
  text: 'hi',
  body: '',
  from_me: 1,
  date: 0,
  chat: ME,
  style: 45,
  participants: JSON.stringify([ME]),
  attachments: '[]',
  ...more,
})
const parse = (...rows) => parseRows(JSON.stringify(rows), OWN, '/home/me')

/** A typedstream cut down to what the decoder reads. */
function body(text) {
  const said = Buffer.from(text, 'utf8')
  const length = said.length < 0x80 ? [said.length] : [0x81, said.length & 0xff, said.length >> 8]
  return Buffer.concat([Buffer.from('streamtyped NSString'), Buffer.from([1, 0x94, 0x84, 1, 0x2b, ...length]), said, Buffer.from([0x86, 0x84])])
}

test('self_chat_rows_parsed', () => {
  const attachments = JSON.stringify([
    { path: '~/Library/Messages/Attachments/a.png', name: 'a.png', mime: 'image/png', size: 10 },
    { path: '~/Library/Messages/Attachments/big.mov', name: 'big.mov', mime: 'video/quicktime', size: 11 * 1024 * 1024 },
  ])
  expect(parse(row({ attachments, date: 1_000_000_000_000 }))).toEqual([
    {
      chat: ME,
      id: 'g1',
      fromSelf: true,
      sender: ME,
      text: 'hi',
      files: [{ name: 'a.png', mime: 'image/png', path: join('/home/me', 'Library/Messages/Attachments/a.png') }],
      at: 978_307_200_000 + 1_000_000,
      fromMe: true,
    },
  ])
  expect(parse(row({ chat: MAIL, participants: JSON.stringify([MAIL]) })).map((m) => m.chat)).toEqual([MAIL])
  expect(lastRowid(JSON.stringify([row({ rowid: 7 })]), 3)).toBe(7)
  expect(lastRowid('', 3)).toBe(3)
})

test('other_people_rows_ignored', () => {
  const theirs = { chat: OTHER, participants: JSON.stringify([OTHER]) }
  expect(parse(row(theirs), row({ ...theirs, guid: 'g2', from_me: 0 }))).toEqual([])
  expect(parseRows(JSON.stringify([row()]), [])).toEqual([])
})

test('group_chat_ignored', () => {
  expect(parse(row({ style: 43 }))).toEqual([])
  expect(parse(row({ participants: JSON.stringify([ME, OTHER]) }))).toEqual([])
  expect(parse(row({ chat: 'chat123', style: 43, participants: JSON.stringify([ME]) }))).toEqual([])
})

test('duplicate_copy_taken_once', () => {
  expect(parse(row(), row({ rowid: 2, from_me: 0 }))).toHaveLength(1)
  const echoes = createEchoes()
  const [sent] = parse(row())
  expect(echoes.take(sent)).toBe(true)
  expect(echoes.take(sent)).toBe(false)
  // a received copy under its own guid, in a later look
  expect(echoes.take({ ...sent, id: 'g2', fromMe: false })).toBe(false)
  // the same words written again are a new message
  expect(echoes.take({ ...sent, id: 'g3' })).toBe(true)
})

test('her own reply is never taken for a message', () => {
  const echoes = createEchoes()
  echoes.sending('answer')
  const [mine] = parse(row({ text: 'answer' }))
  expect(echoes.take(mine)).toBe(false)
  expect(echoes.take({ ...mine, id: 'g2', fromMe: false })).toBe(false)
  echoes.sending('failed')()
  expect(echoes.take({ ...mine, id: 'g3', text: 'failed' })).toBe(true)
})

test('attributed_body_decoded', () => {
  expect(decodeAttributedBody(body('Ahoj, světe'))).toBe('Ahoj, světe')
  const long = 'x'.repeat(300)
  expect(decodeAttributedBody(body(long).toString('hex'))).toBe(long)
  expect(decodeAttributedBody('')).toBe('')
  expect(parse(row({ text: null, body: body('from the body').toString('hex') }))[0].text).toBe('from the body')
})

test('query_has_no_interpolated_text', () => {
  expect(QUERY).not.toContain('${')
  expect(QUERY.match(/:after/g)).toHaveLength(1)
  expect(queryAfter(42)).toContain('m.ROWID > 42 ')
  for (const bad of ['1; DROP TABLE message', 1.5, -1, null]) expect(() => queryAfter(bad)).toThrow()
})

test('unreadable_db_says_full_disk_access', async () => {
  const calls = []
  const spawn = (command, args) => {
    calls.push([command, args])
    const child = new EventEmitter()
    child.stdout = new PassThrough()
    child.stderr = new PassThrough()
    child.stderr.on('end', () => child.emit('close', 1))
    setImmediate(() => child.stderr.end('Error: unable to open database "chat.db": authorization denied'))
    return child
  }
  await expect(runQuery('SELECT 1', { spawn, db: 'chat.db' })).rejects.toThrow(FULL_DISK_ACCESS)
  expect(calls).toEqual([['/usr/bin/sqlite3', ['-json', '-readonly', 'chat.db', 'SELECT 1']]])
})
