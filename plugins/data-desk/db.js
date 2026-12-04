// SPDX-License-Identifier: AGPL-3.0-only
import { realpath, stat } from 'node:fs/promises'
import { basename, extname, isAbsolute, relative, sep } from 'node:path'
import { fileURLToPath } from 'node:url'

/**
 * The tables, in an in-memory DuckDB that can never touch a file or the network.
 *
 * DuckDB's `enable_external_access` belongs to the instance, not the connection: once it is off
 * nothing in that instance can load again. So there are two. The query instance is created with it
 * off and locked, and is the only one that ever sees the model's SQL. Each load reads the file in a
 * throwaway instance, copies the rows across and closes it.
 */

/** A refusal whose message is meant to be read by the person. */
export class Refused extends Error {}

export const MOST_ROWS = 500
export const TIMEOUT_MS = 20_000

const OFFLINE = { autoinstall_known_extensions: 'false', autoload_known_extensions: 'false' }
const READERS = {
  '.csv': 'read_csv_auto',
  '.tsv': 'read_csv_auto',
  '.json': 'read_json_auto',
  '.parquet': 'read_parquet',
  '.xlsx': 'read_xlsx',
}
const NAME = /^[a-z_][a-z0-9_]{0,40}$/

const ident = (s) => `"${String(s).replaceAll('"', '""')}"`
const literal = (s) => `'${String(s).replaceAll("'", "''")}'`

/** The SQL to run, or an Error saying why not. Defence in depth: the locked instance is the wall. */
export function safeSql(sql) {
  const one = String(sql ?? '').trim().replace(/;$/, '').trim()
  if (one.includes(';')) return new Refused('One statement at a time.')
  if (!/^(select|with|describe|summarize|pivot)\b/i.test(one)) {
    return new Refused('Only SELECT, WITH, DESCRIBE, SUMMARIZE or PIVOT are run. The data is read-only.')
  }
  return one
}

/** The real path of a file inside one of the roots (links resolved), or a refusal. */
async function within(path, roots) {
  const outside = 'That file is not there, or it is outside the folders you opened.'
  if (typeof path !== 'string' || !isAbsolute(path)) throw new Refused('Give the full path of the file.')
  const real = await realpath(path).catch(() => {
    throw new Refused(outside)
  })
  const fold = (p) => (process.platform === 'win32' ? p.toLowerCase() : p)
  for (const root of roots ?? []) {
    const raw = typeof root === 'string' ? root : root?.uri
    if (!raw) continue
    let opened
    try {
      opened = await realpath(raw.startsWith('file:') ? fileURLToPath(raw) : raw)
    } catch {
      continue
    }
    const rel = relative(fold(opened), fold(real))
    if (rel !== '..' && !rel.startsWith(`..${sep}`) && !isAbsolute(rel)) return real
  }
  throw new Refused(outside)
}

function tableName(name, path) {
  if (name !== undefined && name !== '') {
    if (!NAME.test(name)) {
      throw new Refused('A table name is lower-case letters, digits and _, not starting with a digit, at most 41.')
    }
    return name
  }
  const stem = basename(path, extname(path)).toLowerCase().replace(/[^a-z0-9_]+/g, '_')
  return (/^[a-z_]/.test(stem) ? stem : `_${stem}`).slice(0, 41)
}

