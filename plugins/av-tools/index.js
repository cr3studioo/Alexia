// SPDX-License-Identifier: AGPL-3.0-only
import { spawn } from 'node:child_process'
import { existsSync, realpathSync } from 'node:fs'
import { mkdir, mkdtemp, readdir, readFile, rm, stat, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { TextDecoder } from 'node:util'
import { fromJsonSchema, log, plugin } from '@alexia/sdk'
import { createFetcher } from './fetch.js'
import { argv, AUDIO, concatList, FORMATS, outputName, sameStreams, within } from './ops.js'
import { probe } from './probe.js'
import { fromSegments, validate } from './srt.js'

/**
 * Video and audio: one pinned ffmpeg, run with the argument lists ops.js builds. Results are new
 * files beside the originals. File paths and speech are never logged.
 */

const CEILING_MS = 30 * 60_000
/** Well inside the host's two-minute quiet limit on a call. */
const BEAT_MS = 30_000
// shortcut: speech is timed by cutting it into fixed pieces, so a word can be split at an edge;
// use real segment times once `voice.transcribe` gives them.
const PIECE_S = 10
const NO_EARS = 'Nothing installed can listen to make subtitles.'
const SILENCE = 'There was nothing to hear in that file.' // what the voice plugin says for silence

/** One ffmpeg run. `onTime(seconds)` follows `-progress`; the signal kills it. */
function ffmpegRun(program, args, { signal, cwd, onTime } = {}) {
  return new Promise((resolve, reject) => {
    const child = spawn(program, ['-progress', 'pipe:1', '-nostats', ...args], {
      cwd,
      signal,
      killSignal: 'SIGKILL',
      stdio: ['ignore', 'pipe', 'pipe'],
      windowsHide: true,
    })
    let said = ''
    let line = ''
    let failed
    child.stderr.setEncoding('utf8')
    child.stderr.on('data', (chunk) => (said = (said + chunk).slice(-4000)))
    child.stdout.setEncoding('utf8')
    child.stdout.on('data', (chunk) => {
      const lines = (line + chunk).split('\n')
      line = lines.pop()
      for (const one of lines) {
        const at = /^out_time_us=(\d+)/.exec(one)
        if (at) onTime?.(Number(at[1]) / 1e6)
      }
    })
    child.on('error', (error) => (failed = error))
    // Settled on close, not on error: Windows keeps the output locked until the process is gone.
    child.on('close', (code) => {
      if (signal?.aborted) return reject(new Error(signal.reason?.name === 'TimeoutError' ? 'It took over 30 minutes, so it was stopped.' : 'Stopped.'))
      if (failed) return reject(failed)
      if (code === 0) return resolve()
      reject(new Error(`ffmpeg could not do that: ${said.trim().split('\n').slice(-3).join(' ') || `it exited ${code}`}`))
    })
  })
}

export function service({ own, program, roots, capability, answers }) {
  /** A scratch folder of this plugin's, gone afterwards. */
  async function scratch(work) {
    const base = join(await own(), 'tmp')
    await mkdir(base, { recursive: true })
    const dir = await mkdtemp(join(base, 'job-'))
    try {
      return await work(dir)
    } finally {
      await rm(dir, { recursive: true, force: true }).catch(() => {})
    }
  }

  async function speech(ffmpeg, path, info, dir, { signal, progress }) {
    if (!info.audio) throw new Error('That video has no sound to make subtitles from.')
    const split = ['-hide_banner', '-nostdin', '-n', '-protocol_whitelist', 'file,crypto,data', '-i', path, '-vn', '-ac', '1', '-ar', '16000']
    await ffmpegRun(ffmpeg, [...split, '-c:a', 'pcm_s16le', '-f', 'segment', '-segment_time', String(PIECE_S), 'piece%05d.wav'], { cwd: dir, signal })
    const pieces = (await readdir(dir)).filter((name) => /^piece\d+\.wav$/.test(name)).sort()
    const segments = []
    for (const [i, name] of pieces.entries()) {
      signal.throwIfAborted()
      progress((i / pieces.length) * 50, 'Listening')
      const heard = await capability('voice.transcribe', { file: join(dir, name) })
      const text = (heard?.content ?? []).map((block) => (block.type === 'text' ? block.text : '')).join(' ').trim()
      if (!heard || heard.isError) throw new Error(`The speech could not be transcribed: ${text || 'no reason given'}`)
      if (text !== SILENCE) segments.push({ start: i * PIECE_S, end: Math.min((i + 1) * PIECE_S, info.durationS || (i + 1) * PIECE_S), text })
    }
    const srt = fromSegments(segments)
    if (srt === '') throw new Error('There was nothing to hear in that video.')
    return srt
  }

  async function readSrt(path) {
    const bytes = await readFile(path)
    let text
    try {
      text = new TextDecoder('utf-8', { fatal: true }).decode(bytes)
    } catch {
      throw new Error('That subtitle file is not UTF-8. Save it as UTF-8 and try again.')
    }
    return validate(text)
  }

  /** Runs one op and says what it made. A half-made result is removed. */
  async function make(type, args, { signal, progress }) {
    const opened = await roots()
    const paths = []
    if (type === 'join') {
      if (!Array.isArray(args.paths) || args.paths.length < 2) throw new Error('Give at least two files to join.')
      for (const path of args.paths) paths.push(await within(path, opened))
    } else paths.push(await within(args.path, opened))
    const srtPath = type === 'subtitles' && args.srt ? await within(args.srt, opened) : undefined
    if (type === 'subtitles' && !srtPath && !(await answers('voice.transcribe'))?.answers) throw new Error(NO_EARS)

    const ffmpeg = await program()
    const stop = AbortSignal.any([...(signal ? [signal] : []), AbortSignal.timeout(CEILING_MS)])
    const infos = []
    for (const path of paths) infos.push(await probe(ffmpeg, path, { signal: stop }))
    const [source] = paths
    // Only the typed arguments: nothing else the model sends may reach the argument list.
    const { from, to, factor, db, width, fps, targetMb, burn, lang } = args
    const op = { type, from, to, factor, db, width, fps, targetMb, burn, lang, paths, info: infos[0], infos }
    if ((type === 'gif' || type === 'shrink' || (type === 'subtitles' && args.burn)) && !op.info.video) {
      throw new Error('That file has no picture.')
    }
    if ((type === 'volume' || type === 'extract_audio') && !op.info.audio) throw new Error('That file has no sound.')

    return scratch(async (dir) => {
      let total = infos[0].durationS
      if (type === 'trim' || type === 'gif') total = args.to - args.from
      if (type === 'cut') total -= args.to - args.from
      if (type === 'speed') total /= args.factor
      if (type === 'join') {
        total = infos.reduce((sum, one) => sum + one.durationS, 0)
        if (sameStreams(infos)) {
          op.list = join(dir, 'list.txt')
          await writeFile(op.list, concatList(paths))
        }
      }
      if (type === 'subtitles') {
        const srt = srtPath ? await readSrt(srtPath) : await speech(ffmpeg, source, op.info, dir, { signal: stop, progress })
        await writeFile(join(dir, 'subs.srt'), srt)
        op.srt = 'subs.srt'
      }
      const output = outputName(op, source)
      const passes = type === 'shrink' ? [1, 2] : [undefined]
      // Progress must only ever climb: transcribing took the first half.
      const start = type === 'subtitles' && !srtPath ? 50 : 0
      const share = (100 - start) / passes.length
      let existed = false
      try {
        for (const [i, pass] of passes.entries()) {
          const line = argv({ ...op, pass, passlog: join(dir, 'pass') }, source, output)
          existed = pass !== 1 && existsSync(output)
          if (existed) throw new Error('A file with the new name has just appeared, so nothing was written.')
          await ffmpegRun(ffmpeg, line, {
            cwd: dir,
            signal: stop,
            onTime: (at) => progress(start + share * (i + (total > 0 ? Math.min(1, at / total) : 0)), 'Working'),
          })
        }
      } catch (error) {
        if (!existed) await rm(output, { force: true }).catch(() => {})
        throw error
      }
      const made = await probe(ffmpeg, output).catch(() => ({ durationS: 0 }))
      const sizeMb = Math.round((await stat(output)).size / 1e4) / 100
      return { path: output, sizeMb, durationS: made.durationS }
    })
  }

  return {
    make,
    async look({ path }, { signal }) {
      const real = await within(path, await roots())
      return probe(await program(), real, { signal })
    },
  }
}

const str = (description) => ({ type: 'string', description })
const num = (description, minimum, maximum) => ({ type: 'number', description, minimum, maximum })
const FILE = str('The full path of the file, in a folder the user opened.')
const FROM = num('Start, in seconds.', 0)
const TO = num('End, in seconds.', 0)

const TOOLS = [
  ['trim', 'Keep only the part of a video or recording between two times.', { path: FILE, from: FROM, to: TO }, ['path', 'from', 'to']],
  ['cut', 'Remove the part between two times and join what is left.', { path: FILE, from: FROM, to: TO }, ['path', 'from', 'to']],
  ['join', 'Join videos, or recordings, one after another in the order given.', { paths: { type: 'array', items: { type: 'string' }, minItems: 2, description: 'Full paths of the files, in order.' } }, ['paths']],
  ['convert', 'Save a video or recording in another format.', { path: FILE, to: { type: 'string', enum: FORMATS } }, ['path', 'to']],
  ['shrink', 'Make a video small enough to send: an MP4 of about the size asked for.', { path: FILE, targetMb: num('The size wanted, in MB.', 0.1) }, ['path', 'targetMb']],
  ['extract_audio', 'Save the sound of a video as an audio file.', { path: FILE, to: { type: 'string', enum: AUDIO } }, ['path', 'to']],
  ['speed', 'Make a video or recording faster or slower.', { path: FILE, factor: num('2 is twice as fast.', 0.25, 4) }, ['path', 'factor']],
  ['volume', 'Make the sound louder or quieter.', { path: FILE, db: num('Decibels to add; negative is quieter.', -30, 30) }, ['path', 'db']],
  ['gif', 'Make a GIF from part of a video.', { path: FILE, from: FROM, to: TO, width: num('Pixels wide. Default 480.', 16, 800), fps: num('Frames per second. Default 12.', 1, 20) }, ['path', 'from', 'to']],
  ['subtitles', 'Add subtitles to a video, from an .srt file or, without one, from the speech in it.', { path: FILE, srt: str('Full path of an .srt file. Leave out to make them from speech.'), burn: { type: 'boolean', description: 'True draws them into the picture; false adds a track that can be turned off.' }, lang: str('Three-letter language code of the track, such as eng or ces.') }, ['path', 'burn']],
]

const reply = (data, text = JSON.stringify(data)) => ({ content: [{ type: 'text', text }], structuredContent: data })
const refuse = (error) => ({ isError: true, content: [{ type: 'text', text: String(error?.message ?? error) }] })

async function main() {
  const alexia = plugin()
  const own = async () => (await alexia.host()).paths.ownDir
  let fetcher
  const files = async () => (fetcher ??= createFetcher(await own()))
  const report = async () => {
    const ready = (await files()).ready()
    await alexia.status('status', ready ? '● Ready' : '■ ffmpeg not downloaded').catch(() => {})
  }

  let fetching
  /** The ffmpeg program, downloaded first if this is the first time. One download at a time. */
  async function program(signal, onBytes) {
    const f = await files()
    if (!f.ready()) {
      // shortcut: a second caller waits on the first's download, and its Stop or progress is not its own.
      fetching ??= f
        .fetch(onBytes, signal)
        .finally(() => (fetching = undefined))
      await fetching
      await report()
    }
    return f.program()
  }

  /** One call's progress: it only climbs, and a first download takes 0..100 before the work's. */
  const calls = (ctx) => {
    let base = 0
    let last = -1
    let said = 'Working'
    const climb = (value, message) => {
      if (value <= last) return
      last = value
      if (message) said = message
      alexia.progress(ctx, value, base + 100, message)
    }
    return {
      // A transcription or an ffmpeg run of unknown length can sit on one value for minutes;
      // a hair more keeps the host's call open (P7-42) and the bar still only climbs.
      beat: () => climb(Math.max(last, 0) + 0.001, said),
      signal: ctx?.mcpReq?.signal,
      program: () =>
        program(ctx?.mcpReq?.signal, (done, total) => {
          climb(Math.floor((done / total) * 99), 'Downloading ffmpeg')
          base = 100
        }),
      progress: (percent, message) => climb(base + percent, message),
    }
  }

  const run = (ctx) => {
    const how = calls(ctx)
    const work = service({
      own,
      program: how.program,
      roots: async () => (await alexia.server.server.listRoots()).roots ?? [],
      capability: (cap, args) => alexia.capability(cap, args),
      answers: (cap) => alexia.answers(cap),
    })
    return { work, how }
  }

  const tool = (name, description, properties, required, readOnly, handler) =>
    alexia.tool(
      name,
      {
        description,
        inputSchema: fromJsonSchema({ type: 'object', properties, required }),
        annotations: { readOnlyHint: readOnly, destructiveHint: false, openWorldHint: false },
      },
      async (args, ctx) => {
        try {
          return await handler(args ?? {}, ctx)
        } catch (error) {
          log.warn(`${name} failed (${String(error?.name)})`)
          return refuse(error)
        }
      },
    )

  for (const [name, description, properties, required] of TOOLS) {
    tool(name, `${description} Saves a new file beside the original.`, properties, required, false, async (args, ctx) => {
      const { work, how } = run(ctx)
      const beating = setInterval(how.beat, BEAT_MS)
      let made
      try {
        made = await work.make(name, args, how)
      } finally {
        clearInterval(beating)
      }
      return reply(made, `Saved ${made.path} (${made.sizeMb} MB, ${Math.round(made.durationS)} s).`)
    })
  }

  tool('probe', 'How long a video or recording is, and what is in it.', { path: FILE }, ['path'], true, async (args, ctx) => {
    const { work, how } = run(ctx)
    return reply(await work.look(args, how))
  })

  tool('install', 'Download ffmpeg now rather than on first use.', {}, [], false, async (_args, ctx) => {
    await program(ctx?.mcpReq?.signal, (done, total) => alexia.progress(ctx, done, total, 'Downloading ffmpeg'))
    await report()
    return { content: [{ type: 'text', text: 'ffmpeg is on this computer.' }] }
  })

  await alexia.start()
  await report().catch((error) => log.warn('could not report state', error))
  log.info(`${alexia.manifest.name} is ready`)
}

/** True when run as the entry point, so importing it never attaches to stdio. */
function isEntry() {
  if (!process.argv[1]) return false
  try {
    return import.meta.url === pathToFileURL(realpathSync(process.argv[1])).href
  } catch {
    return false
  }
}

if (isEntry()) await main()
