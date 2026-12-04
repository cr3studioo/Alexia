// SPDX-License-Identifier: AGPL-3.0-only
import { open, realpath } from 'node:fs/promises'
import { basename, isAbsolute, join, relative } from 'node:path'
import { fileURLToPath } from 'node:url'
import { addDays, day, dueWithExams, grade, newCard, parseCards } from './cards.js'
import { MathsError, calc, derivative, simplify, solve, tex } from './maths.js'
import { CHUNK_MINUTES, chunkTranscript, fileStem, renderNote } from './notes.js'

/**
 * The tools, over what they are handed: storage, a way to call a capability, a model to
 * sample, the settings, the folders the owner opened, and a clock. Apart from `index.js` so
 * each runs in a test without a wire.
 *
 * Transcript text is never logged and never returned; it goes to the model and into the file.
 */

const EXAM_HORIZON_DAYS = 14
const MAX_CARDS_PER_SESSION = 30
const EXAM_REVIEW_DAYS = 7
const MAX_DOCUMENT_BYTES = 200_000
const NOTHING_HEARD = 'There was nothing to hear in that file.' // what the voice plugin says for silence
const say = (text, structuredContent) => ({ content: [{ type: 'text', text }], ...(structuredContent && { structuredContent }) })
const fail = (text) => ({ isError: true, content: [{ type: 'text', text }] })
const num = (value, fallback) => (value !== undefined && value !== null && Number.isFinite(Number(value)) ? Number(value) : fallback)
const textOf = (result) => (result?.content ?? []).filter((part) => part?.type === 'text').map((part) => part.text).join('\n')
const localDay = (ms, tzMin) => new Date(ms + tzMin * 60_000).toISOString().slice(0, 10)

const NOTES_PROMPT =
  'You are making study notes from part of a lecture or meeting transcript. Reply in Markdown with exactly three sections: ' +
  '"## Key points" (a bulleted list), "## Terms" (a bulleted list of "term: meaning"), "## Open questions" (a bulleted list of what was left unanswered). ' +
  'Use only what the transcript says. Write in the language of the transcript.'
const MERGE_PROMPT =
  'You are given notes made from consecutive parts of one lecture or meeting. Merge them into one set of notes with exactly the sections ' +
  '"## Key points", "## Terms" and "## Open questions". Remove repeats, keep the order of the talk, lose nothing that matters.'
const CARDS_PROMPT =
  'Write study questions from these notes. One per line, in the form "Q: question | A: short answer". At most 10. ' +
  'Ask what is worth remembering; each question must make sense on its own. Reply with the lines only.'

/** Whether `path` is inside one of the folders the owner opened. `roots` are MCP roots (`{ uri }`) or paths. */
export async function insideRoots(path, roots) {
  let real
  try {
    real = await realpath(path)
  } catch {
    return false
  }
  for (const root of roots) {
    try {
      const base = await realpath(typeof root === 'string' ? root : fileURLToPath(root.uri))
      const tail = relative(base, real)
      if (tail === '' || (!tail.startsWith('..') && !isAbsolute(tail))) return true
    } catch {
      /* an unreadable root grants nothing */
    }
  }
  return false
}

/** The first `MAX_DOCUMENT_BYTES` of a file as text, or undefined if it is not text (a NUL byte, or mostly undecodable). */
export async function readText(file) {
  const handle = await open(file, 'r')
  try {
    const buffer = Buffer.alloc(MAX_DOCUMENT_BYTES)
    const { bytesRead } = await handle.read(buffer, 0, MAX_DOCUMENT_BYTES, 0)
    const bytes = buffer.subarray(0, bytesRead)
    if (bytes.includes(0)) return undefined
    const text = bytes.toString('utf8')
    const bad = (text.match(/�/g) ?? []).length
    // A cut in the middle of a character is one bad char at the end; more than a few is not text.
    return bad > 2 && bad / Math.max(1, text.length) > 0.01 ? undefined : text
  } finally {
    await handle.close()
  }
}

/** Write `content` to a new file in `folder`, never over an existing one: `wx` fails if it is there. */
export async function writeNew(folder, stem, content) {
  for (let n = 1; n < 10_000; n += 1) {
    const file = join(folder, n === 1 ? `${stem}.md` : `${stem} (${n}).md`)
    let handle
    try {
      handle = await open(file, 'wx')
    } catch (error) {
      if (error?.code === 'EEXIST') continue
      throw error
    }
    try {
      await handle.writeFile(content, 'utf8')
    } finally {
      await handle.close()
    }
    return file
  }
  throw new Error('Too many notes with the same name.')
}

/** A maths answer as a tool result: "= value" with the LaTeX alongside; a MathsError is the tool's error. */
async function worked(work) {
  try {
    const { text, ...structured } = await work()
    return say(text, structured)
  } catch (error) {
    if (error instanceof MathsError) return fail(error.message)
    throw error
  }
}

const equals = (out, value) => ({ text: `= ${value}`, ...out })

