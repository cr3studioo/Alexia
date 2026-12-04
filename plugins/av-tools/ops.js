// SPDX-License-Identifier: AGPL-3.0-only
import { existsSync } from 'node:fs'
import { realpath } from 'node:fs/promises'
import { basename, dirname, extname, isAbsolute, join, relative, sep } from 'node:path'
import { fileURLToPath } from 'node:url'

/**
 * Typed op in, ffmpeg argument list out. Every path is one argv item of its own; nothing here
 * goes near a shell, and the model never writes an argument.
 */

export const VIDEO = ['mp4', 'webm', 'mkv', 'mov']
export const AUDIO = ['mp3', 'm4a', 'wav', 'ogg', 'flac']
export const FORMATS = [...VIDEO, ...AUDIO, 'gif']

const H264 = ['-c:v', 'libx264', '-preset', 'veryfast', '-crf', '20', '-pix_fmt', 'yuv420p']
const VP9 = ['-c:v', 'libvpx-vp9', '-crf', '32', '-b:v', '0', '-cpu-used', '4', '-row-mt', '1']
const AAC = ['-c:a', 'aac', '-b:a', '160k']
const SOUND = {
  mp4: AAC,
  mov: AAC,
  mkv: AAC,
  webm: ['-c:a', 'libopus', '-b:a', '128k'],
  mp3: ['-c:a', 'libmp3lame', '-q:a', '2'],
  m4a: ['-c:a', 'aac', '-b:a', '192k'],
  wav: ['-c:a', 'pcm_s16le'],
  ogg: ['-c:a', 'libvorbis', '-q:a', '5'],
  flac: ['-c:a', 'flac'],
}
// yuv420p H.264 refuses odd sizes.
const EVEN = 'scale=trunc(iw/2)*2:trunc(ih/2)*2'

const extOf = (path) => extname(path).slice(1).toLowerCase()
const picture = (ext) => (ext === 'webm' ? VP9 : H264)
const encode = (ext, video) => (video && VIDEO.includes(ext) ? [...picture(ext), ...SOUND[ext]] : ['-vn', ...SOUND[ext]])
const evenFilter = (ext, video) => (video && VIDEO.includes(ext) && ext !== 'webm' ? ['-vf', EVEN] : [])
// A playlist inside a "video" must not make ffmpeg reach the network.
const input = (path) => ['-protocol_whitelist', 'file,crypto,data', '-i', path]

function number(value, what, low, high) {
  if (typeof value !== 'number' || !Number.isFinite(value) || value < low || value > high) {
    throw new Error(`${what} must be a number from ${low} to ${high}.`)
  }
  return value
}

function span({ from, to }) {
  number(from, '`from` (seconds)', 0, 1e6)
  number(to, '`to` (seconds)', 0, 1e6)
  if (to <= from) throw new Error('`to` must be after `from`.')
  return ['-ss', String(from), '-to', String(to)]
}

function tempos(factor) {
  const chain = []
  let rest = factor
  while (rest > 2) {
    chain.push(2)
    rest /= 2
  }
  while (rest < 0.5) {
    chain.push(0.5)
    rest /= 0.5
  }
  chain.push(Number(rest.toFixed(6)))
  return chain.map((one) => `atempo=${one}`).join(',')
}

/** Video and audio kbit/s that make `durationS` seconds come to about `targetMb` (10^6 bytes). */
export function shrinkRates(targetMb, durationS, hasAudio) {
  number(targetMb, '`targetMb`', 0.1, 100_000)
  if (!(durationS > 0)) throw new Error('How long that video is could not be read, so it cannot be shrunk to a size.')
  const total = (targetMb * 8000 * 0.95) / durationS
  const audio = hasAudio ? (total > 400 ? 128 : 48) : 0
  const video = Math.floor(total - audio)
  if (video < 50) throw new Error(`${targetMb} MB is too small for a video that long. Ask for more, or trim it first.`)
  return { video, audio }
}

