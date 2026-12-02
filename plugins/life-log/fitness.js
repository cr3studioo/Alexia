// SPDX-License-Identifier: AGPL-3.0-only
// Pure: what was said, and what the rows add up to. Observations only, never advice.
import { DAY, MIN, daysBetween, hm, localDay, nights, shortNights } from './sleep.js'

// Matched after diacritics are stripped; the specific ones come before "gym".
const ACTIVITIES = [
  ['squat', /\b(squat\w*|drep\w*)/],
  ['bench press', /\b(bench\w*)/],
  ['deadlift', /\b(deadlift\w*|mrtv\w+ tah\w*)/],
  ['push-ups', /\b(push[- ]?ups?|klik(y|u|ov)?)\b/],
  ['pull-ups', /\b(pull[- ]?ups?|shyb\w*)/],
  ['run', /\b(run|runs|ran|running|jog\w*|beh|behu|behal\w*|bezel\w*|bezet)\b/],
  ['walk', /\b(walk\w*|chuze|chuzi|prochazk\w*|chodil\w*)\b/],
  ['cycling', /\b(bik(e|ed|ing)|cycl\w*|kolo|kole)\b/],
  ['swim', /\b(swim\w*|swam|plav\w*)/],
  ['hike', /\b(hik(e|ed|ing)|tura|turu|ture)\b/],
  ['yoga', /\b(yoga|joga|jogu|joze)\b/],
  ['gym', /\b(gym|workout|work(ed)? out|posilovn\w*|posiloval\w*|cvicil\w*|cviceni)\b/],
]

const all = (text, re) => [...text.matchAll(re)].map((m) => Number(m[1]))
const sum = (list) => list.reduce((a, b) => a + b, 0)

/** "běh 5 km 28 min" → { activity: 'run', distanceKm: 5, durationMin: 28 }; null if no activity is named. */
export function parseSaid(text) {
  const said = String(text ?? '')
    .normalize('NFD')
    .replace(/\p{M}/gu, '')
    .toLowerCase()
    .replace(/(\d),(\d)/g, '$1.$2')
  const activity = ACTIVITIES.find(([, re]) => re.test(said))?.[0]
  if (!activity) return null
  const out = { activity }
  const durationMin =
    sum(all(said, /(\d+(?:\.\d+)?)\s*(?:h|hrs?|hours?|hod\w*)\b/g)) * 60 +
    sum(all(said, /(\d+(?:\.\d+)?)\s*min(?:s|ut\w*)?\b/g))
  if (durationMin > 0) out.durationMin = Math.round(durationMin)
  const [km] = all(said, /(\d+(?:\.\d+)?)\s*(?:km|kilomet\w*)\b/g)
  if (km > 0) out.distanceKm = km
  const sets = said.match(/(\d+)\s*[x×]\s*(\d+)/)
  if (sets) {
    const [kg] = all(said, /(\d+(?:\.\d+)?)\s*(?:kg|kil)\b/g)
    // At most 50 sets: a typo must not build a huge list.
    out.sets = Array.from({ length: Math.min(Number(sets[1]), 50) }, () => ({ reps: Number(sets[2]), ...(kg > 0 && { kg }) }))
  }
  return out
}

/** Totals of the rows that ended in the last `days` days. */
export function week(rows, now, days = 7) {
  const recent = rows.filter((r) => r.end > now - days * DAY && r.end <= now + DAY)
  const workouts = recent.filter((r) => r.kind === 'workout')
  return {
    workouts: workouts.length,
    minutes: Math.round(sum(workouts.map((r) => r.end - r.start)) / MIN),
    steps: Math.round(sum(recent.filter((r) => r.kind === 'steps').map((r) => Number(r.value) || 0))),
  }
}

const num = (value, fallback) => (Number(value) > 0 ? Number(value) : fallback)
const totals = (t) => `${t.workouts} workouts, ${t.minutes} min, ${t.steps} steps`

/** The two gentle notices. Silent when switched off, or when the data is older than two days. */
export function notices(rows, settings, now, tz = 0) {
  const today = localDay(now, tz)
  const found = []
  if (settings.nudge_sleep !== false) {
    const list = nights(rows, tz)
    const last = list.at(-1)
    if (last && daysBetween(last.date, today) <= 2 && shortNights(list, num(settings.short_night_h, 6)) >= 2) {
      found.push({
        key: `life-log:sleep:${last.date}`,
        text: `Two short nights in a row: ${hm(list.at(-2).asleepMin)} and ${hm(last.asleepMin)}.`,
        why: 'From your sleep data.',
        urgency: 'low',
      })
    }
  }
  if (settings.nudge_move !== false) {
    const alive = rows.some((r) => now - r.end <= 2 * DAY)
    const last = Math.max(...rows.filter((r) => r.kind === 'workout').map((r) => r.end))
    if (alive && Number.isFinite(last)) {
      const date = localDay(last, tz)
      const gap = daysBetween(date, today)
      if (gap >= num(settings.rest_days, 4)) {
        found.push({ key: `life-log:move:${date}`, text: `No workout logged for ${gap} days.`, why: 'From your fitness log.', urgency: 'low' })
      }
    }
  }
  return found
}

/** The brief's lines: morning (last night, yesterday) or weekly totals; '' when there is no data. */
export function brief(rows, kind, now, tz = 0) {
  const today = localDay(now, tz)
  const lines = []
  if (kind === 'morning') {
    const night = nights(rows, tz).find((n) => n.date === today)
    if (night?.asleepMin > 0) lines.push(`Sleep: ${hm(night.asleepMin)} ${night.inBedMin ? 'in bed' : 'asleep'}.`)
    const yesterday = localDay(now - DAY, tz)
    // A day's steps carry their date in the id; a workout is dated by when it ended.
    const moved = rows.filter((r) =>
      r.kind === 'steps' ? r.id === `steps:${yesterday}` : r.kind === 'workout' && localDay(r.end, tz) === yesterday,
    )
    if (moved.length > 0) lines.push(`Moved: ${totals(week(moved, now, 3))} yesterday.`)
  } else if (kind === 'weekly') {
    const list = nights(rows, tz).filter((n) => n.asleepMin > 0 && daysBetween(n.date, today) < 7)
    if (list.length > 0) lines.push(`Sleep: ${hm(sum(list.map((n) => n.asleepMin)) / list.length)} on average over ${list.length} nights.`)
    const t = week(rows, now)
    if (t.workouts > 0 || t.steps > 0) lines.push(`Moved: ${totals(t)}.`)
  }
  return lines.join('\n')
}
