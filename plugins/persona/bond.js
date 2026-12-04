// SPDX-License-Identifier: AGPL-3.0-only

/**
 * (CO-05, PE-08) The bond and the wins. Familiarity, said plainly: no claims of feelings or need.
 * A turn is the owner's conversation, so only counts, dates, one nickname and win paraphrases of
 * at most 80 characters are kept. Never a whole long message.
 */

const DAY = 86_400_000
const LONGEST_WIN = 80
const MOST_WINS = 50
const KEEP_WINS = 31 * DAY
/** No line added to the personality is longer than this. */
const LONGEST_LINE = 300

const WIN =
  /(?<!\p{L})(passed(?!\s+(?:away|out|on)(?!\p{L}))|got the job|finished|shipped|won(?!['’])|personal best|udělala? jsem zkoušku|dokončila?|vyhrála?|povedlo se)(?!\p{L})/iu
const NEGATED = /(?<!\p{L})(not|no|never|nothing|nobody|ne|ani|nikdy|didnt|havent|hasnt|wasnt)(?!\p{L})|n['’]t(?!\p{L})/iu

/** The first sentence that reports a win: not a question, not a negation. */
const winIn = (text) =>
  (String(text ?? '').match(/[^.!?\n]+[.!?]*/g) ?? [])
    .map((sentence) => sentence.trim())
    .find((sentence) => !sentence.includes('?') && WIN.test(sentence) && !NEGATED.test(sentence))

export const isWin = (text) => winIn(text) !== undefined

/** At most 80 characters around the winning words. */
function paraphrase(sentence) {
  const plain = sentence.replace(/\s+/g, ' ').replace(/[.!]+$/, '')
  if (plain.length <= LONGEST_WIN) return plain
  const from = Math.max(0, Math.min(plain.search(WIN) - 20, plain.length - LONGEST_WIN))
  return plain.slice(from, from + LONGEST_WIN).trim()
}

// Only at the start of a sentence, so "don't call me X" and "can you call me X" are not names.
const NAMED =
  /(?:^|[.!?\n])\s*(?:(?:please|just|you can|from now on,?|prosím,?|odteď)\s+)?(?:call me|říkej mi)\s+(\p{L}[\p{L}'’-]{0,29})(?=\s*(?:[.!,\n]|$|please|prosím))/iu
const NOT_NAMES = new Set('back tomorrow later tonight today now soon again maybe anytime crazy to tak pravdu zítra později'.split(' '))

const nicknameIn = (said) => {
  const name = NAMED.exec(String(said ?? ''))?.[1]
  return name && !NOT_NAMES.has(name.toLowerCase()) ? name : undefined
}

/** The day on this computer's clock. */
const dayOf = (at) => {
  const d = new Date(at)
  const two = (n) => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`
}

/** One answered turn, added to what is known. Pure. */
export function observe(state, { said, at }) {
  const when = Number.isFinite(at) ? at : Date.now()
  const day = dayOf(when)
  const next = { days: 0, ...state }
  if (next.last === undefined || day > next.last) {
    next.days += 1
    next.last = day
    next.first ??= day
  }
  const nickname = nicknameIn(said)
  if (nickname) next.nickname = nickname
  next.wins = (next.wins ?? []).filter((win) => when - win.at < KEEP_WINS)
  const won = winIn(said)
  if (won) {
    const text = paraphrase(won)
    if (!next.wins.some((win) => win.text === text)) next.wins.push({ text, at: when, celebrated: false })
    next.wins = next.wins.slice(-MOST_WINS)
  }
  return next
}

/** "close" needs 90 days talked and six months between the first and the latest of them. */
export function stage(state) {
  const days = state?.days ?? 0
  if (days < 14) return 'new'
  if (days < 90) return 'familiar'
  const half = new Date(`${state.first}T00:00:00Z`)
  half.setUTCMonth(half.getUTCMonth() + 6)
  return new Date(`${state.last}T00:00:00Z`) >= half ? 'close' : 'familiar'
}

export function bondLine(state) {
  const now = stage(state)
  const lines = []
  if (now === 'familiar') {
    lines.push(`You've talked with them on ${state.days} days; it's fine to be relaxed and to refer back to things you both know.`)
  }
  if (now === 'close') {
    lines.push(`You've talked with them on ${state.days} days since ${state.first}; talk like someone who knows them well, without making anything of it.`)
  }
  if (state?.nickname) lines.push(`They asked to be called ${state.nickname}.`)
  return lines.length > 0 ? lines.join(' ').slice(0, LONGEST_LINE) : null
}

const uncelebrated = (state, now) => (state?.wins ?? []).findLast((win) => !win.celebrated && now - win.at < DAY)

export function winLine(state, now) {
  const win = uncelebrated(state, now)
  return win ? `They mentioned: ${win.text}. Congratulate them once, specifically, then move on.` : null
}

/** The state with the win {@link winLine} named marked as used. */
export function celebrated(state, now) {
  const used = uncelebrated(state, now)
  return { ...state, wins: (state?.wins ?? []).map((win) => (win === used ? { ...win, celebrated: true } : win)) }
}

export function weeklyWins(state, now) {
  const wins = (state?.wins ?? []).filter((win) => now - win.at < 7 * DAY)
  return wins.length > 0 ? ['Wins this week', ...wins.map((win) => `- ${win.text}`)].join('\n') : ''
}

/** What she knows of the bond, in plain words. */
export function told(state) {
  if (!state?.days) return 'Nothing yet.'
  return [
    `Talked on ${state.days} day${state.days === 1 ? '' : 's'}, first on ${state.first}, last on ${state.last}. Stage: ${stage(state)}.`,
    ...(state.nickname ? [`You asked to be called ${state.nickname}.`] : []),
    ...(state.wins?.length > 0 ? ['Wins noted:', ...state.wins.map((win) => `- ${win.text}`)] : []),
  ].join('\n')
}

/**
 * `turn.finished`: storage only, no model call. `remember` gets a newly picked-up nickname and is
 * not waited for.
 */
export async function finished(storage, turn, remember) {
  const before = (await storage.get('bond')) ?? {}
  const after = observe(before, turn)
  await storage.set('bond', after)
  if (after.nickname && after.nickname !== before.nickname) {
    void Promise.resolve(remember(`The user likes to be called ${after.nickname}.`)).catch(() => {})
  }
  return after
}

export const reset = (storage) => storage.remove('bond')
