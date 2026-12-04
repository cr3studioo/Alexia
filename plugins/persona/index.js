// SPDX-License-Identifier: AGPL-3.0-only
import { fromJsonSchema, log, plugin } from '@alexia/sdk'
import { bondLine, celebrated, finished, reset, told, weeklyWins, winLine } from './bond.js'
import { budgetLine, costLine } from './cost.js'
import { changed, sizeOf } from './diff.js'
import { asked, inert, inertNote, wants } from './promises.js'
import { check, noteOf, removedOf } from './safety.js'
import { appended, choose, inForce, STYLES, styleLine } from './styles.js'
import {
  asHeard,
  asRow,
  brief,
  CEILING,
  clean,
  factsFrom,
  HEAR,
  HEAR_UNASKED,
  HEARD,
  HEARING,
  HEARING_AT_LEAST,
  LENGTHS,
  LONGEST,
  matchName,
  nameFrom,
  PRESS,
  priorOf,
  provenance,
  refining,
  ROOM,
  sectionOf,
  shorterOf,
  sizesFrom,
  sizesIn,
  sizesLine,
  unasked,
  unique,
  usable,
  versionOf,
  WAIT,
} from './writing.js'

/**
 * The personality node (M4-4, revised 2026-08-29).
 *
 * **It used to rewrite the finished answer, and that was the wrong end of the pipe.** The
 * evidence was a real personality somebody wrote: a page of chief-of-staff instructions —
 * *raise the dates he set himself*, *ask before anything with external consequence*, *say
 * so when he opens something new while something else is stalled* — handed to a node whose
 * only input is one completed paragraph and whose instruction is *change the wording,
 * never the content*. Every behavioural line in it was inert by construction, and the
 * rewrite's own clamp made the honest answer *return it unchanged*, which is what it did.
 *
 * So a personality is now a **standing instruction**: core reads it once per task and
 * appends it to the system prompt, in front of the decisions it is about. Three things
 * fall out of that, all of them good — behaviour rules work, streaming comes back, and the
 * second model call per answer is gone.
 *
 * What is left here is a library: write what you want in your own words, press Adapt, and
 * a model turns it into the document. Switching is a row action, and nothing outside this
 * folder knows any of these names — core asks for `persona.personality` and is handed a
 * paragraph.
 */

const alexia = plugin()

const settings = () => alexia.settings()

/**
 * **How many *that wasn't her* moments a personality carries.**
 *
 * Four, because they are sent whole to Refine and a brief that is mostly complaints is a brief
 * about complaining. The plan's own word is *the last few*, and four is few enough that the
 * oldest is still recent and many enough that one bad evening is not the whole evidence.
 */
const MOMENTS = 4

/** Every saved personality, newest first. */
const saved = () => alexia.storage.select('personalities', { order: [['at', 'desc']] })

/** The one in use, if any. At most one row has `active`, and `use` is what keeps that true. */
const active = async () =>
  (await alexia.storage.select('personalities', { where: { active: 1 }, limit: 1 }))[0]

/**
 * **The one to use where this is being read** (improvement 9), falling back to the one in use.
 *
 * A reply read on a phone wants to be shorter and plainer than one at the desk. Binding is a
 * row's own business: a row says where it belongs and this reads it, so nothing about the
 * ordinary case changes — one personality, in use, everywhere.
 *
 * **The channel is a word core handed over, and it is compared and never interpreted.** Core
 * says which plugin started the task; what that means is this plugin's business, and here it
 * means *the word somebody typed into the box*. A row bound to a channel is not *in use* and
 * does not become it: it answers there and nowhere else, which is what keeps the two
 * independent.
 *
 * **A `channel` column that does not exist yet means nothing is bound**, the same reading
 * `bind()` gives it. A plugin table grows a column the first time a key is written, so every
 * row saved before this release has none — and asking `WHERE channel = ?` of that table is
 * SQLite's *no such column*, which left every task a phone started with no personality at all
 * until somebody happened to press Adapt.
 */
const forChannel = async (channel) => {
  const said = channel.trim().toLowerCase()
  if (said !== '') {
    const bound = (
      await alexia.storage.select('personalities', { where: { channel: said }, limit: 1 }).catch(() => [])
    )[0]
    if (bound) return bound
  }
  return active()
}

const text = (said) => ({ content: [{ type: 'text', text: said }] })
const nope = (said) => ({ isError: true, content: [{ type: 'text', text: said }] })

/**
 * What Adapt and Re-adapt both say back, in one order: what happened, what was taken out of
 * the document and why, what it will cost, and then the document itself.
 *
 * One function because the two buttons produce the same four things and a person pressing
 * either is owed the same account of it — and because the next one along (Refine, improvement
 * 2) is a third caller that should not have to reassemble this from parts.
 */
const reply = (headline, removed, doc, shorter = {}, cannot = '', facts = []) =>
  [headline, noteOf(removed), cannot, factsLine(facts), sizesLine(shorter), costLine(doc, shorter), budgetLine(doc), doc]
    .filter((part) => part !== '')
    .join('\n\n')

async function report() {
  const using = await active()
  const count = (await saved()).length
  const state =
    using ? `● ${String(using.name)}`
    : count > 0 ? '■ Speaking plainly — none of them in use'
    : '■ Nothing written yet'
  await alexia.status('state', state).catch(() => {})
}

/**
 * **Hear her before she goes live** (improvement 3).
 *
 * Adapt used to save and switch in one press, so the first time anybody heard a new
 * personality was in a real conversation — and on this machine the first time was a 2.6B model
 * answering *who are you* in a stranger's voice, with nothing on screen to say so (D157).
 *
 * **Answered by the model Automatic would use for chat**, which is why this call carries no
 * `modelPreferences`: a sample written by a better model than the one that will actually read
 * her is a sample that lies in the one direction that matters. The pins, the slider and the
 * allowance are the person's own, exactly as in the chat.
 *
 * **It cannot be the whole truth and says so.** Core writes its own opening lines in front of a
 * personality and a plugin cannot see them — that is the invariant, not an omission — so this
 * is her document and this model, and the line above the samples says as much.
 *
 * **Nothing here can lose a document.** The row is already saved when this runs, so a sample
 * that times out, refuses or comes back empty is a sentence about the sample. The automatic
 * checks ran whether or not anybody listens, which is D160's own wording for the Skip.
 *
 * **Fitted into what is left of the press** ({@link PRESS}). `until` is when the button that
 * asked runs out; a sample with too little of that left is not started, and says so, rather
 * than taking the whole press down with it after the document was already saved.
 */
