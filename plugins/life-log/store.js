// SPDX-License-Identifier: AGPL-3.0-only
// The `health` table. A column appears with its first value, so absent fields are left out
// of a row instead of written as null (which would make a number column text).
import { DAY } from './sleep.js'

const KINDS = ['sleep', 'workout', 'steps', 'restingHr']
const STAGES = ['inBed', 'asleep', 'awake', 'core', 'deep', 'rem']

/** The row for a valid item, else null. */
function rowOf(item, source) {
  const { id, kind, start, end, value, unit, stage, activity, detail } = item ?? {}
  if (typeof id !== 'string' || id === '' || id.length > 200 || !KINDS.includes(kind)) return null
  if (!Number.isInteger(start) || !Number.isInteger(end) || start < 0 || end < start || end - start > 31 * DAY) return null
  const row = { id, kind, start, end, source }
  if (Number.isFinite(value)) row.value = value
  if (typeof unit === 'string') row.unit = unit.slice(0, 40)
  if (STAGES.includes(stage)) row.stage = stage
  if (typeof activity === 'string') row.activity = activity.slice(0, 80)
  if (typeof detail === 'string') row.detail = detail
  return row
}

export function createStore(storage) {
  return {
    /**
     * Same id: a newer end replaces, and so does the same end with another value or detail; an
     * older end or an identical row is skipped. Invalid items are skipped.
     */
    async record(items, source = 'phone') {
      const rows = items.map((item) => rowOf(item, source))
      const ids = rows.filter(Boolean).map((r) => r.id)
      const kept = new Map()
      if (ids.length > 0) {
        for (const r of await storage.select('health', { where: { id: { in: ids } } })) kept.set(r.id, r)
      }
      let added = 0
      for (const row of rows) {
        if (!row) continue
        const old = kept.get(row.id)
        // Only fields the new row has: update leaves the others, so they would differ for ever.
        const changed = (key) => row[key] !== undefined && row[key] !== old[key]
        if (old && (row.end < old.end || (row.end === old.end && !changed('value') && !changed('detail')))) continue
        if (old) await storage.update('health', row, { id: row.id })
        else await storage.insert('health', row)
        kept.set(row.id, row)
        added++
      }
      return { added, skipped: items.length - added }
    },

    /** Rows that ended at or after `since`. */
    since: (since) => storage.select('health', { where: { end: { gte: since } } }),

    /** Deletes rows that ended before `before` (epoch ms), or every row when it is undefined. */
    forget: (before) => storage.delete('health', before === undefined ? { all: true } : { end: { lt: before } }),
  }
}