function cut({ from, to, info }, path, ext) {
  span({ from, to })
  const { durationS, video, audio } = info
  if (durationS && from >= durationS) throw new Error('That part starts after the end.')
  const last = durationS > 0 && to >= durationS
  if (from === 0 && last) throw new Error('That would remove everything.')
  // Nothing before the part, or nothing after it: what is left is one piece.
  if (from === 0) return ['-ss', String(to), ...input(path), ...evenFilter(ext, video), ...encode(ext, video)]
  if (last) return ['-to', String(from), ...input(path), ...evenFilter(ext, video), ...encode(ext, video)]

  const graph = []
  const pads = []
  for (const [i, bounds] of [`end=${from}`, `start=${to}`].entries()) {
    if (video) {
      graph.push(`[0:v:0]trim=${bounds},setpts=PTS-STARTPTS[v${i}]`)
      pads.push(`[v${i}]`)
    }
    if (audio) {
      graph.push(`[0:a:0]atrim=${bounds},asetpts=PTS-STARTPTS[a${i}]`)
      pads.push(`[a${i}]`)
    }
  }
  const out = `${video ? '[joined]' : ''}${audio ? '[a]' : ''}`
  graph.push(`${pads.join('')}concat=n=2:v=${video ? 1 : 0}:a=${audio ? 1 : 0}${out}`)
  if (video) graph.push(`[joined]${ext === 'webm' ? 'null' : EVEN}[v]`)
  return [
    ...input(path),
    '-filter_complex', graph.join(';'),
    ...(video ? ['-map', '[v]', ...picture(ext)] : []),
    ...(audio ? ['-map', '[a]', ...SOUND[ext]] : []),
  ]
}

/** `op.infos` are the probes of `op.paths`. True when the files can be joined without re-encoding. */
export function sameStreams(infos) {
  const key = ({ video: v, audio: a }) => JSON.stringify([v?.codec, v?.width, v?.height, v?.fps, a?.codec, a?.rate, a?.channels])
  return infos.every((one) => key(one) === key(infos[0]))
}

/** The concat demuxer's list file. */
export function concatList(paths) {
  return paths
    .map((path) => {
      if (/[\r\n]/.test(path)) throw new Error('A file name with a line break in it cannot be joined.')
      return `file '${path.replaceAll("'", "'\\''")}'\n`
    })
    .join('')
}

function join_({ paths, infos, list }, ext) {
  // `list` is only written when the streams match.
  if (list) return ['-f', 'concat', '-safe', '0', ...input(list), '-c', 'copy']
  const video = Boolean(infos[0].video)
  const audio = Boolean(infos[0].audio)
  if (infos.some((one) => Boolean(one.video) !== video || Boolean(one.audio) !== audio)) {
    throw new Error('Some of those files have a picture or sound and others do not, so they cannot be joined.')
  }
  const { width, height, fps } = infos[0].video ?? {}
  const w = width - (width % 2)
  const h = height - (height % 2)
  const graph = []
  const pads = []
  paths.forEach((_path, i) => {
    if (video) {
      graph.push(
        `[${i}:v:0]scale=${w}:${h}:force_original_aspect_ratio=decrease,pad=${w}:${h}:(ow-iw)/2:(oh-ih)/2,setsar=1,fps=${fps || 30}[v${i}]`,
      )
      pads.push(`[v${i}]`)
    }
    if (audio) {
      graph.push(`[${i}:a:0]aformat=sample_rates=48000:channel_layouts=stereo[a${i}]`)
      pads.push(`[a${i}]`)
    }
  })
  graph.push(`${pads.join('')}concat=n=${paths.length}:v=${video ? 1 : 0}:a=${audio ? 1 : 0}${video ? '[v]' : ''}${audio ? '[a]' : ''}`)
  return [
    ...paths.flatMap(input),
    '-filter_complex', graph.join(';'),
    ...(video ? ['-map', '[v]', ...picture(ext)] : []),
    ...(audio ? ['-map', '[a]', ...SOUND[ext]] : []),
  ]
}

function gif({ from, to, width = 480, fps = 12 }, path) {
  number(width, '`width`', 16, 800)
  number(fps, '`fps`', 1, 20)
  const filter = `fps=${fps},scale='min(${Math.round(width)},iw)':-1:flags=lanczos,split[a][b];[a]palettegen[p];[b][p]paletteuse`
  return [...(from === undefined && to === undefined ? [] : span({ from, to })), ...input(path), '-filter_complex', filter, '-loop', '0']
}

const SUBTITLE_CODEC = { mp4: 'mov_text', mov: 'mov_text', mkv: 'srt', webm: 'webvtt' }