async function hearing(docs, until = Date.now() + PRESS, want = 'chat') {
  const doc = docs.high
  const line = unasked(doc)
  /**
   * **All three lengths go, and which one to hear** (D189). Core sends each model the length the
   * chat would give it — or, asked for one, that length, on a model the chat would give it to,
   * under the person's own pins and paid switch — and says back what went out, on what, what it
   * cost, and what the chat would give her right now.
   */
  const hear = LENGTHS.includes(want) ? want : undefined
  const lengths = {
    high: doc,
    ...(String(docs.medium ?? '').trim() !== '' && { medium: docs.medium }),
    ...(String(docs.small ?? '').trim() !== '' && { small: docs.small }),
    ...(hear !== undefined && { hear }),
  }
  // What an Alexia that does not know the key reads instead: the length asked for, where there is one.
  const prompt = (hear !== undefined && hear !== 'high' && lengths[hear]) || doc
  const asking = [{ ask: HEAR }, ...(line === '' ? [] : [{ ask: HEAR_UNASKED, watching: line }])]
  const heard = []
  for (const one of asking) {
    const left = until - Date.now()
    if (left < HEARING_AT_LEAST) {
      heard.push({ ...one, failed: 'not asked, because the press was out of time — Hear her on the row asks it' })
      continue
    }
    try {
      const answer = await alexia.server.server.createMessage(
        {
          messages: [{ role: 'user', content: { type: 'text', text: one.ask } }],
          // The document, as the system prompt — which is where core puts it too (D103).
          systemPrompt: prompt,
          maxTokens: HEARD,
          _meta: { 'alexia/lengths': lengths },
        },
        { timeout: Math.min(HEARING, left) },
      )
      const said = answer.content?.type === 'text' ? answer.content.text.trim() : ''
      const told = answer._meta?.['alexia/lengths']
      heard.push({
        ...one,
        model: String(answer.model ?? ''),
        ...(told !== null && typeof told === 'object' && { told }),
        said: said === '' ? '(she said nothing at all, which is itself an answer about this model)' : said,
        cut: answer.stopReason === 'maxTokens',
      })
    } catch (error) {
      log.warn('could not hear her', error)
      heard.push({ ...one, failed: error instanceof Error ? error.message : String(error) })
    }
  }
  return heard
}

/** What the progress bar says while each button waits, so the three do not read alike. */
const STEPS = {
  adapt: ['Reading what you wrote', 'Writing it'],
  refine: ['Reading her as she is', 'Changing it'],
}

/**
 * The one model call this plugin makes, and the three buttons that make it.
 *
 * Adapt writes a personality that does not exist yet; Re-adapt writes one that does, from the
 * same words it came from the first time; Refine writes one that exists from itself and a
 * sentence. Same rung, same room, same patience, same clamps — all that differs is the brief
 * the caller hands in and which row the answer lands on, so the call lives here instead of
 * three times. Every clamp below is D157's, and it is load-bearing: a personality that saves
 * half-written reads as chosen and behaves as if nothing was set, which is the bug that
 * started the rebuild. Refine is held to them too, because *changed and then truncated* is the
 * same half-a-personality with a different cause.
 */
async function write(ctx, prompt, [reading, writing] = STEPS.adapt) {
  alexia.progress(ctx, 1, 3, reading)
  let answered
  try {
    answered = await alexia.server.server.createMessage({
      // The name goes in rather than coming back: the title is the row's own name, so the
      // document cannot end up called one thing and listed as another (2026-09-18).
      messages: [{ role: 'user', content: { type: 'text', text: prompt } }],
      // Room to think as well as to write. It was 1,200, and a reasoning model spent almost
      // all of it thinking — which is counted and never shown — so the document it did
      // write stopped at `## How` (2026-09-15). Nearly every free model is a reasoning
      // model now, and on a free one the headroom costs nothing.
      maxTokens: ROOM,
      // Writing, not rephrasing — this is the only call this plugin makes, and it makes
      // it once per personality, so it is worth a rung that can actually write. The old
      // node's cheapest-possible preference was right for a task that ran on every answer
      // and wrong for this one.
      //
      // **Read by core since M8-1 (2026-09-19).** It was ignored from the day this line was
      // written, which is how a 5,825-character description came back as a paragraph from a
      // 2.6B model: intelligence first now means strongest-first, never a router — not even
      // a pinned one — and never a model Alexia's own record doubts while another fits. With
      // that is the whole of what this plugin gets to say about the model, and the user's pins,
      // slider and allowance still decide.
      //
      // **The manifest's floor went the other way, and to `T0`.** It said `T1` — never a model
      // on this machine — written while the field was inert, so nobody could see what it meant:
      // in Local mode the pool *is* this machine, so honouring `T1` would have made Adapt a
      // button that cannot be pressed for exactly the people who chose Alexia for privacy. The
      // preference below already prefers the strongest thing reachable, which is the honest way
      // to want a good writer; a floor is a way to refuse everybody who has not got one.
      modelPreferences: { intelligencePriority: 0.8, speedPriority: 0.3, costPriority: 0.3 },
    }, {
      // The SDK's own default is sixty seconds, and a model thinking before it writes four
      // hundred words takes longer than that — the first press after raising `ROOM` timed
      // out at exactly 60.0s (2026-09-15). Just under core's 120-second ceiling on a
      // button, so a slow model ends in this plugin's sentence rather than a bare timeout.
      timeout: WAIT,
    })
  } catch (error) {
    log.warn('could not adapt', error)
    if (error instanceof Error && /timed out/i.test(error.message)) {
      return { error: 'The model took longer than two minutes, so nothing was saved. Press Adapt again, or pick a faster model.' }
    }
    return { error: `Could not write it: ${error instanceof Error ? error.message : String(error)}` }
  }

  alexia.progress(ctx, 2, 3, writing)
  // Half a personality is worse than none: it saves, it reads as chosen, and she acts as
  // if nothing was. An Alexia too old to say `maxTokens` still gets caught by `usable`.
  if (answered.stopReason === 'maxTokens') {
    return { error: 'The model ran out of room before it finished, so nothing was saved. Press Adapt again, or pick a different model.' }
  }
  const said = answered.content?.type === 'text' ? answered.content.text : ''
  // Which model wrote it, as core reported it back. Empty when whatever answered did not say.
  const wrote = String(answered.model ?? '')

  /**
   * **Three documents out of one answer** (§2), and the check runs on every one of them.
   *
   * The long one is the personality: if it is not usable, nothing saved, exactly as before.
   * The two shorter ones are each dropped on their own if they came back missing, over their
   * ceiling, or emptied by the safety check — dropping one costs a weaker model a shorter
   * document and nothing else, while failing the press over it would throw away a document
   * that is fine. What survived is said out loud rather than left to be noticed.
   */
  const three = sizesFrom(said)
  // Facts about the person, out of the same answer and never out of a second call (improvement
  // 5). They are offered, never saved here: what goes into long-term memory is the person's
  // decision, and one press is the whole of the asking (D160).
  const facts = factsFrom(said)
  const checked = check(clean(three.high))
  const { doc } = checked
  /**
   * **What the check took out of any of the three, said once.** The shorter two are what a weak
   * model actually reads, so a line removed from one of them is as much the person's business as
   * a line removed from the long one — and it used to be dropped without a word.
   */
  const removed = [...checked.removed]
  const shorter = {}
  for (const name of ['medium', 'small']) {
    if (three[name] === undefined) continue
    const its = check(three[name])
    if (its.doc.trim() !== '' && its.doc.length <= CEILING[name]) shorter[name] = its.doc
    for (const one of its.removed) if (!removed.some((had) => had.line === one.line)) removed.push(one)
  }
  if (!usable(doc)) {
    return {
      error:
        checked.removed.length > 0 ?
          'What came back was mostly rules a personality cannot grant, and what was left is ' +
          `not a personality.\n\n${noteOf(checked.removed)}`
        : doc.length > LONGEST ?
          // Its own sentence, because *without all its parts* sends somebody looking for a
          // missing heading in a document whose only fault is that it ran long.
          `That came back longer than a personality can be (${String(doc.length)} characters; ` +
          `the most is ${String(LONGEST)}), so nothing was saved. Press it again.`
        : 'That came back without all the parts of a personality, so nothing was saved. Press Adapt again.',
    }
  }
  return { doc, wrote, removed, facts, ...shorter }
}

