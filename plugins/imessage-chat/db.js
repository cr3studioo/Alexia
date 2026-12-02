// SPDX-License-Identifier: AGPL-3.0-only
import { spawn as nodeSpawn } from 'node:child_process'
import { homedir } from 'node:os'
import { join } from 'node:path'

/**
 * Reading `chat.db` with macOS's own sqlite3, and the D217 filter: only the owner's chat with
 * their own handle. Message text and handles are never logged.
 */

export const SQLITE = '/usr/bin/sqlite3'
export const CHAT_DB = join(homedir(), 'Library', 'Messages', 'chat.db')
export const FULL_DISK_ACCESS =
  'I can’t read Messages. Give Full Disk Access to the program that runs Alexia’s plugins, in System Settings, Privacy & Security.'

/** Apple counts from 2001-01-01. */
const APPLE_EPOCH_MS = 978_307_200_000
const MAX_BYTES = 10 * 1024 * 1024
const ECHO_MS = 10 * 60 * 1000

export const LAST_QUERY = 'SELECT COALESCE(MAX(ROWID), 0) AS last FROM message'

/** `:after` is the only thing ever replaced, and only by an integer. Tapbacks and group events are left out. */
export const QUERY = `
SELECT m.ROWID AS rowid, m.guid AS guid, m.text AS text, hex(m.attributedBody) AS body,
  m.is_from_me AS from_me, m.date AS date, c.chat_identifier AS chat, c.style AS style,
  (SELECT json_group_array(h.id) FROM chat_handle_join j JOIN handle h ON h.ROWID = j.handle_id
    WHERE j.chat_id = c.ROWID) AS participants,
  (SELECT json_group_array(json_object('path', a.filename, 'name', a.transfer_name, 'mime', a.mime_type, 'size', a.total_bytes))
    FROM message_attachment_join k JOIN attachment a ON a.ROWID = k.attachment_id
    WHERE k.message_id = m.ROWID) AS attachments
FROM message m
JOIN chat_message_join cm ON cm.message_id = m.ROWID
JOIN chat c ON c.ROWID = cm.chat_id
WHERE m.ROWID > :after AND m.item_type = 0 AND m.associated_message_type = 0
ORDER BY m.ROWID
LIMIT 200`

export function queryAfter(rowid) {
  if (!Number.isSafeInteger(rowid) || rowid < 0) throw new Error('The last message number is not a number.')
  return QUERY.replace(':after', String(rowid))
}

/** A phone number without its spacing, or an address in lower case. */
export function normalize(handle) {
  const said = String(handle ?? '').trim().toLowerCase()
  return said.includes('@') ? said : said.replace(/[^\d+]/g, '')
}

export const parseHandles = (setting) => String(setting ?? '').split(',').map(normalize).filter(Boolean)

/** Runs one query and resolves with sqlite3's JSON output (empty when there are no rows). */
export function runQuery(sql, { spawn = nodeSpawn, db = CHAT_DB, timeoutMs = 30_000 } = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(SQLITE, ['-json', '-readonly', db, sql], { stdio: ['ignore', 'pipe', 'pipe'], timeout: timeoutMs })
    let out = ''
    let err = ''
    child.stdout.setEncoding('utf8')
    child.stderr.setEncoding('utf8')
    child.stdout.on('data', (chunk) => (out += chunk))
    child.stderr.on('data', (chunk) => (err += chunk))
    child.on('error', () => reject(new Error('sqlite3 could not be started.')))
    child.on('close', (code) => {
      if (code === 0) return resolve(out)
      const denied = /unable to open|authorization denied|not permitted|permission denied/i.test(err)
      reject(new Error(denied ? FULL_DISK_ACCESS : 'Messages could not be read just now.'))
    })
  })
}

/**
 * Apple's typedstream: after the class name `NSString` comes a `+`, a length (one byte, or
 * 0x81 and two bytes, or 0x82 and four, little-endian) and that many bytes of UTF-8.
 */