function body(op, path, ext) {
  const video = Boolean(op.info?.video)
  switch (op.type) {
    case 'trim':
      return [...span(op), ...input(path), ...evenFilter(ext, video), ...encode(ext, video)]
    case 'cut':
      return cut(op, path, ext)
    case 'join':
      return join_(op, ext)
    case 'convert':
      if (!FORMATS.includes(op.to)) throw new Error(`It can be converted to ${FORMATS.join(', ')}.`)
      if (op.to === 'gif') return gif({}, path)
      return [...input(path), ...evenFilter(op.to, video), ...encode(op.to, video)]
    case 'extract_audio':
      if (!AUDIO.includes(op.to)) throw new Error(`Sound can be saved as ${AUDIO.join(', ')}.`)
      return [...input(path), '-vn', ...SOUND[op.to]]
    case 'speed': {
      const factor = number(op.factor, '`factor`', 0.25, 4)
      const filters = video ? ['-filter:v', `setpts=PTS/${factor}${ext === 'webm' ? '' : `,${EVEN}`}`] : []
      return [...input(path), ...filters, ...(op.info?.audio ? ['-filter:a', tempos(factor)] : []), ...encode(ext, video)]
    }
    case 'volume': {
      const db = number(op.db, '`db`', -30, 30)
      return [...input(path), ...(video ? ['-c:v', 'copy'] : ['-vn']), '-filter:a', `volume=${db}dB`, ...SOUND[ext]]
    }
    case 'gif':
      span(op)
      return gif(op, path)
    case 'shrink': {
      const rates = shrinkRates(op.targetMb, op.info.durationS, Boolean(op.info.audio))
      const picked = ['-c:v', 'libx264', '-preset', 'medium', '-pix_fmt', 'yuv420p', '-b:v', `${rates.video}k`]
      const pass = ['-pass', String(op.pass), '-passlogfile', op.passlog]
      const head = [...input(path), '-vf', EVEN, ...picked, ...pass]
      if (op.pass === 1) return [...head, '-an', '-f', 'null']
      return [...head, ...(rates.audio ? ['-c:a', 'aac', '-b:a', `${rates.audio}k`] : ['-an'])]
    }
    case 'subtitles': {
      // `op.srt` is a bare name inside ffmpeg's working folder, so the filter needs no escaping.
      if (op.burn) return [...input(path), '-vf', `subtitles=${op.srt},${EVEN}`, ...picture(ext), ...SOUND[ext]]
      const lang = /^[a-z]{3}$/.test(op.lang ?? '') ? ['-metadata:s:s:0', `language=${op.lang}`] : []
      return [
        ...input(path), ...input(op.srt),
        '-map', '0:v', '-map', '0:a?', '-map', '1:0',
        '-c', 'copy', '-c:s', SUBTITLE_CODEC[ext], ...lang,
      ]
    }
    default:
      throw new Error(`${String(op.type)} is not something it can do.`)
  }
}

/** The whole argument list. `-n`: ffmpeg itself refuses to write over a file. */
export function argv(op, path, output) {
  const ext = op.type === 'shrink' ? 'mp4' : extOf(output)
  const target = op.type === 'shrink' && op.pass === 1 ? '-' : output
  return ['-hide_banner', '-nostdin', '-n', ...body(op, path, ext), target]
}

const LABELS = {
  trim: 'trimmed',
  cut: 'cut',
  join: 'joined',
  convert: 'converted',
  shrink: 'smaller',
  extract_audio: 'audio',
  volume: 'volume',
  gif: 'clip',
  subtitles: 'subtitled',
}

/** The extension the result gets. */
export function outputExt(op, path) {
  const from = extOf(path)
  const video = Boolean((op.info ?? op.infos?.[0])?.video)
  if (op.type === 'convert' || op.type === 'extract_audio') return op.to
  if (op.type === 'gif') return 'gif'
  if (op.type === 'shrink') return 'mp4'
  if (op.type === 'subtitles') {
    if (VIDEO.includes(from)) return from
    return op.burn ? 'mp4' : 'mkv'
  }
  if (video) return VIDEO.includes(from) ? from : 'mp4'
  return AUDIO.includes(from) ? from : 'm4a'
}

/** A name beside `path` that nothing has: `name (trimmed).mp4`, then `name (trimmed) (2).mp4`. */
export function outputName(op, path, exists = existsSync) {
  const ext = outputExt(op, path)
  const label = op.type === 'speed' ? `${op.factor}x` : LABELS[op.type]
  const stem = `${basename(path, extname(path))} (${label})`
  for (let n = 1; ; n++) {
    const candidate = join(dirname(path), `${stem}${n === 1 ? '' : ` (${n})`}.${ext}`)
    if (!exists(candidate)) return candidate
  }
}

/** The real path of a file inside one of the MCP roots (links resolved), or a refusal. */
export async function within(path, roots) {
  const outside = 'That file is not there, or it is outside the folders you opened.'
  if (typeof path !== 'string' || !isAbsolute(path)) throw new Error('Give the full path of the file.')
  const real = await realpath(path).catch(() => {
    throw new Error(outside)
  })
  const fold = (p) => (process.platform === 'win32' ? p.toLowerCase() : p)
  for (const root of roots ?? []) {
    const raw = typeof root === 'string' ? root : root?.uri
    if (!raw) continue
    let opened
    try {
      opened = await realpath(raw.startsWith('file:') ? fileURLToPath(raw) : raw)
    } catch {
      continue
    }
    const rel = relative(fold(opened), fold(real))
    if (rel !== '..' && !rel.startsWith(`..${sep}`) && !isAbsolute(rel)) return real
  }
  throw new Error(outside)
}