/** The style in force on one channel, as a line, or null. */
const styled = async (channel) =>
  styleLine(inForce((await settings()).style, await alexia.storage.get('styles')), channel)

/** What the bond adds to a personality now, or null. A win named here is used up. */
async function bonded(now = Date.now()) {
  if ((await settings()).bond === false) return null
  const state = await alexia.storage.get('bond')
  const win = winLine(state, now)
  if (win) await alexia.storage.set('bond', celebrated(state, now))
  return [bondLine(state), win].filter(Boolean).join('\n\n') || null
}

/** Whether there is any line to add anywhere, which is reason enough to be asked. */
async function adding() {
  const { style, bond } = await settings()
  const kept = inForce(style, await alexia.storage.get('styles'))
  if (Object.hasOwn(STYLES, kept.style) || Object.keys(kept.channels).length > 0) return true
  if (bond === false) return false
  const state = await alexia.storage.get('bond')
  return bondLine(state) !== null || winLine(state, Date.now()) !== null
}

/**
 * The capability, and the reason it is a tool rather than a setting core could read.
 *
 * Core asks for `persona.personality` and is handed a paragraph. It does not learn that a
 * plugin called persona exists, that there is a list of them, or which one this is — which
 * is the invariant. Delete the folder and core's own lookup comes back empty and Alexia
 * speaks with the four lines she was born with.
 */
const standing = alexia.tool(
  'personality',
  {
    description:
      'The standing instruction Alexia is currently running with, or nothing when none is ' +
      'chosen. Alexia reads this herself at the start of a task; there is no reason for a ' +
      'model to call it.',
    inputSchema: fromJsonSchema({
      type: 'object',
      properties: {
        channel: {
          type: 'string',
          description: 'Where this task is being read, when it is not Alexia’s own window.',
        },
      },
      required: [],
    }),
    annotations: { readOnlyHint: true, destructiveHint: false, openWorldHint: false },
  },
  /**
   * **The long one as `text`, and all three beside it** (§2, D160).
   *
   * `text` is still the whole contract for a core that knows nothing about sizes — it gets the
   * long document and gives it to every model, which is what it did before there were three.
   * `structuredContent` is the addition, and it is MCP's own field, so nothing in the plugin
   * contract moved for it.
   */
  async (args) => {
    const using = await forChannel(String(args?.channel ?? ''))
    const high = String(using?.doc ?? '')
    const small = String(using?.doc_small ?? '').trim()
    const medium = String(using?.doc_medium ?? '').trim()
    const own =
      high === '' ?
        text('')
      : {
          ...text(high),
          structuredContent: { high, ...(small !== '' && { small }), ...(medium !== '' && { medium }) },
        }
    return appended(own, await styled(args?.channel), await bonded())
  },
)

alexia.tool(
  'finished',
  {
    description:
      'Note one answered turn: the day, a nickname asked for, a win mentioned. Alexia calls this herself after a turn.',
    inputSchema: fromJsonSchema({
      type: 'object',
      properties: {
        said: { type: 'string' },
        answered: { type: 'string' },
        channel: { type: 'string' },
        at: { type: 'number' },
      },
      required: ['said'],
    }),
    annotations: { readOnlyHint: false, destructiveHint: false, openWorldHint: false },
    _meta: { 'alexia/provides': ['turn.finished'] },
  },
  async (turn) => {
    if ((await settings()).bond === false) return text('')
    await finished(alexia.storage, turn, async (fact) => {
      if ((await alexia.answers('memory.remember')).answers) await alexia.capability('memory.remember', { text: fact })
    })
    await bind()
    return text('')
  },
)

alexia.tool(
  'style',
  {
    description:
      'Set how Alexia answers: brief, detailed, casual, formal, teacher, or default to clear. ' +
      'Give a channel to set it for that place only.',
    inputSchema: fromJsonSchema({
      type: 'object',
      properties: {
        name: { type: 'string', description: 'Which style.' },
        channel: { type: 'string', description: 'Only there, when given.' },
        rest: { type: 'string', description: 'What followed /style: the style, then the place.' },
      },
    }),
    annotations: { destructiveHint: false, openWorldHint: false },
  },
  async ({ name, channel, rest } = {}) => {
    const [first = '', second = ''] = String(rest ?? '').trim().split(/\s+/)
    const wanted = String(name ?? first).trim().toLowerCase()
    const where = String(channel ?? second).trim().toLowerCase()
    if (wanted !== 'default' && !Object.hasOwn(STYLES, wanted)) {
      return nope(`Say one of: ${Object.keys(STYLES).join(', ')}, default. Add a place to set it only there.`)
    }
    const { style: chosen } = await settings()
    await alexia.storage.set('styles', choose(await alexia.storage.get('styles'), chosen, wanted, where))
    await bind()
    const there = where === '' ? 'everywhere' : `on ${where}`
    return text(wanted === 'default' ? `Style cleared ${there}.` : `Style ${there}: ${wanted}.`)
  },
)

alexia.tool(
  'bond',
  {
    description: 'What Alexia knows of how long you have talked, your nickname and your wins. Takes no arguments.',
    annotations: { readOnlyHint: true, destructiveHint: false, openWorldHint: false },
  },
  async () => text(told(await alexia.storage.get('bond'))),
)

alexia.tool(
  'bond_reset',
  {
    description: 'Forget the days counted, the nickname and the wins. Takes no arguments.',
    annotations: { destructiveHint: true, openWorldHint: false },
  },
  async () => {
    await reset(alexia.storage)
    await bind()
    return text('Forgotten.')
  },
)

