// SPDX-License-Identifier: AGPL-3.0-only
import { realpathSync } from 'node:fs'
import { pathToFileURL } from 'node:url'
import { fromJsonSchema, log, plugin } from '@alexia/sdk'
import { createMac } from './macos.js'
import { createWindows } from './windows.js'

/**
 * Now playing — `music.now` from the operating system's media session (CO-08). No audio is read.
 *
 * **What is playing is private.** No title, artist or app is ever logged.
 *
 * It only starts serving when run as the entry point, so importing it (as the tests do)
 * never attaches to stdio.
 */

const alexia = plugin()

const backend = process.platform === 'win32' ? createWindows() : process.platform === 'darwin' ? createMac() : null

/** Adds `since`: when this track was first seen playing, kept until it stops or changes. */
export function createNow(ask, clock = () => new Date()) {
  let track = null
  return async () => {
    const answer = await ask()
    if (!answer.playing) {
      track = null
      return answer
    }
    const key = JSON.stringify([answer.title, answer.artist, answer.app])
    if (track?.key !== key) track = { key, since: clock().toISOString() }
    return { ...answer, since: track.since }
  }
}

const now = createNow(async () => (backend ? backend.now() : { playing: false }))

alexia.tool(
  'now',
  {
    description: 'What music or video is playing on this computer right now: title, artist and app. Read-only.',
    inputSchema: fromJsonSchema({ type: 'object', properties: {} }),
    annotations: { readOnlyHint: true, openWorldHint: false },
    // Bound only where there is a media session to read.
    _meta: backend ? { 'alexia/provides': ['music.now'] } : {},
  },
  async () => {
    const answer = await now()
    return { content: [{ type: 'text', text: JSON.stringify(answer) }], structuredContent: answer }
  },
)

if (isEntry()) {
  // The helper process must not outlive this one.
  process.on('exit', () => backend?.stop())
  await alexia.start()
  log.info(`${alexia.manifest.name} is ready`)
}

/** True when run as the entry point (argv[1] resolved through links, as Node resolves import.meta.url). */
function isEntry() {
  if (!process.argv[1]) return false
  try {
    return import.meta.url === pathToFileURL(realpathSync(process.argv[1])).href
  } catch {
    return false
  }
}

export default alexia
