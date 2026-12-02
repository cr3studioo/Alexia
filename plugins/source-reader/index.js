// SPDX-License-Identifier: AGPL-3.0-only
import { createHash } from 'node:crypto'
import { realpathSync } from 'node:fs'
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { fromJsonSchema, plugin } from '@alexia/sdk'
import { chunk, rank, stamp } from './chunks.js'
import { ensureYtDlp, getText, run, savePdf } from './fetch.js'
import { readPaper } from './paper.js'
import { NOT_YOUTUBE, readVideo, videoId } from './video.js'

/**
 * Source reader: a YouTube video's transcript or a paper's text, kept in this plugin's folder and
 * answered from in pieces. It depends on `voice.transcribe` and `document.extract`, never on who
 * provides them.
 */

const alexia = plugin()

const said = (data, text = JSON.stringify(data)) => ({ content: [{ type: 'text', text }], structuredContent: data })
const refuse = (text) => ({ isError: true, content: [{ type: 'text', text }] })
const object = (properties, required) => fromJsonSchema({ type: 'object', properties, ...(required && { required }) })
const string = (description) => ({ type: 'string', description })
const FETCHES = { readOnlyHint: false, destructiveHint: false, openWorldHint: true }
const RO = { readOnlyHint: true, destructiveHint: false, openWorldHint: false }

const own = async () => (await alexia.host()).paths.ownDir
// Ids hold slashes and colons, so the file is named by a hash of the id.
const fileOf = (dir, id) => join(dir, 'sources', `${createHash('sha256').update(id).digest('hex').slice(0, 24)}.json`)

/** A fresh folder for one call's downloads, removed whatever happens. */
async function borrowing(work) {
  const root = join(await own(), 'work')
  await mkdir(root, { recursive: true })
  const dir = await mkdtemp(join(root, 'one-'))
  try {
    return await work(dir)
  } finally {
    await rm(dir, { recursive: true, force: true })
  }
}

async function keep(source) {
  const { id, kind, title, url } = source
  const path = fileOf(await own(), id)
  await mkdir(dirname(path), { recursive: true })
  await writeFile(path, JSON.stringify(source))
  await alexia.storage.delete('sources', { id })
  await alexia.storage.insert('sources', { id, kind, title, url, added_at: Date.now(), path })
}

async function kept(id, kind) {
  try {
    const found = JSON.parse(await readFile(fileOf(await own(), String(id)), 'utf8'))
    if (found.kind === kind) return found
  } catch {
    // not there, said below
  }
  throw new Error(`Nothing called ${id} has been read. sources_list shows what has.`)
}

const tool = (name, config, handler) =>
  alexia.tool(name, config, async (args, ctx) => {
    try {
      return await handler(args, ctx)
    } catch (error) {
      return refuse(String(error?.message ?? error))
    }
  })

tool(
  'video_read',
  {
    description: 'Get the transcript of a YouTube video and keep it, so it can be asked about with video_ask. Takes a youtube.com or youtu.be link.',
    inputSchema: object({ url: string('The video link.'), lang: string('Preferred caption language, such as en or cs.') }, ['url']),
    annotations: FETCHES,
  },
  async ({ url, lang }, ctx) => {
    if (!videoId(url)) return refuse(NOT_YOUTUBE)
    const signal = ctx.mcpReq.signal
    const program = await ensureYtDlp(await own(), {
      signal,
      onProgress: (done, total) => alexia.progress(ctx, done, total, 'Downloading yt-dlp'),
    })
    const video = await borrowing((dir) =>
      readVideo({
        url,
        lang: lang || undefined,
        dir,
        // YouTube needs a JavaScript runtime to be read; the Node running this is one.
        run: (args) => run(program, ['--js-runtimes', `node:${process.execPath}`, ...args], { signal }),
        capability: (cap, args) => alexia.capability(cap, args),
      }),
    )
    const { id, title, channel, durationS, stamped, transcript } = video
    await keep({ id, kind: 'video', title, url: `https://youtu.be/${id}`, channel, durationS, stamped, transcript })
    return said({ id, title, channel, durationS, transcriptChars: transcript.length })
  },
)

