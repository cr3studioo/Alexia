// SPDX-License-Identifier: AGPL-3.0-only
/**
 * One `test` for both runners: `node --test plugins/photo-finder/test` (the task's gate) and
 * `pnpm test`, whose vitest project also picks these files up. Assertions are `node:assert`, which
 * both runners accept.
 */
export const { test } = process.env.VITEST ? await import('vitest') : await import('node:test')
export { default as assert } from 'node:assert/strict'

/** The plugin's storage in memory: equality, lt/lte/gt/gte/in, order, limit, count, and `{ all: true }` on delete. */
export function memoryStorage() {
  const tables = { photos: [] }
  let rowid = 0
  const rowsOf = (name) => {
    if (!tables[name]) throw new Error(`${name} is not one of this plugin's tables.`)
    return tables[name]
  }
  const hit = (value, wanted) => {
    if (typeof wanted !== 'object' || wanted === null) return value === wanted
    if ('lt' in wanted) return value < wanted.lt
    if ('lte' in wanted) return value <= wanted.lte
    if ('gt' in wanted) return value > wanted.gt
    if ('gte' in wanted) return value >= wanted.gte
    if ('in' in wanted) return wanted.in.includes(value)
    throw new Error('unsupported operator')
  }
  const matches = (where = {}) => (row) => Object.entries(where).every(([column, wanted]) => hit(row[column], wanted))
  return {
    tables,
    async insert(name, row) {
      rowid += 1
      rowsOf(name).push({ ...structuredClone(row), rowid })
      return rowid
    },
    async select(name, { where, order = [], limit } = {}) {
      const found = rowsOf(name).filter(matches(where))
      for (const [column, dir] of [...order].reverse()) {
        found.sort((a, b) => (a[column] < b[column] ? -1 : a[column] > b[column] ? 1 : 0) * (dir === 'desc' ? -1 : 1))
      }
      return structuredClone(found.slice(0, limit ?? found.length))
    },
    async update(name, set, where) {
      const found = rowsOf(name).filter(matches(where))
      for (const row of found) Object.assign(row, structuredClone(set))
      return found.length
    },
    async delete(name, where) {
      const gone = new Set(where.all ? rowsOf(name) : rowsOf(name).filter(matches(where)))
      tables[name] = tables[name].filter((row) => !gone.has(row))
      return gone.size
    },
    async count(name, where) {
      return rowsOf(name).filter(matches(where)).length
    },
  }
}
