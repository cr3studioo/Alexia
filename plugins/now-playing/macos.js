// SPDX-License-Identifier: AGPL-3.0-only
import { execFile } from 'node:child_process'

/**
 * Music and Spotify, and no other app. Each is first asked whether it is running, which starts
 * nothing; only a running one is told anything, in a second script, because AppleScript looks an
 * app up when it compiles a `tell` and asks the person where it is when it is not installed.
 */
export const PLAYERS = ['Spotify', 'Music']

export const runningScript = (app) => `application "${app}" is running`

export const trackScript = (app) => `tell application "${app}"
if player state is playing then return (name of current track) & linefeed & (artist of current track)
return ""
end tell`

function osascript(script) {
  return new Promise((resolve, reject) => {
    execFile('/usr/bin/osascript', ['-e', script], { timeout: 10_000 }, (error, out) => (error ? reject(error) : resolve(out)))
  })
}

export function createMac({ run = osascript } = {}) {
  return {
    async now() {
      for (const app of PLAYERS) {
        try {
          if ((await run(runningScript(app))).trim() !== 'true') continue
          const [title, artist] = (await run(trackScript(app))).replace(/\n$/, '').split('\n')
          if (title) return { playing: true, title, ...(artist && { artist }), app }
        } catch {
          // Not allowed to ask, or it quit in between: the next player may still answer.
        }
      }
      return { playing: false }
    },
    stop() {},
  }
}