/** 64-bit and decimal values arrive as strings; give back numbers where that loses nothing. */
function plain(value, type) {
  if (typeof value !== 'string' || !/^(U?BIGINT|U?HUGEINT|DECIMAL)[^[]*$/.test(type)) return value
  const number = Number(value)
  return Number.isInteger(number) && !Number.isSafeInteger(number) ? value : number
}

export async function open() {
  const { DuckDBInstance } = await import('@duckdb/node-api')
  const instance = await DuckDBInstance.create(':memory:', {
    ...OFFLINE,
    enable_external_access: 'false',
    lock_configuration: 'true',
  })
  let loading = Promise.resolve()

  async function using(work) {
    const connection = await instance.connect()
    try {
      return await work(connection)
    } finally {
      connection.closeSync()
    }
  }

  const rowsOf = async (connection, sql) => (await connection.runAndReadAll(sql)).getRowsJson()

  async function tables() {
    return using(async (c) =>
      (await rowsOf(c, 'SELECT table_name FROM duckdb_tables() ORDER BY table_name')).map(([name]) => name),
    )
  }

  async function mustHave(table) {
    if (!(await tables()).includes(table)) throw new Refused(`There is no table called ${String(table)}.`)
  }

  /** Row count and, per column, type, empty values, distinct values and range. */
  async function describe(table) {
    await mustHave(table)
    return using(async (c) => {
      const [[count]] = await rowsOf(c, `SELECT count(*) FROM ${ident(table)}`)
      const columns = []
      // shortcut: one query per column; combine them if very wide files make loading slow.
      for (const [name, type] of await rowsOf(c, `DESCRIBE ${ident(table)}`)) {
        const col = ident(name)
        const flat = !/\[|^(STRUCT|MAP|UNION|BLOB|JSON)/.test(type)
        const [[nulls, distinct, min, max]] = await rowsOf(
          c,
          `SELECT count(*) - count(${col}), count(DISTINCT ${col})${flat ? `, min(${col}), max(${col})` : ''} FROM ${ident(table)}`,
        )
        const short = (v) => (typeof v === 'string' ? plain(v.slice(0, 80), type) : v)
        columns.push({
          name,
          type,
          nulls: Number(nulls),
          distinct: Number(distinct),
          ...(min !== undefined && min !== null && { min: short(min), max: short(max) }),
        })
      }
      return { table, rows: Number(count), columns }
    })
  }

  async function copy(path, { roots, name, sheet } = {}) {
    const real = await within(path, roots)
    const kind = extname(real).toLowerCase()
    const reader = READERS[kind]
    if (!reader) throw new Refused('I can load .csv, .tsv, .json, .parquet and .xlsx files.')
    // DuckDB reads these as a pattern, which could match files other than the one checked.
    if (/[*?[\]{}]/.test(real)) throw new Refused('The path holds one of * ? [ ] { }. Rename the file or folder first.')
    if (!(await stat(real)).isFile()) throw new Refused('That is not a file.')
    const table = tableName(name, real)

    const source = await DuckDBInstance.create(':memory:', OFFLINE)
    try {
      const from = await source.connect()
      if (kind === '.xlsx') {
        await from.run('LOAD excel').catch(() => {
          throw new Refused('Excel files cannot be read here without a download. Save it as CSV first.')
        })
      }
      const options =
        kind === '.tsv' ? ", delim = '\t'"
        : kind === '.xlsx' && sheet ? `, sheet = ${literal(sheet)}`
        : ''
      await from.run(`CREATE TABLE loaded AS SELECT * FROM ${reader}(${literal(real)}${options})`)
      const columns = (await rowsOf(from, 'DESCRIBE loaded')).map(([column, type]) => `${ident(column)} ${type}`)
      // A failure before COMMIT rolls back when the connection closes, keeping the old table.
      await using(async (to) => {
        await to.run('BEGIN TRANSACTION')
        await to.run(`CREATE OR REPLACE TABLE ${ident(table)} (${columns.join(', ')})`)
        const appender = await to.createAppender(table)
        const result = await from.stream('SELECT * FROM loaded')
        for (;;) {
          const chunk = await result.fetchChunk()
          if (!chunk || chunk.rowCount === 0) break
          appender.appendDataChunk(chunk)
        }
        appender.closeSync()
        await to.run('COMMIT')
      })
    } finally {
      source.closeSync()
    }
    return describe(table)
  }

  return {
    /** One load at a time, so two of the same name cannot collide. */
    load(path, options) {
      const next = loading.then(() => copy(path, options))
      loading = next.catch(() => {})
      return next
    },

    async query(sql, limit = 100, ms = TIMEOUT_MS) {
      const safe = safeSql(sql)
      if (safe instanceof Error) throw safe
      const most = Math.min(MOST_ROWS, Math.max(1, Math.trunc(Number(limit)) || 100))
      return using(async (c) => {
        // `WITH ... DELETE` passes the word check; a read-only transaction does not let it write.
        await c.run('BEGIN TRANSACTION READ ONLY')
        let late = false
        const timer = setTimeout(() => {
          late = true
          c.interrupt()
        }, ms)
        try {
          const reader = await c.streamAndReadUntil(safe, most + 1)
          const types = reader.columnTypes().map(String)
          const columns = reader.deduplicatedColumnNames()
          const all = reader.getRowsJson()
          reader.closeSync()
          const rows = all.slice(0, most).map((row) => row.map((value, i) => plain(value, types[i])))
          return { columns, rows, truncated: all.length > most }
        } catch (error) {
          if (late) throw new Refused(`That query took longer than ${String(ms / 1000)} s and was stopped.`)
          throw error
        } finally {
          clearTimeout(timer)
        }
      })
    },

    describe,
    tables,

    async drop(table) {
      await mustHave(table)
      await using((c) => c.run(`DROP TABLE ${ident(table)}`))
    },

    close: () => instance.closeSync(),
  }
}