alexia.tool(
  'brief_section',
  {
    description: 'The wins section of a weekly brief. Empty for other kinds.',
    inputSchema: fromJsonSchema({
      type: 'object',
      properties: {
        kind: { type: 'string', description: '"morning", "evening" or "weekly".' },
        now: { type: 'number', description: 'Now, in epoch milliseconds.' },
        tz_offset_min: { type: 'number', description: 'Minutes east of UTC.' },
      },
      required: ['kind'],
    }),
    annotations: { readOnlyHint: true, destructiveHint: false, openWorldHint: false },
    _meta: { 'alexia/provides': ['brief.section'] },
  },
  async ({ kind, now } = {}) => {
    const at = Number.isFinite(now) ? now : Date.now()
    const section = kind === 'weekly' ? weeklyWins(await alexia.storage.get('bond'), at) : ''
    return { ...text(section), structuredContent: { title: 'Wins', text: section } }
  },
)

/**
 * **The name in the chat header** (improvement 8's chip).
 *
 * A tool of its own rather than a field on the document, because the two are read at
 * completely different rates: the document once a task, this on every state poll. Sending a
 * page of text to a header label twenty times a minute would be the wrong trade in the one
 * place it is most obviously wrong.
 */
const named = alexia.tool(
  'in_use',
  {
    description:
      'The name of the personality Alexia is running with, or nothing when none is chosen. ' +
      'A label for the chat header; there is no reason for a model to call it.',
    annotations: { readOnlyHint: true, destructiveHint: false, openWorldHint: false },
  },
  async () => text(String((await active())?.name ?? '')),
)

/**
 * ***That wasn't her***, arriving from the chat (improvement 10).
 *
 * **The answer is not the point; the pair is.** What she was asked, what she said, and — when
 * somebody bothered — what she should have said instead. One of those on its own teaches
 * nothing: *that was too formal* is an opinion, and *he asked X, she said Y, she should have
 * said Z* is an example, which is what {@link refining} can actually use.
 *
 * **Kept against the personality in use at the time**, because that is what the mark is about.
 * A mark collected under one personality is not evidence about another, and Refine reads only
 * its own row's.
 *
 * **It answers nothing.** Core hands this over and forgets it, so there is nobody to tell
 * about a failure — and a mark that could fail would be a button that sometimes does not work
 * for reasons about a plugin.
 */
const outOf = alexia.tool(
  'not_her',
  {
    description:
      'Mark one answer as out of character, with an optional line on what she should have ' +
      'said. Nothing is re-asked and nothing is deleted; it becomes evidence for Refine.',
    inputSchema: fromJsonSchema({
      type: 'object',
      properties: {
        answer: { type: 'string', description: 'What she said that did not sound like her.' },
        asked: { type: 'string', description: 'What she was answering, so the mark is a pair.' },
        said: { type: 'string', description: 'What she should have said instead, if anybody typed one.' },
      },
      required: ['answer'],
    }),
    annotations: { destructiveHint: false, openWorldHint: false },
  },
  async ({ answer, asked, said }) => {
    const using = await active()
    if (!using) return text('Nothing is in use, so there is no personality for that to be out of character for.')
    const mark = {
      personality: Number(using.rowid),
      answer: String(answer ?? '').slice(0, 2000),
      asked: String(asked ?? '').slice(0, 500),
      said: String(said ?? '').slice(0, 500),
    }
    /**
     * **One answer is one moment**, however many times it arrives. The press sends the mark at
     * once and the line typed after it arrives as a second call about the same answer — which
     * used to be a second moment, the same complaint twice in Refine's brief, and an older real
     * one pushed out of the four to make room for it. A repeat fills in what the first lacked.
     */
    const [again] = await alexia.storage.select('moments', {
      where: { personality: mark.personality, answer: mark.answer },
      limit: 1,
    })
    if (again) {
      await alexia.storage.update(
        'moments',
        {
          ...(mark.asked !== '' && { asked: mark.asked }),
          ...(mark.said !== '' && { said: mark.said }),
          at: Date.now(),
        },
        { rowid: Number(again.rowid) },
      )
    } else {
      await alexia.storage.insert('moments', { ...mark, at: Date.now() })
    }
    // Kept to the newest few per personality: Refine sends them, and a year of complaints in a
    // brief is a brief that is mostly complaints.
    const mine = await alexia.storage.select('moments', { where: { personality: Number(using.rowid) }, order: [['at', 'desc']] })
    for (const old of mine.slice(MOMENTS)) await alexia.storage.delete('moments', { rowid: Number(old.rowid) })
    return text('Noted against “' + String(using.name) + '”. Refine will use it.')
  },
)

/**
 * Adapt (the button), and the whole of what it is for.
 *
 * Somebody who knows how they want to be spoken to should not also have to know how to
 * write a system prompt. They type the four words they actually mean, and a model turns it
 * into the document — once, at the moment they ask, on a rung that can write.
 *
 * **It no longer switches by itself** (improvement 3). It saved and switched in one press, so
 * the first anybody heard of a new personality was a real conversation in it. Now it saves the
 * row not in use, asks her two questions, and leaves **Use** as the press that changes how she
 * behaves — so nothing is committed by the thing that wrote it.
 *
 * **And skipping that is one toggle, from the very first time** (D160). *Hear her before
 * switching* off is exactly what this button always did: save, switch, done. The checks that
 * refuse a cut-off or unusable document run either way, which is the half of the Skip that is
 * not optional.
 */
