// SPDX-License-Identifier: AGPL-3.0-only

/**
 * The text index of the phone's photos, in the plugin's own table `photos`. Labels and text
 * describe what is in a picture and are **private**: never logged, never in an error message.
 */

export const MAX_ITEMS = 200
const STOP = new Set(['the', 'and', 'photo', 'picture', 'of', 'from', 'with', 'my'])
const KINDS = ['photo', 'screenshot', 'video']
// ponytail: search reads every row up to this cap and scores in memory; add a real index if a library outgrows it.
const READ_CAP = 50_000

const num = (v) => typeof v === 'number' && Number.isFinite(v)

function check(item) {
  const ok =
    item !== null &&
    typeof item === 'object' &&
    typeof item.id === 'string' &&
    item.id.length > 0 &&
    item.id.length <= 200 &&
    num(item.takenAt) &&
    Array.isArray(item.labels) &&
    item.labels.length <= 10 &&
    item.labels.every((l) => typeof l === 'string' && l.length <= 40) &&
    (item.text === undefined || (typeof item.text === 'string' && item.text.length <= 500)) &&
    (item.lat === undefined || num(item.lat)) &&
    (item.lon === undefined || num(item.lon)) &&
    KINDS.includes(item.kind)
  if (!ok) throw new Error('Some of those photos were not in the expected form, so none were kept.')
}

export const urlOf = (id) => `alexia://photo/${encodeURIComponent(id)}`

export function createFinder({ storage }) {
  return {
    /** New ids are added; an id already kept is updated. */
    async index(items) {
      if (!Array.isArray(items)) throw new Error('Give the photos as a list.')
      if (items.length > MAX_ITEMS) throw new Error(`That is too many photos at once (more than ${String(MAX_ITEMS)}).`)
      items.forEach(check)
      let added = 0
      let updated = 0
      for (const item of items) {
        const row = {
          takenAt: item.takenAt,
          labels: JSON.stringify(item.labels),
          text: item.text ?? '',
          lat: item.lat ?? null,
          lon: item.lon ?? null,
          kind: item.kind,
        }
        if ((await storage.update('photos', row, { id: item.id })) > 0) updated += 1
        else {
          await storage.insert('photos', { id: item.id, ...row })
          added += 1
        }
      }
      return { added, updated }
    },

    /** Best score first, then newest. `note` is a sentence when the words left nothing to look for. */
    async search({ query, from, to, limit = 8 } = {}) {
      const words = [...new Set(String(query ?? '').toLowerCase().split(/[^\p{L}\p{N}]+/u))].filter((w) => w.length >= 3 && !STOP.has(w))
      if (words.length === 0) return { items: [], note: 'Say what is in the photo, for example "whiteboard" or "dog".' }
      const max = Math.min(20, Math.max(1, Math.trunc(Number(limit)) || 8))
      const rows = await storage.select('photos', { ...(num(from) && { where: { takenAt: { gte: from } } }), limit: READ_CAP })
      const items = []
      for (const row of rows) {
        if (num(to) && row.takenAt > to) continue
        const labels = JSON.parse(row.labels)
        const hay = `${labels.join(' ')} ${row.text}`.toLowerCase()
        const score = words.filter((w) => hay.includes(w)).length
        if (score > 0) items.push({ score, id: row.id, takenAt: row.takenAt, labels, ...(row.text !== '' && { text: row.text }), url: urlOf(row.id) })
      }
      items.sort((a, b) => b.score - a.score || b.takenAt - a.takenAt)
      return { items: items.slice(0, max).map(({ id, takenAt, labels, text, url }) => ({ id, takenAt, labels, ...(text !== undefined && { text }), url })) }
    },
  }
}
