// SPDX-License-Identifier: AGPL-3.0-only
import { fromJsonSchema, log, plugin } from '@alexia/sdk'
import { check } from './check.js'
import { drafts } from './drafts.js'

/**
 * Plugin smith: drafts a plugin in its own folder for the owner to read and install. It never
 * installs or enables one. Running a draft's code is asked about every time.
 */

const alexia = plugin()
const store = async () => drafts((await alexia.host()).paths.ownDir)

/** Only an explicit yes. No answer, or a host that cannot ask, is a no. */
async function allowed(id, dir) {
  try {
    const answer = await alexia.server.server.elicitInput(
      {
        mode: 'form',
        message: `Run the code of the draft "${id}" to test it? A model wrote it, nobody has reviewed it, and it runs with your full rights. It is in ${dir}.`,
        requestedSchema: {
          type: 'object',
          properties: { allow: { type: 'boolean', title: 'Run it', default: false } },
          required: ['allow'],
        },
      },
      { timeout: 5 * 60_000 },
    )
    return answer?.action === 'accept' && answer.content?.allow === true
  } catch {
    return false
  }
}

const str = { type: 'string' }
const READS = { readOnlyHint: true, destructiveHint: false, openWorldHint: false }
// Not destructive: it only ever writes inside this plugin's own folder.
const WRITES = { readOnlyHint: false, destructiveHint: false, openWorldHint: false }
const RISKY = { readOnlyHint: false, destructiveHint: true, openWorldHint: false }

const tool = (name, description, properties, annotations, run) =>
  alexia.tool(
    name,
    {
      description,
      inputSchema: fromJsonSchema({ type: 'object', properties, required: Object.keys(properties) }),
      annotations,
    },
    async (args) => {
      try {
        const out = await run(args ?? {}, await store())
        return { content: Array.isArray(out) ? out : [{ type: 'text', text: out }] }
      } catch (error) {
        return { isError: true, content: [{ type: 'text', text: String(error?.message ?? error) }] }
      }
    },
  )

tool(
  'draft_new',
  'Start a new plugin draft from the template, when the owner asks for something no plugin does. Read the write-a-plugin skill first.',
  { name: str, summary: str },
  WRITES,
  async ({ name, summary }, d) => JSON.stringify(await d.create(name, summary)),
)

tool(
  'draft_write',
  'Write one whole file of a draft: plugin.json, index.js, README.md, test/<name>.test.js or skills/<name>/SKILL.md.',
  { id: str, file: str, text: str },
  WRITES,
  ({ id, file, text }, d) => {
    d.write(id, file, text)
    return `Wrote ${file}.`
  },
)

tool('draft_read', 'Read one file of a draft.', { id: str, file: str }, READS, ({ id, file }, d) => d.read(id, file))

tool('drafts', 'List the plugin drafts and their files.', {}, READS, (_, d) => JSON.stringify(d.list()))

tool(
  'draft_check',
  "Check a draft before handing it over. It asks the owner, then runs the draft's tests and the conformance suite. Do not say a draft works unless ok is true.",
  { id: str },
  RISKY,
  async ({ id }, d) => {
    const dir = d.dir(id)
    return JSON.stringify(await check(dir, { mayRun: () => allowed(id, dir) }))
  },
)

tool('draft_zip', 'Zip a draft and attach it, for the owner to read and install.', { id: str }, WRITES, ({ id }, d) => [
  { type: 'text', text: 'Read it, then install it from Plugins → Add a plugin.' },
  alexia.file(d.zip(id), { mime: 'application/zip' }),
])

tool('draft_remove', 'Delete a draft and its zip.', { id: str }, RISKY, ({ id }, d) => {
  d.remove(id)
  return `Removed ${id}.`
})

await alexia.start()
log.info(`${alexia.manifest.name} is ready`)