/** The maths tools. They need nothing handed to them. */
export const mathsTools = {
  calc: ({ expr } = {}) =>
    worked(async () => {
      const out = await calc(expr)
      return equals(out, out.value)
    }),
  simplify: ({ expr } = {}) =>
    worked(async () => {
      const out = await simplify(expr)
      return equals(out, out.expr)
    }),
  derivative: ({ expr, variable } = {}) =>
    worked(async () => {
      const out = await derivative(expr, variable)
      return equals(out, out.expr)
    }),
  solve: ({ equation, variable } = {}) =>
    worked(async () => {
      const out = await solve(equation, variable)
      const latex = out.solutions.map((s) => `${variable.trim()} = ${tex(s)}`).join(', ')
      if (out.solutions.length > 0) return equals({ ...out, latex }, out.solutions.join(', '))
      const text = out.method === 'numeric' ? 'No real solution found between -1e6 and 1e6.' : 'There is no solution.'
      return { text, ...out, latex }
    }),
}

export function createStudy({ storage, capability, answers, sample, settings, roots, now = () => Date.now(), tz = () => 0 }) {
  const today = () => localDay(now(), tz(now()))
  const allCards = () => storage.select('cards', { limit: 100_000 })
  const allNotes = () => storage.select('notes', { limit: 100_000 })
  const allExams = () => storage.select('exams', { limit: 10_000 })

  async function summarise(transcript) {
    const chunks = chunkTranscript(transcript, CHUNK_MINUTES)
    const parts = []
    for (const [i, chunk] of chunks.entries()) {
      parts.push(await sample(`Part ${i + 1} of ${chunks.length}.\n\n${chunk}`, NOTES_PROMPT, 1500))
    }
    // One part is already the whole talk; there is nothing to merge.
    return parts.length === 1 ? parts[0] : sample(parts.map((p, i) => `--- Part ${i + 1} ---\n${p}`).join('\n\n'), MERGE_PROMPT, 2000)
  }

  /** Cards for a note, asked of the model once; what it gives is kept. */
  async function makeCards(noteId, notesText) {
    const made = parseCards(await sample(notesText, CARDS_PROMPT, 1500))
    for (const card of made) await storage.insert('cards', newCard({ note_id: noteId, ...card }, today()))
    return made.length
  }

  return {
    async lectureNotes({ path, title, course } = {}) {
      if (typeof path !== 'string' || path.trim() === '') return fail('Say which recording to make notes from.')
      if ((await answers('voice.transcribe'))?.answers !== true) {
        return fail('Nothing here can turn a recording into words yet. Switch on a voice plugin that can transcribe, then try again.')
      }
      const folder = (await settings())?.notes_folder
      if (typeof folder !== 'string' || folder.trim() === '') return fail('Choose a notes folder in the Study desk settings first.')
      const opened = await roots()
      if (!(await insideRoots(folder, opened))) {
        return fail('The notes folder is outside the folders you opened in Alexia. Open it there first, or choose another.')
      }
      if (!(await insideRoots(path, opened))) return fail('That recording is outside the folders you opened in Alexia.')

      const heard = await capability('voice.transcribe', { file: path })
      if (heard?.isError) return fail(`The recording could not be transcribed: ${textOf(heard) || 'no reason given'}`)
      const transcript = textOf(heard).trim()
      if (transcript === '' || transcript === NOTHING_HEARD) return fail('There was nothing to hear in that recording.')

      const at = now()
      const name = String(title ?? '').trim() || basename(path).replace(/\.[^.]*$/, '')
      const summary = await summarise(transcript)
      const note = renderNote({ title: name, date: localDay(at, tz(at)), course, summary, transcript })
      const written = await writeNew(await realpath(folder), fileStem(name), note)
      const id = await storage.insert('notes', { title: name, path: written, course: course ? String(course).trim() : null, at })
      return say(`Notes saved: ${written}`, { id: String(id), path: written })
    },

    async study({ course, minutes, document } = {}) {
      const date = today()
      const tag = course ? String(course).trim() : null
      if (typeof document === 'string' && document.trim() !== '') {
        if (!(await insideRoots(document, await roots()))) return fail('That document is outside the folders you opened in Alexia.')
        const real = await realpath(document)
        const known = (await allNotes()).find((n) => n.path === real)
        const asked = known && (await allCards()).some((c) => String(c.note_id) === String(known.rowid))
        if (!asked) {
          const text = await readText(real)
          if (text === undefined || text.trim() === '') return fail('That document is not plain text, so no questions can be made from it.')
          const id = known ? known.rowid : await storage.insert('notes', { title: basename(real), path: real, course: tag, at: now() })
          await makeCards(id, text.slice(0, 40_000))
        }
      }
      const notes = (await allNotes()).filter((n) => !tag || String(n.course ?? '').toLowerCase() === tag.toLowerCase())
      const ids = new Set(notes.map((n) => String(n.rowid)))
      const courseOfNote = new Map(notes.map((n) => [String(n.rowid), String(n.course ?? '').toLowerCase()]))
      const examDays = new Map()
      for (const e of await allExams()) {
        const key = String(e.course).toLowerCase()
        if (e.done || typeof e.day !== 'string' || e.day < date || (examDays.has(key) && examDays.get(key) <= e.day)) continue
        examDays.set(key, e.day)
      }
      const dueNow = (list) => dueWithExams(list, date, (c) => courseOfNote.get(String(c.note_id)) ?? '', examDays, EXAM_REVIEW_DAYS)
      let cards = (await allCards()).filter((c) => ids.has(String(c.note_id)))
      // Nothing due, and a saved note with no questions yet: its questions are made now, one note at a time.
      const asked = new Set(cards.map((c) => String(c.note_id)))
      const bare = notes.find((n) => !asked.has(String(n.rowid)))
      if (bare && dueNow(cards).length === 0) {
        try {
          const body = (await readText(String(bare.path))) ?? ''
          if (body.trim() !== '' && (await makeCards(bare.rowid, body.slice(0, 40_000))) > 0) cards = (await allCards()).filter((c) => ids.has(String(c.note_id)))
        } catch {
          /* the file is gone or unreadable: no cards from it */
        }
      }
      const count = Math.min(MAX_CARDS_PER_SESSION, Math.max(1, Math.round(num(minutes, 10))))
      const out = dueNow(cards)
        .slice(0, count)
        .map((c) => ({ id: String(c.rowid), q: String(c.q), a: String(c.a), box: Number(c.box) }))
      return say(
        out.length === 0
          ? 'No cards are due.'
          : `${out.length} card${out.length === 1 ? '' : 's'} to ask, one at a time. Ask the question, check the answer, then call answer_card.`,
        { cards: out },
      )
    },

    async answerCard({ id, right } = {}) {
      const rowid = Number(id)
      const [card] = Number.isInteger(rowid) ? await storage.select('cards', { where: { rowid }, limit: 1 }) : []
      if (!card) return fail('There is no card with that id.')
      if (typeof right !== 'boolean') return fail('Say whether the answer was right: true or false.')
      const next = grade(card, right, today())
      await storage.update('cards', next, { rowid })
      return say(right ? `Right. It comes back on ${next.due}.` : 'Not this time. It comes back tomorrow.', { id: String(rowid), ...next })
    },

    async exam({ course, day: said } = {}) {
      const name = String(course ?? '').trim()
      const when = day(said)
      if (name === '') return fail('Say which course the exam is for.')
      if (when === undefined) return fail(`"${String(said ?? '')}" is not a day. Use YYYY-MM-DD.`)
      const id = await storage.insert('exams', { course: name, day: when, done: 0 })
      return say(`Exam noted: ${name} on ${when}.`, { id: String(id) })
    },

    async exams() {
      const date = today()
      const rows = (await allExams()).filter((e) => !e.done && e.day >= date).sort((a, b) => (a.day < b.day ? -1 : 1))
      return say(rows.length === 0 ? 'No exams coming up.' : rows.map((e) => `- ${e.course}: ${e.day}`).join('\n'), {
        exams: rows.map((e) => ({ id: String(e.rowid), course: String(e.course), day: String(e.day) })),
      })
    },

    /** `notice.items`: cards due today (Low), and each exam in the next 14 days with its own `dueAt`. */
    async noticeItems({ now: at, tz_offset_min } = {}) {
      const moment = num(at, now())
      const offset = num(tz_offset_min, tz(moment))
      const date = localDay(moment, offset)
      const items = []
      const due = (await allCards()).filter((c) => typeof c.due === 'string' && c.due <= date).length
      if (due > 0) {
        items.push({ key: `study:cards:${date}`, text: `${due} card${due === 1 ? '' : 's'} to review`, why: 'They are due today.', urgency: 'low' })
      }
      const limit = addDays(date, EXAM_HORIZON_DAYS)
      for (const e of await allExams()) {
        if (e.done || e.day < date || e.day > limit) continue
        items.push({
          key: `study:exam:${String(e.rowid)}`,
          text: `${String(e.course)} exam on ${String(e.day)}`,
          why: 'An exam is coming up; a review before it helps.',
          dueAt: Date.parse(`${e.day}T08:00:00Z`) - offset * 60_000,
        })
      }
      return say(items.map((i) => `- ${i.text}`).join('\n'), { items })
    },

    async noticeDone({ key } = {}) {
      const found = /^study:exam:(\d+)$/.exec(String(key ?? ''))
      if (!found) return say('Nothing to close.', { closed: false })
      const rowid = Number(found[1])
      const [row] = await storage.select('exams', { where: { rowid }, limit: 1 })
      if (!row || row.done) return say('Nothing to close.', { closed: false })
      await storage.update('exams', { done: 1 }, { rowid })
      return say('Closed.', { closed: true })
    },
  }
}
