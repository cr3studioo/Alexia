// SPDX-License-Identifier: AGPL-3.0-only
import { readdir, readFile, rm } from 'node:fs/promises'
import { join } from 'node:path'
import { stamp } from './chunks.js'

/** A YouTube video's words. yt-dlp is run by whoever calls this (`run`), so a test needs no network. */

export const NOT_YOUTUBE = 'That is not a YouTube video link. Give a youtube.com or youtu.be address.'
export const NO_TRANSCRIBER = 'This video has no captions and nothing installed can listen to it.'
export const LONGEST_S = 90 * 60
const NOT_AVAILABLE = -32050
const HOSTS = new Set(['youtube.com', 'www.youtube.com', 'm.youtube.com', 'youtu.be'])

/** The 11-character id of a video link, or `null` for anything that is not one. */
export function videoId(url) {
  let parsed
  try {
    parsed = new URL(String(url).trim())
  } catch {
    return null
  }
  if (!['https:', 'http:'].includes(parsed.protocol) || !HOSTS.has(parsed.hostname)) return null
  const parts = parsed.pathname.split('/').filter(Boolean)
  const id =
    parsed.hostname === 'youtu.be' ? parts[0]
    : parts[0] === 'watch' ? parsed.searchParams.get('v')
    : ['shorts', 'live', 'embed', 'v'].includes(parts[0]) ? parts[1]
    : null
  return /^[A-Za-z0-9_-]{11}$/.test(id ?? '') ? id : null
}

const ENTITIES = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'", '#39': "'", nbsp: ' ' }

/**
 * WebVTT to `[{t, text}]`, one per spoken line. YouTube's automatic captions roll: each cue repeats
 * the line before and adds one, so a line equal to one of the last two kept is dropped.
 */
export function parseVtt(vtt) {
  const out = []
  for (const block of String(vtt).replace(/\r/g, '').split(/\n\n+/)) {
    const lines = block.split('\n')
    const at = lines.findIndex((line) => line.includes('-->'))
    if (at === -1) continue
    const time = /(?:(\d+):)?(\d\d):(\d\d)[.,]\d+\s*-->/.exec(lines[at])
    if (!time) continue
    const t = Number(time[1] ?? 0) * 3600 + Number(time[2]) * 60 + Number(time[3])
    for (const raw of lines.slice(at + 1)) {
      const text = raw
        .replace(/<[^>]*>/g, '')
        .replace(/&(amp|lt|gt|quot|apos|#39|nbsp);/g, (_, name) => ENTITIES[name])
        .replace(/\s+/g, ' ')
        .trim()
      if (text === '' || out.slice(-2).some((one) => one.text === text)) continue
      out.push({ t, text })
    }
  }
  return out
}

/** `<id>.<lang>.vtt` files: the asked language first, then English, then whatever came. */
function bestCaptions(names, lang) {
  const found = names.filter((name) => name.endsWith('.vtt'))
  const of = (name) => name.split('.').at(-2)
  for (const wanted of [lang, 'en']) {
    const hit = found.find((name) => of(name) === wanted) ?? found.find((name) => of(name).startsWith(`${wanted}-`))
    if (hit) return hit
  }
  return found[0]
}

/**
 * @param run `(args) => Promise`: yt-dlp with these arguments
 * @param capability the plugin's `alexia.capability`
 * @param dir an empty folder inside the plugin's own, which the caller removes afterwards
 */
export async function readVideo({ url, lang = 'en', dir, run, capability }) {
  const id = videoId(url)
  if (!id) throw new Error(NOT_YOUTUBE)
  if (!/^[A-Za-z]{2,3}(-[A-Za-z0-9]{1,8})*$/.test(lang)) throw new Error(`"${lang}" is not a language code such as en or cs.`)
  // Rebuilt from the id: nothing else the person pasted reaches the command line.
  const watch = `https://www.youtube.com/watch?v=${id}`
  const common = ['--ignore-config', '--no-cache-dir', '--no-playlist', '--no-progress', '-P', dir, '-o', '%(id)s.%(ext)s']

  let failed
  try {
    await run([
      ...common,
      '--skip-download', '--write-info-json', '--write-subs', '--write-auto-subs',
      '--sub-langs', `${lang},en.*`, '--sub-format', 'vtt',
      '--', watch,
    ])
  } catch (error) {
    // One subtitle track refused (a 429, usually) fails the whole run after the rest is written.
    failed = error
  }
  let info
  try {
    info = JSON.parse(await readFile(join(dir, `${id}.info.json`), 'utf8'))
  } catch {
    throw failed ?? new Error('yt-dlp told nothing about that video.')
  }
  const about = {
    id,
    title: String(info.title ?? id),
    channel: String(info.channel ?? info.uploader ?? ''),
    durationS: Math.round(Number(info.duration) || 0),
  }

  const captions = bestCaptions(await readdir(dir), lang)
  if (captions) {
    const lines = parseVtt(await readFile(join(dir, captions), 'utf8'))
    if (lines.length > 0) {
      return { ...about, stamped: true, transcript: lines.map((one) => `${stamp(one.t)} ${one.text}`).join('\n') }
    }
  }
  // A caption track that exists but could not be fetched is not "no captions".
  if (failed) throw failed

  if (about.durationS === 0 || about.durationS > LONGEST_S) {
    throw new Error('This video has no captions, and only videos up to 90 minutes can be listened to.')
  }
  await run([...common, '-f', 'bestaudio', '-x', '--audio-format', 'mp3', '--', watch])
  const audio = join(dir, `${id}.mp3`)
  let heard
  try {
    heard = await capability('voice.transcribe', { file: audio })
  } catch (error) {
    if (error?.code === NOT_AVAILABLE) throw new Error(NO_TRANSCRIBER, { cause: error })
    throw error
  } finally {
    await rm(audio, { force: true })
  }
  const text = (heard.content ?? []).flatMap((part) => (part.type === 'text' ? [part.text] : [])).join('\n').trim()
  if (heard.isError === true || text === '') throw new Error(text || 'Nothing could be heard in this video.')
  return { ...about, stamped: false, transcript: text }
}
