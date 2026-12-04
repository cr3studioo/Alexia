// SPDX-License-Identifier: AGPL-3.0-only
import { realpathSync } from 'node:fs'
import { pathToFileURL } from 'node:url'
import { fromJsonSchema, log, plugin } from '@alexia/sdk'
import { createFinder } from './finder.js'

/**
 * Photo search — the text index of the owner's iPhone photos, kept on this computer.
 * `photos_index` is fed by the hub, never chosen by a model; `photos_search` answers "find the
 * photo of…".
 *
 * **What is in a photo is private.** Labels and text are never logged or put in an error message.
 *
 * It only starts serving when run as the entry point, so importing it (as the tests do) never
 * attaches to stdio.
 */

const alexia = plugin()
const finder = createFinder({ storage: alexia.storage })

const refuse = (text) => ({ isError: true, content: [{ type: 'text', text }] })
const day = (at) => new Date(at).toISOString().slice(0, 10)

alexia.tool(
  'photos_index',
  {
    description: 'Keep a batch of photo descriptions made on the owner’s iPhone. The hub calls this itself.',
    inputSchema: fromJsonSchema({
      type: 'object',
      properties: {
        items: {
          type: 'array',
          maxItems: 200,
          items: {
            type: 'object',
            properties: {
              id: { type: 'string', description: 'The phone’s identifier for the photo.' },
              takenAt: { type: 'number', description: 'Unix milliseconds.' },
              labels: { type: 'array', maxItems: 10, items: { type: 'string', maxLength: 40 } },
              text: { type: 'string', maxLength: 500 },
              lat: { type: 'number' },
              lon: { type: 'number' },
              kind: { type: 'string', enum: ['photo', 'screenshot', 'video'] },
            },
            required: ['id', 'takenAt', 'labels', 'kind'],
          },
        },
      },
      required: ['items'],
    }),
    annotations: { readOnlyHint: false, destructiveHint: false, openWorldHint: false },
    _meta: { 'alexia/provides': ['photos.index'], 'alexia/hub-only': true },
  },
  async ({ items } = {}) => {
    try {
      const { added, updated } = await finder.index(items)
      return { content: [{ type: 'text', text: `Indexed ${String(added + updated)} ${added + updated === 1 ? 'photo' : 'photos'}.` }], structuredContent: { added, updated } }
    } catch (error) {
      return refuse(error.message)
    }
  },
)

alexia.tool(
  'photos_search',
  {
    description: 'Find photos on the owner’s iPhone by what is in them (objects, scenes, text in the picture), best first. Use for "find the photo of…". Each result has a link that shows the picture.',
    inputSchema: fromJsonSchema({
      type: 'object',
      properties: {
        query: { type: 'string', description: 'What is in the photo, in a few words.' },
        from: { type: 'number', description: 'Only photos taken at or after this, Unix milliseconds.' },
        to: { type: 'number', description: 'Only photos taken at or before this, Unix milliseconds.' },
        limit: { type: 'integer', minimum: 1, maximum: 20, description: 'How many, 1 to 20. Defaults to 8.' },
      },
      required: ['query'],
    }),
    annotations: { readOnlyHint: true, openWorldHint: false },
    _meta: { 'alexia/provides': ['photos.search'] },
  },
  async ({ query, from, to, limit } = {}) => {
    try {
      const { items, note } = await finder.search({ query, from, to, limit })
      const text =
        note ?? (items.length === 0 ? 'No photo matched that.'
        : items.map((p) => `${day(p.takenAt)} ${p.labels.join(', ')} [photo](${p.url})`).join('\n'))
      return { content: [{ type: 'text', text }], structuredContent: { items } }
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
