// SPDX-License-Identifier: AGPL-3.0-only
import { randomUUID } from 'node:crypto'
import { mkdir, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { fromJsonSchema, log, plugin } from '@alexia/sdk'
import { render } from './chart.js'
import { MOST_ROWS, open, Refused } from './db.js'

/**
 * Data desk: loads the owner's data files into memory, answers with read-only SQL and draws charts.
 * SQL only; nothing the model writes is run as a program. File paths and data are never logged.
 */

const alexia = plugin()
let opened
const database = () => (opened ??= open())
const roots = async () => (await alexia.server.server.listRoots()).roots ?? []
const said = (text, structuredContent) => ({ content: [{ type: 'text', text }], structuredContent })

function tool(name, description, properties, required, annotations, handler) {
  alexia.tool(
    name,
    {
      description,
      inputSchema: fromJsonSchema({ type: 'object', properties, required }),
      annotations: { destructiveHint: false, openWorldHint: false, ...annotations },
    },
    async (args) => {
      try {
        return await handler(args ?? {})
      } catch (error) {
        // DuckDB's and Vega's messages are what the model needs to correct its query or spec.
        if (!(error instanceof Refused)) log.warn(`${name} failed (${String(error?.name)})`)
        return { isError: true, content: [{ type: 'text', text: String(error?.message ?? error) }] }
      }
    },
  )
}

tool(
  'data_load',
  'Load a CSV, TSV, JSON, Parquet or Excel file from a folder the user opened into a table, and say what is in each column. Loading a name again replaces it.',
  {
    path: { type: 'string', description: 'The full path of the file.' },
    name: { type: 'string', description: 'Table name (a-z, 0-9, _). Default: from the file name.' },
    sheet: { type: 'string', description: 'Excel sheet name. Default: the first.' },
  },
  ['path'],
  { readOnlyHint: false, idempotentHint: true },
  async ({ path, name, sheet }) => {
    const out = await (await database()).load(path, { roots: await roots(), name, sheet })
    return said(JSON.stringify(out), out)
  },
)

tool(
  'data_query',
  'Run one read-only DuckDB statement (SELECT, WITH, DESCRIBE, SUMMARIZE or PIVOT) on the loaded tables. Stopped after 20 s.',
  {
    sql: { type: 'string' },
    limit: { type: 'integer', minimum: 1, maximum: MOST_ROWS, description: 'Most rows to return. Default 100.' },
  },
  ['sql'],
  { readOnlyHint: true },
  async ({ sql, limit }) => {
    const out = await (await database()).query(sql, limit)
    return said(JSON.stringify(out), out)
  },
)

tool(
  'data_chart',
  'Draw a chart as a PNG from a Vega-Lite spec. `data` is {"sql": "SELECT ..."} (same rules as data_query, at most 500 rows) or {"values": [...]}. No addresses, files or image marks.',
  { spec: { type: 'object', description: 'The Vega-Lite spec.' }, title: { type: 'string' } },
  ['spec'],
  { readOnlyHint: false },
  async ({ spec, title }) => {
    const rowsFor = async (sql) => {
      const { columns, rows, truncated } = await (await database()).query(sql, MOST_ROWS)
      if (truncated) throw new Refused(`That query gives more than ${String(MOST_ROWS)} rows. Aggregate it first.`)
      return rows.map((row) => Object.fromEntries(columns.map((column, i) => [column, row[i]])))
    }
    const png = await render(title ? { ...spec, title } : spec, rowsFor)
    const dir = join((await alexia.host()).paths.ownDir, 'charts')
    await mkdir(dir, { recursive: true })
    const path = join(dir, `chart-${randomUUID()}.png`)
    await writeFile(path, png)
    return {
      content: [{ type: 'text', text: 'Drew the chart.' }, alexia.file(path, { mime: 'image/png', name: 'chart.png' })],
    }
  },
)

tool('data_tables', 'List the loaded tables with their columns.', {}, [], { readOnlyHint: true }, async () => {
  const db = await database()
  const tables = []
  for (const name of await db.tables()) tables.push(await db.describe(name))
  return said(tables.length ? JSON.stringify(tables) : 'Nothing is loaded.', { tables })
})

tool(
  'data_drop',
  'Forget a loaded table. The file it came from is not touched.',
  { table: { type: 'string' } },
  ['table'],
  { readOnlyHint: false },
  async ({ table }) => {
    await (await database()).drop(table)
    return said(`Dropped ${table}.`, { table })
  },
)

await alexia.start()
log.info(`${alexia.manifest.name} is ready`)