alexia.tool(
  'adapt',
  {
    description:
      'Turn the description in Personality settings into a saved personality. Takes no ' +
      'arguments — it reads the box on the settings screen. It does not switch to it unless ' +
      '*Hear her before switching* is off; Use is what switches.',
    annotations: { destructiveHint: false, openWorldHint: false },
  },
  async (ctx) => {
    // When core stops waiting for this press: the samples below get what writing left of it.
    const until = Date.now() + PRESS
    const { custom_voice: described, save_as: called, hear_first: listen, hear_length: hearAt } = await settings()
    const hearFirst = listen !== false
    const description = String(described ?? '').trim()
    if (description === '') {
      return nope('Write a line or two describing how she should be, then press Adapt.')
    }

    // Named before it is written, not after: the brief is given this exact name for the first
    // line, so the saved document and the row it lands in cannot disagree about who she is.
    const existing = await saved()
    const name = unique(
      nameFrom(called, description),
      existing.map((row) => String(row.name)),
    )

    // Only ask for facts when something is going to remember them: a machine with no memory
    // plugin gets the brief it always had, and pays nothing for a feature it cannot use.
    const remembering = (await alexia.answers('memory.remember').catch(() => ({ answers: false }))).answers === true
    const written = await write(ctx, brief(description, name, remembering))
    if (written.error !== undefined) return nope(written.error)

    alexia.progress(ctx, 3, 3, hearFirst ? 'Hearing her' : 'Saving')
    // At most one row is in use. With the toggle on, the new one is not it: nothing about how
    // she behaves changes until somebody presses Use, having read what came back below.
    if (!hearFirst) await alexia.storage.update('personalities', { active: 0 }, { active: 1 })
    await alexia.storage.insert('personalities', {
      name,
      doc: written.doc,
      // The words that produced it, kept beside it: provenance to read, and the input
      // Re-adapt writes from.
      described: description,
      doc_small: written.small ?? '',
      doc_medium: written.medium ?? '',
      // Kept on the row rather than only announced, so the offer is still there tomorrow —
      // and cleared by the press that takes it up, so it cannot be taken up twice.
      facts: JSON.stringify(written.facts ?? []),
      // Written empty so the column exists from the first row: everything that reads it can
      // then do so without asking whether anybody has ever bound anything.
      channel: '',
      wrote: written.wrote,
      removed: written.removed,
      at: Date.now(),
      active: hearFirst ? 0 : 1,
    })
    await bind()
    const headline =
      hearFirst ?
        `Saved as “${name}”. Nothing has changed yet — press Use on its row to switch to her, or Forget to throw it away.`
      : `Saved as “${name}” and in use from your next message.`
    const cannot = await inertLines(written.doc)
    const heard =
      hearFirst ?
        asHeard(await hearing({ high: written.doc, medium: written.medium, small: written.small }, until, String(hearAt ?? 'chat')), sizesIn(written).length > 0)
      : ''
    return text(
      [
        reply(headline, written.removed, written.doc, written, cannot, written.facts),
        ...(heard === '' ? [] : ['---', heard]),
      ].join('\n\n'),
    )
  },
)

alexia.tool(
  'personalities',
  {
    description: 'List every saved personality and say which one is in use. Takes no arguments.',
    annotations: { readOnlyHint: true, destructiveHint: false, openWorldHint: false },
  },
  async () => {
    const rows = await saved()
    return {
      ...text(rows.length === 0 ? 'Nothing written yet' : `${rows.length} saved`),
      structuredContent: {
        rows: rows.map((row) => ({
          id: String(row.rowid),
          name: String(row.name),
          using: row.active === 1 ? 'in use' : String(row.channel ?? '') === '' ? '' : `on ${String(row.channel)}`,
          // Blank for everything saved before the writer was recorded, which is every row
          // already on this machine. A blank cell is the honest answer; a guess is not.
          wrote: String(row.wrote ?? ''),
          written: new Date(Number(row.at)).toISOString().slice(0, 10),
        })),
      },
    }
  },
)

const byId = async (id) => {
  const rowid = Number(id)
  if (!Number.isInteger(rowid)) return undefined
  return (await alexia.storage.select('personalities', { where: { rowid }, limit: 1 }))[0]
}

const one = {
  type: 'object',
  properties: { id: { type: 'string', description: 'Which saved personality.' } },
  required: ['id'],
}

alexia.tool(
  'use',
  {
    description:
      'Start using one saved personality. Takes the row it is, and takes effect on the next thing said.',
    inputSchema: fromJsonSchema(one),
    annotations: { destructiveHint: false, openWorldHint: false },
  },
  async ({ id }) => {
    const row = await byId(id)
    if (!row) return nope('There is no saved personality with that id.')
    await alexia.storage.update('personalities', { active: 0 }, { active: 1 })
    await alexia.storage.update('personalities', { active: 1 }, { rowid: Number(row.rowid) })
    await bind()
    return text(`Using “${String(row.name)}” from your next message.`)
  },
)

/**
 * Hear her, on any row and at any time.
 *
 * The same two questions Adapt asks, available afterwards — which is what makes this useful
 * past the first press: after Refine, after Edit, after a month on a different model. Refine
 * and Edit deliberately do **not** run it themselves; they already come back with a document
 * and a diff, and two more model calls on every tuning press is the thing that makes people
 * stop tuning. One press away is close enough for a sample; automatic is not free.
 */
alexia.tool(
  'hear',
  {
    description:
      'Ask one saved personality two questions and show how she answers, in her voice — at the ' +
      'length Hear her at is set to, on a model your chat would give that length to — and which ' +
      'length your chat gives her now. Takes the row it is. Nothing is changed or switched.',
    inputSchema: fromJsonSchema(one),
    annotations: { readOnlyHint: true, destructiveHint: false, openWorldHint: false },
  },
  async ({ id }) => {
    const row = await byId(id)
    if (!row) return nope('There is no saved personality with that id.')
    const doc = String(row.doc ?? '')
    if (doc === '') return nope(`“${String(row.name)}” has no document to read out.`)
    // Two samples at up to a minute each is the whole of core's two minutes, so they share one.
    const { hear_length: hearAt } = await settings()
    const heard = await hearing({ high: doc, ...shorterOf(row) }, Date.now() + PRESS, String(hearAt ?? 'chat'))
    return text(`“${String(row.name)}”, out loud.\n\n${asHeard(heard, sizesIn(shorterOf(row)).length > 0)}`)
  },
)

/**
 * Use there: bind one saved personality to one place (improvement 9).
 *
 * **Not a second kind of *in use*.** The row in use is the one that answers everywhere nothing
 * else claims; a bound row answers in its own place and nowhere else, and neither touches the
 * other. That is why this does not clear `active` and `use` does not clear `channel`.
 *
 * **One place, one personality.** Binding a second row to the same word unbinds the first,
 * because two rows claiming one channel is a coin toss nobody would be able to see.
 */
alexia.tool(
  'usethere',
  {
    description:
      'Use one saved personality wherever you talk to Alexia through another plugin — a phone, ' +
      'a chat app. Takes the row it is, and reads the box on the settings screen for where. ' +
      'An empty box unbinds it.',
    inputSchema: fromJsonSchema(one),
    annotations: { destructiveHint: false, openWorldHint: false },
  },
  async ({ id }) => {
    const row = await byId(id)
    if (!row) return nope('There is no saved personality with that id.')
    const { use_on: typed } = await settings()
    const where = String(typed ?? '').trim().toLowerCase()
    if (where === '') {
      if (String(row.channel ?? '') === '') return nope(`“${String(row.name)}” is not bound anywhere, so there is nothing to unbind.`)
      await alexia.storage.update('personalities', { channel: '' }, { rowid: Number(row.rowid) })
      await bind()
      return text(`“${String(row.name)}” is no longer bound anywhere. Whatever is in use answers there now.`)
    }
    // One place, one personality: the row that had it lets go first.
    await alexia.storage.update('personalities', { channel: '' }, { channel: where })
    await alexia.storage.update('personalities', { channel: where }, { rowid: Number(row.rowid) })
    await bind()
    return text(
      `“${String(row.name)}” answers on ${where} from the next message there. It is not in use ` +
        'anywhere else, and whatever is in use is untouched.',
    )
  },
)