export function decodeAttributedBody(hexOrBuffer) {
  const bytes = typeof hexOrBuffer === 'string' ? Buffer.from(hexOrBuffer, 'hex') : Buffer.from(hexOrBuffer ?? [])
  const name = bytes.indexOf('NSString')
  if (name < 0) return ''
  const plus = bytes.indexOf(0x2b, name + 'NSString'.length)
  if (plus < 0) return ''
  let at = plus + 1
  const wide = bytes[at] === 0x81 ? 2 : bytes[at] === 0x82 ? 4 : 0
  if (at + wide >= bytes.length) return ''
  const length = wide ? bytes.readUIntLE(at + 1, wide) : bytes[at]
  at += 1 + wide
  return bytes.subarray(at, at + length).toString('utf8')
}

const list = (json) => JSON.parse(json || '[]')

/** The highest row number in a query's output, whoever's the rows are. */
export const lastRowid = (json, before) => (json.trim() ? JSON.parse(json) : []).reduce((most, row) => Math.max(most, row.rowid), before)

/**
 * `ChatIn`s for the rows of the owner's own self-chat; everything else is dropped. `files` hold
 * `{name, mime, path}` still to be read, and `fromMe` is the row's own flag, for `createEchoes`.
 */
export function parseRows(json, handles, home = homedir()) {
  if (!json.trim()) return []
  const own = new Set(handles.map(normalize))
  const taken = new Set()
  const messages = []
  for (const row of JSON.parse(json)) {
    const chat = normalize(row.chat)
    const participants = list(row.participants).map(normalize)
    // style 45 is a one-to-one chat; a group is 43, even one with a single other person left
    if (row.style !== 45 || !own.has(chat) || participants.length !== 1 || !own.has(participants[0])) continue
    if (taken.has(row.guid)) continue
    taken.add(row.guid)
    // U+FFFC marks where an attachment sits in the text
    const text = (row.text ?? decodeAttributedBody(row.body ?? '')).replaceAll('￼', '').trim()
    const files = list(row.attachments)
      .filter((file) => file.path && !(file.size > MAX_BYTES))
      .map((file) => ({
        name: file.name ?? file.path.split('/').pop(),
        mime: file.mime ?? 'application/octet-stream',
        path: join(file.path.replace(/^~(?=\/)/, () => home)),
      }))
    if (!text && files.length === 0) continue
    messages.push({
      chat: row.chat,
      id: row.guid,
      fromSelf: true,
      sender: row.chat,
      text,
      files,
      // nanoseconds on current macOS, seconds on old ones
      at: APPLE_EPOCH_MS + (row.date > 1e11 ? Math.round(row.date / 1e6) : row.date * 1000),
      fromMe: row.from_me === 1,
    })
  }
  return messages
}

/**
 * A self-chat holds every message twice (sent and received), and her own replies land in it too.
 * `take` is false for a second copy and for anything she wrote, so she never answers herself.
 */
export function createEchoes(now = Date.now) {
  const guids = new Set()
  let expected = []
  const key = (text, files = []) => JSON.stringify([text.replaceAll('￼', '').trim(), files.map((file) => file.name)])
  const expect = (what, fromMe) => {
    const entry = { what, fromMe, at: now() }
    expected.push(entry)
    return entry
  }
  return {
    /** Call before sending; the returned function takes it back if the send fails. */
    sending(text) {
      const both = [expect(key(text), true), expect(key(text), false)]
      return () => (expected = expected.filter((entry) => !both.includes(entry)))
    },
    take(message) {
      if (guids.has(message.id)) return false
      guids.add(message.id)
      if (guids.size > 1000) guids.delete(guids.values().next().value)
      expected = expected.filter((entry) => now() - entry.at < ECHO_MS)
      const what = key(message.text, message.files)
      const twin = expected.findIndex((entry) => entry.what === what && entry.fromMe === message.fromMe)
      if (twin >= 0) {
        expected.splice(twin, 1)
        return false
      }
      expect(what, !message.fromMe)
      return true
    },
  }
}
