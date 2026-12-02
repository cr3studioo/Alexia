// SPDX-License-Identifier: AGPL-3.0-only
// Pure: health rows in, nights out.

export const MIN = 60_000
export const DAY = 86_400_000
const ASLEEP = ['asleep', 'core', 'deep', 'rem']

/** The local calendar day of an instant, YYYY-MM-DD. */
export const localDay = (ms, tzOffsetMin = 0) => new Date(ms + tzOffsetMin * MIN).toISOString().slice(0, 10)
/** Whole days from day `a` to day `b`. */
export const daysBetween = (a, b) => Math.round((Date.parse(b) - Date.parse(a)) / DAY)

/** Minutes covered by the rows, overlaps counted once. */
function minutes(rows) {
  let total = 0
  let end = -Infinity
  for (const r of [...rows].sort((a, b) => a.start - b.start)) {
    if (r.end > end) total += r.end - Math.max(r.start, end)
    end = Math.max(end, r.end)
  }
  return Math.round(total / MIN)
}

/**
 * A night is the sleep samples that start between 18:00 and 14:00 the next day, dated by the
 * morning. Without stage data, time in bed stands in for time asleep.
 * shortcut: one UTC offset for all rows, so a night next to a clock change can shift by an hour.
 */
export function nights(rows, tzOffsetMin = 0) {
  const byDate = new Map()
  for (const row of rows) {
    if (row.kind !== 'sleep') continue
    // Six hours later, 18:00 is the next day's midnight and 14:00 is 20:00.
    const shifted = new Date(row.start + tzOffsetMin * MIN + 6 * 60 * MIN)
    if (shifted.getUTCHours() >= 20) continue
    const date = shifted.toISOString().slice(0, 10)
    if (!byDate.has(date)) byDate.set(date, [])
    byDate.get(date).push(row)
  }
  return [...byDate]
    .map(([date, all]) => {
      const staged = all.filter((r) => r.stage && r.stage !== 'inBed')
      const used = staged.length > 0 ? staged : all
      const of = (stages) => minutes(staged.filter((r) => stages.includes(r.stage)))
      const inBedMin = staged.length > 0 ? 0 : minutes(all)
      return {
        date,
        asleepMin: staged.length > 0 ? of(ASLEEP) : inBedMin,
        inBedMin,
        deepMin: of(['deep']),
        remMin: of(['rem']),
        awakeMin: of(['awake']),
        start: Math.min(...used.map((r) => r.start)),
        end: Math.max(...used.map((r) => r.end)),
      }
    })
    .sort((a, b) => a.date.localeCompare(b.date))
}

/** How many nights in a row, ending with the newest, were shorter than `h` hours. */
export function shortNights(list, h) {
  let count = 0
  for (let i = list.length - 1; i >= 0; i--) {
    const night = list[i]
    if (!(night.asleepMin > 0 && night.asleepMin < h * 60)) break
    if (i < list.length - 1 && daysBetween(night.date, list[i + 1].date) !== 1) break
    count++
  }
  return count
}

/** "5 h 10 min". */
export const hm = (min) => {
  const total = Math.round(min)
  return `${Math.floor(total / 60)} h ${String(total % 60).padStart(2, '0')} min`
}