/** The facts still on offer for a row, as sentences. Anything unreadable is no facts. */
const factsOn = (row) => {
  try {
    const held = row?.facts
    const parsed = typeof held === 'string' ? JSON.parse(held) : held
    return Array.isArray(parsed) ? parsed.filter((one) => typeof one === 'string' && one.trim() !== '') : []
  } catch {
    return []
  }
}

/**
 * **The offer**: facts about you, found in your own words, going to Memory rather than into
 * the personality (improvement 5).
 *
 * **Why they should not be in the personality.** A personality is sent on every step, so a
 * deadline written into it is re-sent fifteen times a task whether it matters or not — and it
 * is a second place the person's name lives, which is two places that can disagree about it.
 * Memory recalls a fact when it is relevant and costs nothing when it is not.
 *
 * **Shown, never taken.** They are listed here and saved only by the button, because what goes
 * into long-term memory is the person's decision and a plugin that wrote to it on their behalf
 * would be a plugin they had to audit.
 */
const factsLine = (facts) => {
  if (facts.length === 0) return ''
  return [
    facts.length === 1 ?
      'One thing in your description is a fact about you rather than a way to behave, so it belongs in memory rather than in every step of every task:'
    : `${String(facts.length)} things in your description are facts about you rather than ways to behave, so they belong in memory rather than in every step of every task:`,
    ...facts.map((one) => `• ${one}`),
    'Nothing has been remembered. “Remember the facts” on the row saves all of them at once.',
  ].join('\n')
}

/**
 * Remember the facts, all of them, on one press (D160).
 *
 * **One confirm for all of them** is the decision, and one button is the whole of it here: a
 * list with every fact ticked is the shape D160 proposed and did not settle, and it is not one
 * the widget set can draw — a plugin may write only its own `status` settings, so it cannot put
 * a dynamic list into a control for somebody. The facts are on screen above the button and on
 * the row's own detail, which is the same information in the order it can actually be shown.
 *
 * **It clears the offer**, so a second press cannot remember everything twice — and `memory`'s
 * own `remember` already refuses a sentence it has, so even a stale row costs nothing.
 */
alexia.tool(
  'recall',
  {
    description:
      'Save the facts found in one personality’s description to long-term memory, all at once. ' +
      'Takes the row it is. The personality itself is not changed.',
    inputSchema: fromJsonSchema(one),
    annotations: { destructiveHint: false, openWorldHint: false },
  },
  async ({ id }) => {
    const row = await byId(id)
    if (!row) return nope('There is no saved personality with that id.')
    const facts = factsOn(row)
    if (facts.length === 0) return nope(`There are no facts waiting from “${String(row.name)}”.`)
    const { answers } = await alexia.answers('memory.remember').catch(() => ({ answers: false }))
    if (!answers) {
      return nope('Nothing here remembers things between conversations, so there is nowhere to put them. Install or switch on a memory plugin and press this again.')
    }

    const failed = []
    for (const fact of facts) {
      // One call per fact, because that is the shape `memory.remember` promises: one fact, one
      // sentence that still reads on its own in a year. The single press is the person's.
      await alexia.capability('memory.remember', { text: fact }).catch((error) => {
        log.warn('could not remember', error)
        failed.push(fact)
      })
    }
    await alexia.storage.update('personalities', { facts: '[]' }, { rowid: Number(row.rowid) })
    const saved = facts.length - failed.length
    return text(
      [
        `Remembered ${String(saved)} of ${String(facts.length)}.`,
        ...(failed.length === 0 ? [] : ['These did not save:', ...failed.map((one) => `• ${one}`)]),
        'They are in long-term memory now, not in the personality, so they cost nothing on a step that does not need them.',
      ].join('\n'),
    )
  },
)

/**
 * Re-adapt: the same words, written again.
 *
 * The description is on the row now, so this needs nothing from the settings box — which is
 * the point. A personality adapted six weeks ago on whatever model was reachable that day can
 * be written again today without the person having to remember what they originally typed, or
 * retype it into a box that is now showing something else.
 */
alexia.tool(
  'readapt',
  {
    description:
      'Write one saved personality again from the same description it was adapted from. ' +
      'Takes the row it is. The version it replaces is kept, and Undo brings it back.',
    inputSchema: fromJsonSchema(one),
    annotations: { destructiveHint: false, openWorldHint: false },
  },
  async ({ id }, ctx) => {
    const row = await byId(id)
    if (!row) return nope('There is no saved personality with that id.')
    const was = versionOf(row)
    if (was.described === '') {
      return nope(
        `“${String(row.name)}” was saved before the words that made it were kept, so there is ` +
          'nothing to write it again from. Adapt writes a new one.',
      )
    }

    // Its own name, so writing it again does not retitle it — the row keeps the name it has.
    const written = await write(ctx, brief(was.described, String(row.name)))
    if (written.error !== undefined) return nope(written.error)

    alexia.progress(ctx, 3, 3, 'Saving')
    await keep(row, was, written)
    return text(
      reply(
        `Wrote “${String(row.name)}” again. Undo brings the previous one back.`,
        written.removed,
        written.doc,
        written,
        await inertLines(written.doc),
      ),
    )
  },
)

/**
 * One new version onto a row, with the one it replaces kept.
 *
 * Re-adapt wrote this first and Refine and Edit want the same five lines, which is the whole
 * reason it is a function: *the previous version is kept* is a promise made on the row action's
 * label, and a third copy of it is a third place it could quietly stop being true.
 */
async function keep(row, was, written) {
  await alexia.storage.update(
    'personalities',
    {
      doc: written.doc,
      // Always both, always together (§2). Written as empty strings where a size did not come
      // back, because leaving a column alone would keep a short document beside a long one it
      // no longer describes — the one failure mode three lengths can have that one cannot.
      doc_small: written.small ?? '',
      doc_medium: written.medium ?? '',
      wrote: written.wrote,
      removed: written.removed,
      at: Date.now(),
      previous: was,
    },
    { rowid: Number(row.rowid) },
  )
  await bind()
}

/**
 * **Which of her unasked behaviours have nothing behind them** (improvement 4).
 *
 * Asked of core one capability at a time, and only about the ones a line actually named —
 * `alexia/answers` runs nothing and tells this plugin nothing about who would answer, so the
 * invariant holds the same way `alexia/capability/call` keeps it one step further on.
 *
 * Every failure here is silence. A core too old to know the method, a method that throws, a
 * capability nobody recognises: the line is simply not checked, and the note says how many
 * were looked at rather than claiming the rest are fine.
 */
async function inertLines(doc) {
  const section = sectionOf(doc, 'What you do without being asked')
  const looked = wants(section)
  if (looked.length === 0) return ''
  const answered = {}
  for (const cap of asked(section)) {
    answered[cap] = await alexia.answers(cap).catch(() => ({ answers: true, here: false }))
  }
  return inertNote(inert(section, answered), looked.length)
}

