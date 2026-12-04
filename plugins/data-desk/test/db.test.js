// SPDX-License-Identifier: AGPL-3.0-only
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { afterAll, beforeAll, describe, expect, it } from 'vitest'
import { open, safeSql } from '../db.js'

const dir = mkdtempSync(join(tmpdir(), 'data-desk-'))
const inside = join(dir, 'open')
const roots = [{ uri: pathToFileURL(inside).href }]
let db
let loaded

beforeAll(async () => {
  mkdirSync(inside)
  copyFileSync(join(import.meta.dirname, 'fixtures', 'sales.csv'), join(inside, 'sales.csv'))
  writeFileSync(join(dir, 'other.csv'), 'a\n1\n')
  db = await open()
  loaded = await db.load(join(inside, 'sales.csv'), { roots })
}, 60_000)

afterAll(() => {
  db?.close()
  rmSync(dir, { recursive: true, force: true })
})

describe('data desk database', () => {
  it('csv_loaded_with_column_stats', () => {
    expect(loaded).toMatchObject({ table: 'sales', rows: 6 })
    expect(loaded.columns.find((c) => c.name === 'units')).toMatchObject({ nulls: 1, distinct: 5, min: 4, max: 15 })
    expect(loaded.columns.find((c) => c.name === 'region')).toMatchObject({ type: 'VARCHAR', distinct: 2 })
  })

  it('select_runs', async () => {
    const out = await db.query('SELECT region, sum(units) AS units FROM sales GROUP BY region ORDER BY region;')
    expect(out).toEqual({ columns: ['region', 'units'], rows: [['North', 32], ['South', 11]], truncated: false })
    expect((await db.query('SELECT * FROM sales', 2)).truncated).toBe(true)
    for (const sql of ['DESCRIBE sales', 'SUMMARIZE sales', 'PIVOT sales ON region USING sum(units) GROUP BY product']) {
      expect((await db.query(sql)).rows.length).toBeGreaterThan(0)
    }
  })

  it('write_statements_refused', async () => {
    for (const sql of [
      'INSERT INTO sales SELECT * FROM sales',
      "COPY sales TO 'out.csv'",
      "ATTACH 'other.db'",
      'CREATE TABLE x (a INT)',
      'PRAGMA database_list',
      'SELECT 1; DROP TABLE sales',
    ]) {
      expect(safeSql(sql)).toBeInstanceOf(Error)
      await expect(db.query(sql)).rejects.toThrow()
    }
    await expect(db.query('WITH a AS (SELECT 1) DELETE FROM sales')).rejects.toThrow(/read-only/)
    expect((await db.query('SELECT count(*) FROM sales')).rows).toEqual([[6]])
  })

  it('external_access_off_after_load', async () => {
    const other = join(dir, 'other.csv').replaceAll("'", "''")
    await expect(db.query(`SELECT * FROM read_csv('${other}')`)).rejects.toThrow(/disabled/i)
  })

  it('path_outside_roots_refused', async () => {
    await expect(db.load(join(dir, 'other.csv'), { roots })).rejects.toThrow(/outside the folders/)
    await expect(db.load(join(inside, '..', 'other.csv'), { roots })).rejects.toThrow(/outside the folders/)
    expect(await db.tables()).toEqual(['sales'])
  })

  it('long_query_interrupted', async () => {
    const slow = 'SELECT count(*) FROM range(10000000) a, range(10000000) b WHERE a.range + b.range = -1'
    await expect(db.query(slow, 5, 500)).rejects.toThrow(/was stopped/)
    expect((await db.query('SELECT 1')).rows).toEqual([[1]])
  }, 60_000)
})
