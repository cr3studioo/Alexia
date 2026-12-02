// SPDX-License-Identifier: AGPL-3.0-only

/** SubRip text: made from timed segments, and checked before ffmpeg is given it. */

const pad = (n, width = 2) => String(n).padStart(width, '0')

function timecode(seconds) {
  const ms = Math.max(0, Math.round(seconds * 1000))
  return `${pad(Math.floor(ms / 3_600_000))}:${pad(Math.floor(ms / 60_000) % 60)}:${pad(Math.floor(ms / 1000) % 60)},${pad(ms % 1000, 3)}`
}

/** `segments`: `{start, end, text}`, times in seconds. Empty ones are left out. */
export function fromSegments(segments) {
  return segments
    .map((one) => ({ ...one, text: String(one.text ?? '').replace(/\s+/g, ' ').trim() }))
    .filter((one) => one.text !== '')
    .map((one, i) => `${i + 1}\n${timecode(one.start)} --> ${timecode(one.end)}\n${one.text}\n`)
    .join('\n')
}

const TIMING = /^\d+:\d\d:\d\d[,.]\d{1,3}\s*-->\s*\d+:\d\d:\d\d[,.]\d{1,3}/

/** The text with plain newlines and no BOM, or an Error if there is not one timed line in it. */
export function validate(srt) {
  const text = String(srt).replace(/^\uFEFF/, '').replace(/\r\n?/g, '\n')
  if (!text.split('\n').some((line) => TIMING.test(line.trim()))) {
    throw new Error('That is not an .srt subtitle file: it has no timed lines.')
  }
  return text
}