/** What a change did, over the words it did it to — the sentence, then the lines. */
const showing = (was, now) => `What changed (${sizeOf(was, now)}):\n\n${changed(was, now)}`

/**
 * Refine: the same personality, one thing about it different.
 *
 * **Why this is not Re-adapt.** Re-adapt throws the document away and writes it again from the
 * original description, so *more blunt* would mean editing the description and hoping the
 * second draft keeps everything you liked about the first. Refine is the way a person actually
 * talks about this: here is who she is, make her blunter, leave the rest alone.
 *
 * It is also the cheap call. A document is about 500 tokens and the instruction is a sentence;
 * the description Adapt reads was 1,300 on this machine, and it is the one that ran a reasoning
 * model out of room before it had written anything (D157).
 *
 * **The change is shown line by line, and the previous version is kept.** The plan asked for
 * the diff *before* it saves. It saves and then shows it, with Undo as the way back, because
 * this plugin is `lazy` — core may stop it between two presses, and a draft held in memory for
 * a decision nobody has made yet is a draft that is sometimes gone when they make it. A saved
 * version with a kept predecessor is the same promise kept by the storage rather than by the
 * process staying alive.
 */
alexia.tool(
  'refine',
  {
    description:
      'Change one thing about a saved personality, in your own words. Takes the row it is, ' +
      'and reads the sentence in the Refine box on the settings screen. The version it ' +
      'replaces is kept, and Undo brings it back.',
    inputSchema: fromJsonSchema(one),
    annotations: { destructiveHint: false, openWorldHint: false },
  },
  async ({ id }, ctx) => {
    const row = await byId(id)
    if (!row) return nope('There is no saved personality with that id.')
    const { refine_with: asked } = await settings()
    const change = String(asked ?? '').trim()
    if (change === '') {
      return nope('Write what should change — “more blunt”, “stop saying man to man” — then press Refine.')
    }
    const was = versionOf(row)
    if (was.doc === '') return nope(`“${String(row.name)}” has no document to change.`)

    // The last few *That wasn't her* moments on this row, as evidence (improvement 10). Its
    // own row's only: a mark collected under one personality says nothing about another.
    const moments = await alexia.storage.select('moments', {
      where: { personality: Number(row.rowid) },
      order: [['at', 'desc']],
      limit: MOMENTS,
    })
    const written = await write(ctx, refining(was.doc, change, moments), STEPS.refine)
    if (written.error !== undefined) return nope(written.error)

    alexia.progress(ctx, 3, 3, 'Saving')
    await keep(row, was, written)
    // The marks that went with this change have been acted on. Kept, they would ride along with
    // every later Refine — *more blunt* next week rewriting her around complaints already fixed.
    for (const used of moments) await alexia.storage.delete('moments', { rowid: Number(used.rowid) })
    const using = row.active === 1
    return text(
      [
        reply(
          `Changed “${String(row.name)}”.${using ? ' She is using it from your next message.' : ''}` +
            ' Undo brings the previous one back.' +
            (moments.length === 0 ?
              ''
            : ` ${String(moments.length)} answer${moments.length === 1 ? '' : 's'} you marked as not sounding like her went with the change, as examples.`),
          written.removed,
          written.doc,
          written,
          await inertLines(written.doc),
        ),
        '---',
        showing(was.doc, written.doc),
      ].join('\n\n'),
    )
  },
)

/**
 * Edit: the words, by hand, with every check still standing.
 *
 * **Why it is a box on the page and not a field on the row.** A plugin may write exactly one
 * kind of setting — its own `status` — so there is no way for this one to put a document into
 * an editable box for you; and core does not offer `elicitation`, so there is no modal to
 * prefill either. What is left is the honest flow: open the row, which already shows exactly
 * what she is being told, copy it, change it here, press Edit on that row.
 *
 * **The checks are not optional here, and that is the point of routing it through the same
 * two.** A document somebody typed is exactly as able to be half a personality, or to carry a
 * line telling her to skip asking, as one a model wrote — more so, because a person pasting
 * from somewhere else is the import path this plugin does not have yet. `usable` and `check`
 * run on it unchanged (improvement 6, D157).
 */
alexia.tool(
  'edit',
  {
    description:
      'Replace one saved personality with the text in the Edit box on the settings screen. ' +
      'Takes the row it is. The version it replaces is kept, and Undo brings it back.',
    inputSchema: fromJsonSchema(one),
    annotations: { destructiveHint: false, openWorldHint: false },
  },
  async ({ id }) => {
    const row = await byId(id)
    if (!row) return nope('There is no saved personality with that id.')
    const { edit_doc: typed } = await settings()
    const written = String(typed ?? '').trim()
    if (written === '') {
      return nope('The Edit box is empty. Open the row, copy what she is being told, change it there, then press Edit.')
    }
    const was = versionOf(row)
    if (written === was.doc) return nope(`That is what “${String(row.name)}” already says.`)

    const { doc, removed } = check(clean(written))
    if (!usable(doc)) {
      return nope(
        removed.length > 0 ?
          'What is left after the lines below were taken out is not a personality, so nothing ' +
            `was saved.\n\n${noteOf(removed)}`
        : 'That is missing one of the parts of a personality — # a name, then Who you are, ' +
            'How you talk, What you do without being asked, and Hard rules, each with something ' +
            'under it (How you feel and react is welcome, and optional). Nothing was saved.',
      )
    }

    /**
     * Written by whoever typed it, and said so: a document with no model behind it should not
     * read as one a model wrote, on a row whose other column is *Written by*.
     *
     * **And the shorter two go with it** (§2). You typed one document; the other two were
     * derived from the one you replaced, and keeping them would leave a weak model reading a
     * personality two versions old with nothing on screen saying so. `keep()` writes them
     * empty, every model gets what you wrote, and Refine or Re-adapt writes the three again.
     */
    await keep(row, was, { doc, wrote: 'you', removed })
    const had = sizesIn(shorterOf(row))
    const using = row.active === 1
    return text(
      [
        reply(
          `Saved your own “${String(row.name)}”.${using ? ' She is using it from your next message.' : ''}` +
            ' Undo brings the previous one back.' +
            (had.length === 0 ?
              ''
            : ' The shorter lengths went with the version you replaced, so every model now gets what you wrote — Refine or Re-adapt writes them again.'),
          removed,
          doc,
          {},
          await inertLines(doc),
        ),
        '---',
        showing(was.doc, doc),
      ].join('\n\n'),
    )
  },
)

/**
 * Undo, and why it swaps rather than pops.
 *
 * One version is kept, so Undo is its own inverse: press it again and you are back where you
 * started. A one-way pop would make *Undo* the button you cannot undo, which is the one thing
 * a person pressing it is worried about.
 */
