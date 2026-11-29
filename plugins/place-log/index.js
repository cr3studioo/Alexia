// SPDX-License-Identifier: AGPL-3.0-only
import { realpathSync } from 'node:fs'
import { pathToFileURL } from 'node:url'
import { fromJsonSchema, log, plugin } from '@alexia/sdk'
import { createPlaces } from './places.js'

/**
 * Places — the owner's location history, sent by their iPhone through the hub and kept on this
 * computer. `location_record` is fed by the hub, never chosen by a model; `location_history`
 * answers "where was I…".
 *
 * **Coordinates are private.** They are never logged and never put in an error message.
 *
 * It only starts serving when run as the entry point, so importing it (as the tests do) never
 * attaches to stdio.
 */

const alexia = plugin()
const places = createPlaces({ storage: alexia.storage })

const refuse = (text) => ({ isError: true, content: [{ type: 'text', text }] })
const clock = (at) => new Date(at).toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit' })
const near = (visit) => `${clock(visit.from)}–${visit.to === undefined ? '' : clock(visit.to)} near ${visit.lat.toFixed(3)}, ${visit.lon.toFixed(3)}`

alexia.tool(
  'location_record',
  {
    description: 'Keep a batch of places the owner’s iPhone recorded. The hub calls this itself.',
    inputSchema: fromJsonSchema({
      type: 'object',
      properties: {
        items: {
          type: 'array',
          maxItems: 500,
          items: {
            type: 'object',
            properties: {
              at: { type: 'number', description: 'Unix milliseconds.' },
              lat: { type: 'number' },
              lon: { type: 'number' },
              accuracy: { type: 'number', description: 'Metres.' },
              kind: { type: 'string', enum: ['point', 'arrive', 'leave'] },
              device: { type: 'string' },
            },
            required: ['at', 'lat', 'lon', 'accuracy', 'kind'],
          },
        },
      },
      required: ['items'],
    }),
    annotations: { readOnlyHint: false, destructiveHint: false, openWorldHint: false },
    _meta: { 'alexia/provides': ['location.record'], 'alexia/hub-only': true },
  },
  async ({ items } = {}) => {
    try {
      const keep = (await alexia.settings()).keep_days
      const { added, skipped } = await places.record(items, keep)
      return { content: [{ type: 'text', text: `Kept ${String(added)} new ${added === 1 ? 'place' : 'places'}.` }], structuredContent: { added, skipped } }
    } catch (error) {
      return refuse(error.message)
    }
  },
)

alexia.tool(
  'location_history',
  {
    description: 'Where the owner was in a time range, from their iPhone: visits (arrived and left) and points, oldest first. At most 31 days at a time. Use for "where was I…".',
    inputSchema: fromJsonSchema({
      type: 'object',
      properties: {
        from: { type: 'number', description: 'Start, Unix milliseconds.' },
        to: { type: 'number', description: 'End, Unix milliseconds, at most 31 days after the start.' },
        limit: { type: 'integer', minimum: 1, maximum: 500, description: 'How many visits and points at most, 1 to 500. Defaults to 100.' },
      },
      required: ['from', 'to'],
    }),
    annotations: { readOnlyHint: true, openWorldHint: false },
    _meta: { 'alexia/provides': ['location.history'] },
  },
  async ({ from, to, limit } = {}) => {
    try {
      const { visits, points } = await places.history({ from, to, limit })
      const text =
        visits.length > 0 ? visits.map(near).join('\n')
        : points.length > 0 ? `${String(points.length)} ${points.length === 1 ? 'point' : 'points'} recorded, no visits.`
        : 'No places were recorded in that time.'
      return { content: [{ type: 'text', text }], structuredContent: { visits, points } }
    } catch (error) {
      return refuse(error.message)
    }
  },
)

if (isEntry()) {
  await alexia.start()
  log.info(`${alexia.manifest.name} is ready`)
}

/** True when run as the entry point (argv[1] resolved through links, as Node resolves import.meta.url). */
function isEntry() {
  if (!process.argv[1]) return false
  try {
    return import.meta.url === pathToFileURL(realpathSync(process.argv[1])).href
  } catch {
    return false
  }
}

export default alexia
