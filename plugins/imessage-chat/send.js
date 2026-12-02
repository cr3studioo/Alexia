// SPDX-License-Identifier: AGPL-3.0-only
import { spawn as nodeSpawn } from 'node:child_process'
import { normalize } from './db.js'

/**
 * Writing in the owner's own self-chat with `osascript`. The script is fixed: the recipient and
 * the text come from the environment, never from argv or the script's text.
 */

export const OSASCRIPT = '/usr/bin/osascript'
export const REFUSAL = 'I only write in your own iMessage chat with yourself.'

// NSProcessInfo rather than `system attribute`, which garbles anything that is not ASCII.
export const SCRIPT = `use framework "Foundation"
use scripting additions
set env to current application's NSProcessInfo's processInfo()'s environment()
set theRecipient to (env's objectForKey:"ALEXIA_TO") as text
set theText to (env's objectForKey:"ALEXIA_TEXT") as text
tell application "Messages"
  set theAccount to 1st account whose service type = iMessage
  send theText to participant theRecipient of theAccount
end tell`

export function canSendTo(chat, handles) {
  const to = normalize(chat)
  return to !== '' && handles.map(normalize).includes(to)
}

export function send(chat, text, spawn = nodeSpawn, handles = [], timeoutMs = 60_000) {
  if (!canSendTo(chat, handles)) return Promise.reject(new Error(REFUSAL))
  return new Promise((resolve, reject) => {
    const failed = () => reject(new Error('Messages did not send that. Allow Automation for Messages in System Settings.'))
    // stderr is dropped: a script error can quote the message
    const child = spawn(OSASCRIPT, ['-e', SCRIPT], {
      stdio: 'ignore',
      timeout: timeoutMs,
      env: { ...process.env, ALEXIA_TO: chat, ALEXIA_TEXT: text.replaceAll('\0', '') },
    })
    child.on('error', failed)
    child.on('close', (code) => (code === 0 ? resolve({ id: String(Date.now()) }) : failed()))
  })
}