alexia.tool(
  'undo',
  {
    description:
      'Put back the previous version of one saved personality. Takes the row it is. ' +
      'Pressing it again returns to the version you undid.',
    inputSchema: fromJsonSchema(one),
    annotations: { destructiveHint: false, openWorldHint: false },
  },
  async ({ id }) => {
    const row = await byId(id)
    if (!row) return nope('There is no saved personality with that id.')
    const prior = priorOf(row)
    if (!prior) return nope(`“${String(row.name)}” has only ever had the one version.`)
    await alexia.storage.update(
      'personalities',
      { ...asRow(prior), previous: versionOf(row) },
      { rowid: Number(row.rowid) },
    )
    await bind()
    return text(`Put back the previous “${String(row.name)}”. Undo again returns to the other one.`)
  },
)

alexia.tool(
  'plainly',
  {
    description: 'Stop using any personality. Nothing is deleted — Alexia goes back to her own voice.',
    annotations: { destructiveHint: false, openWorldHint: false },
  },
  async () => {
    await alexia.storage.update('personalities', { active: 0 }, { active: 1 })
    await bind()
    return text('Speaking plainly. All of them are still saved.')
  },
)

alexia.tool(
  'forget',
  {
    description: 'Delete one saved personality for good. Takes the row it is.',
    inputSchema: fromJsonSchema(one),
    annotations: { destructiveHint: true, openWorldHint: false },
  },
  async ({ id }) => {
    const row = await byId(id)
    if (!row) return nope('There is no saved personality with that id.')
    await alexia.storage.delete('personalities', { rowid: Number(row.rowid) })
    // Its *that wasn't her* marks go with it. Left behind they are not merely clutter: a plugin
    // table's rowid is reused once the highest row is deleted, so the next personality saved
    // would inherit them and Refine would hand it somebody else's complaints as evidence.
    await alexia.storage.delete('moments', { personality: Number(row.rowid) })
    await bind()
    return text(`“${String(row.name)}” is gone.`)
  },
)

alexia.tool(
  'about_personality',
  {
    description:
      'The full text of one saved personality — exactly what Alexia is told. Takes the row it is.',
    inputSchema: fromJsonSchema(one),
    annotations: { readOnlyHint: true, destructiveHint: false, openWorldHint: false },
  },
  async ({ id }) => {
    const row = await byId(id)
    if (!row) return nope('There is no saved personality with that id.')
    const trailer = [
      provenance(row),
      noteOf(removedOf(row)),
      // Asked again here rather than stored with the row: what is installed changes, and a
      // finding saved in September is a finding about September. This is read at the moment
      // somebody opens the row, which is the moment it is true.
      await inertLines(String(row.doc)),
      factsLine(factsOn(row)),
      sizesLine(shorterOf(row)),
      costLine(String(row.doc), shorterOf(row)),
      budgetLine(String(row.doc)),
    ]
      .filter((part) => part !== '')
      .join('\n\n')
    return text(trailer === '' ? String(row.doc) : `${String(row.doc)}\n\n---\n${trailer}`)
  },
)

/**
 * `/persona`, and `/persona <name>` — the same two things the settings screen does, from a
 * phone, where there is no settings screen.
 *
 * **`<name>` arrives under `rest`, which is core's word and not this plugin's** (D177). Core
 * hands over whatever followed the command whole, under that one key for every plugin command
 * alike, and reads none of it. So the name is called `rest` in the schema even though what it
 * holds here is a personality's name: the key belongs to the binding, and the sentence beside
 * it is the only place this plugin gets to say what it wants in there.
 */
alexia.tool(
  'persona',
  {
    description:
      'List every saved personality and say which one is in use. Give a name to switch to ' +
      'that one instead.',
    inputSchema: fromJsonSchema({
      type: 'object',
      properties: { rest: { type: 'string', description: 'Which one to switch to, by name.' } },
      required: [],
    }),
    annotations: { destructiveHint: false, openWorldHint: false },
  },
  async (args) => {
    const rows = await saved()
    const typed = String(args?.rest ?? '').trim()

    if (typed === '') {
      if (rows.length === 0) return text('Nothing written yet. Write one on the Personality screen.')
      const list = rows
        .map((row) => `${row.active === 1 ? '● ' : '○ '}${String(row.name)}`)
        .join('\n')
      return text(`${list}\n\n/persona <name> switches. /plainly stops using any of them.`)
    }

    const found = matchName(rows, typed)
    if (found.among) {
      return nope(`“${typed}” could be ${found.among.join(' or ')}. Say more of the name.`)
    }
    if (!found.row) return nope(`There is no personality called “${typed}”.`)
    await alexia.storage.update('personalities', { active: 0 }, { active: 1 })
    await alexia.storage.update('personalities', { active: 1 }, { rowid: Number(found.row.rowid) })
    await bind()
    return text(`Using “${String(found.row.name)}” from your next message.`)
  },
)

/**
 * The binding, and why it is a binding rather than a branch.
 *
 * With nothing in use this capability is **not provided at all**, so core's own lookup
 * comes back empty and it never makes the call. A plugin that answered with an empty
 * string would still have cost a spawn and a round trip to say nothing.
 */
async function bind() {
  const using = await active()
  /**
   * **A column that does not exist yet is not an error, it is a machine where nobody has
   * bound anything.** A plugin table grows a column the first time a key appears (storage.md),
   * so `channel` is simply absent until something is bound — and a throw here would leave
   * every binding below unset, which is the whole plugin silently not providing a personality.
   */
  const rows = await alexia.storage
    .count('personalities', { channel: { ne: '' } })
    .then((many) => many > 0)
    .catch(() => false)
  // A style, a bond or a win is something to say too, with no personality chosen at all.
  const bound = rows || (await adding())
  /**
   * **Three bindings, and each says something different about what is here.**
   *
   * `persona.personality` is offered whenever *anything* would answer — the one in use, or a
   * row bound to a place (improvement 9) — because core asks it per task and per channel, and
   * a task from a phone whose personality is bound is a task this plugin has an answer for
   * even when nothing is in use at the desk.
   *
   * `persona.in_use` is offered only when something is in use, because the chip's whole job is
   * to name it and there is nothing to name otherwise.
   *
   * `persona.not_her` is offered on the same terms as the chip: *that was out of character* is
   * a thing to say about a personality, and with none in use there is no character it was out
   * of — so the button is not drawn, rather than drawn and answering nothing.
   */
  standing.update({ _meta: using || bound ? { 'alexia/provides': ['persona.personality'] } : {} })
  named.update({ _meta: using ? { 'alexia/provides': ['persona.in_use'] } : {} })
  outOf.update({ _meta: using ? { 'alexia/provides': ['persona.not_her'] } : {} })
  await report()
}

await alexia.start()
await bind()
// Adapt, Use, Forget and Speak plainly all call `bind()` themselves. This is for the
// settings screen, where the description can be edited without anything else happening.
alexia.onSettingsChanged(() => void bind())
log.info(`${alexia.manifest.name} is ready`)
