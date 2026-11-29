// SPDX-License-Identifier: AGPL-3.0-only
import { randomUUID } from 'node:crypto'

/**
 * The owner's location history: points and iOS visits the phone sent, kept in the plugin's own
 * table `points`. **Coordinates are private**: never logged, never in an error message.
 */

export const MAX_ITEMS = 500
export const MAX_RANGE_MS = 31 * 86_400_000
const DAY = 86_400_000
const HOUR = 3_600_000
const KINDS = ['point', 'arrive', 'leave']
// ponytail: a hard read cap (a 31-day range stays well under it); page the read if it ever bites.
const READ_CAP = 20_000

const num = (v) => typeof v === 'number' && Number.isFinite(v)

function check(item) {
  const ok =
    item !== null &&
    typeof item === 'object' &&
    num(item.at) &&
    item.at > 0 &&
    num(item.lat) &&
    item.lat >= -90 &&
    item.lat <= 90 &&
    num(item.lon) &&
    item.lon >= -180 &&
    item.lon <= 180 &&
    num(item.accuracy) &&
    item.accuracy >= 0 &&
    KINDS.includes(item.kind) &&
    (item.device === undefined || typeof item.device === 'string')
  if (!ok) throw new Error('Some of those places were not in the expected form, so none were kept.')
}

export function createPlaces({ storage, now = Date.now }) {
  let lastPrune = 0

  /** Delete what is older than `keepDays`. 0 (or anything not positive) keeps everything. */
  async function prune(keepDays) {
    const days = Number(keepDays)
    if (!(days > 0)) return 0
    return storage.delete('points', { at: { lt: now() - days * DAY } })
  }

  return {
    prune,

    /** Keep the new ones (same `at` and `kind` = already kept). `keepDays` is the setting. */
    async record(items, keepDays) {
      if (!Array.isArray(items)) throw new Error('Give the places as a list.')
      if (items.length > MAX_ITEMS) throw new Error(`That is too many places at once (more than ${String(MAX_ITEMS)}).`)
      items.forEach(check)
      let added = 0
      let skipped = 0
      for (const item of items) {
        const same = await storage.select('points', { where: { at: item.at }, limit: 10 })
        if (same.some((row) => row.kind === item.kind)) {
          skipped += 1
          continue
        }
        await storage.insert('points', {
          id: randomUUID(),
          at: item.at,
          lat: item.lat,
          lon: item.lon,
          accuracy: item.accuracy,
          kind: item.kind,
          ...(item.device !== undefined && { device: item.device }),
        })
        added += 1
      }
      if (now() - lastPrune >= HOUR) {
        lastPrune = now()
        await prune(keepDays)
      }
      return { added, skipped }
    },

    /** Oldest first. A visit is an `arrive` and the next `leave` (none yet: still there). */
    async history({ from, to, limit = 100 } = {}) {
      if (!num(from) || !num(to) || to < from) throw new Error('Give a start and an end time, the end not before the start.')
      if (to - from > MAX_RANGE_MS) throw new Error('That is too long a time to look at: ask for 31 days or less.')
      const max = Math.min(MAX_ITEMS, Math.max(1, Math.trunc(Number(limit)) || 100))
      const rows = (await storage.select('points', { where: { at: { gte: from } }, order: [['at', 'asc']], limit: READ_CAP })).filter((row) => row.at <= to)
      const visits = []
      let open = null
      for (const row of rows) {
        if (row.kind === 'arrive') {
          open = { from: row.at, lat: row.lat, lon: row.lon }
          visits.push(open)
        } else if (row.kind === 'leave' && open) {
          open.to = row.at
          open = null
        }
      }
      const points = rows.filter((row) => row.kind === 'point').map(({ at, lat, lon, accuracy }) => ({ at, lat, lon, accuracy }))
      return { visits: visits.slice(0, max), points: points.slice(0, max) }
    },
  }
}
