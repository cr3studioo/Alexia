// SPDX-License-Identifier: AGPL-3.0-only
import * as expression from './expression.js'
import * as fish from './fish.js'

const refuse = (text) => ({ isError: true, content: [{ type: 'text', text }] })

/**
 * The `render` tool's answer. `picked` is `chosen()`'s result; `say` is `fish.say`; `annotate`
 * is index.js's (sampling); both are seams the test replaces.
 * @returns MCP tool result: { content: [{ type: 'audio', data: base64, mimeType }] } or { isError, content: [text] }
 */
export async function renderAudio({ picked, text, format = 'ogg', mood, signal }, { say, annotate }) {
  const words = String(text ?? '').trim()
  if (!words) return refuse('There was nothing to say.')
  if (format !== 'ogg' && format !== 'wav') return refuse('format is ogg or wav.')
  // The fish family has no default voice, so `picked.voice` can be absent.
  const id = fish.idOf(picked.voice ?? '')
  if (id === undefined || !picked.key) {
    return refuse('Only a cloned voice returns audio a message can carry. Piper makes WAV, and converting it would mean ffmpeg.')
  }
  // Checked against the list because an unknown tag is spoken aloud rather than dropped.
  const marked = expression.MARKERS.has(mood) ? `[${mood}] ${words}`
    : picked.expressive ? await annotate(words)
    : words
  const wav = format === 'wav'
  try {
    const audio = await say(picked.key, { text: marked, id, format: wav ? 'wav' : 'opus', signal })
    return { content: [{ type: 'audio', data: audio.toString('base64'), mimeType: wav ? 'audio/wav' : 'audio/ogg' }] }
  } catch (error) {
    const why = error instanceof Error ? error.message : String(error)
    // fish.say's own messages already name the vendor.
    return refuse(why.startsWith('fish.audio') ? why : `fish.audio could not say it: ${why}`)
  }
}