tool(
  'video_ask',
  {
    description: 'The parts of a read video’s transcript that best match a question, with timestamps and links. Answer from them only.',
    inputSchema: object({ id: string('The id video_read returned.'), question: string('What to look for.') }, ['id', 'question']),
    annotations: RO,
  },
  async ({ id, question }) => {
    const video = await kept(id, 'video')
    // Heard audio has no stamps, so it is cut like any other text.
    const best = rank(chunk(video.transcript, { keepStamps: video.stamped }), question).slice(0, 6)
    const found = best.map((one) => ({
      text: one.text,
      ...(one.t !== undefined && { at: stamp(one.t), link: `https://youtu.be/${video.id}?t=${one.t}` }),
    }))
    const head = `From the transcript of "${video.title}"${video.stamped ? '' : ' (heard from the audio, so it has no timestamps)'}:`
    const text = [head, ...found.map((one) => (one.at ? `${one.at} ${one.link}\n${one.text}` : one.text))].join('\n\n')
    return said({ id: video.id, chunks: found }, text)
  },
)

tool(
  'paper_read',
  {
    description: 'Fetch a research paper’s open-access text and keep it, so it can be asked about with paper_ask. Takes an arXiv id or link, a DOI, or a title.',
    inputSchema: object({ ref: string('arXiv:2401.01234, an arXiv link, a DOI, or the title.') }, ['ref']),
    annotations: FETCHES,
  },
  async ({ ref }, ctx) => {
    const signal = ctx.mcpReq.signal
    const paper = await borrowing((dir) =>
      readPaper({
        ref,
        fetchText: (url) => getText(url, { signal }),
        fetchPdf: (url) => savePdf(url, join(dir, 'paper.pdf'), { signal }),
        capability: (cap, args) => alexia.capability(cap, args),
      }),
    )
    const { id, title, authors, year, url, sections } = paper
    await keep({ id, kind: 'paper', title, url, authors, year, sections })
    return said({ id, title, authors, year, sections: sections.map((one) => one.name) })
  },
)

tool(
  'paper_ask',
  {
    description: 'The parts of a read paper that best match a question, each under its section name. Answer from them only.',
    inputSchema: object({ id: string('The id paper_read returned.'), question: string('What to look for.') }, ['id', 'question']),
    annotations: RO,
  },
  async ({ id, question }) => {
    const paper = await kept(id, 'paper')
    const all = paper.sections.flatMap((part) => chunk(part.text).map((one) => ({ section: part.name, text: one.text })))
    const found = rank(all, question)
      .slice(0, 6)
      .map(({ section, text }) => ({ section, text }))
    const text = [`From "${paper.title}":`, ...found.map((one) => `Section: ${one.section}\n${one.text}`)].join('\n\n')
    return said({ id: paper.id, chunks: found }, text)
  },
)

alexia.tool('sources_list', { description: 'The videos and papers that have been read and kept. Takes no arguments.', annotations: RO }, async () => {
  const rows = await alexia.storage.select('sources', { order: [['added_at', 'desc']], limit: 500 })
  return said({ sources: rows.map(({ id, kind, title, url, added_at }) => ({ id, kind, title, url, added_at })) })
})

tool(
  'source_forget',
  {
    description: 'Delete a kept video or paper.',
    inputSchema: object({ id: string('The id from sources_list.') }, ['id']),
    annotations: { readOnlyHint: false, destructiveHint: true, openWorldHint: false },
  },
  async ({ id }) => {
    const gone = await alexia.storage.delete('sources', { id: String(id) })
    if (gone === 0) return refuse(`Nothing called ${id} is kept.`)
    await rm(fileOf(await own(), String(id)), { force: true })
    return said({ forgot: id })
  },
)

export default alexia

if (process.argv[1] && import.meta.url === pathToFileURL(realpathSync(process.argv[1])).href) await alexia.start()
