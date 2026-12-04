// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from 'vitest'
import { NO_LOADER, render } from '../chart.js'
import { safeSql } from '../db.js'

const bar = (data) => ({
  data,
  mark: 'bar',
  encoding: { x: { field: 'region', type: 'nominal' }, y: { field: 'units', type: 'quantitative' } },
})
const rows = [
  { region: 'North', units: 32 },
  { region: 'South', units: 11 },
]
const none = async () => {
  throw new Error('no SQL expected')
}

describe('data desk charts', () => {
  it('bar_chart_png_rendered', async () => {
    const png = await render(bar({ values: rows }), none)
    expect([...png.subarray(0, 8)]).toEqual([137, 80, 78, 71, 13, 10, 26, 10])
    expect(png.readUInt32BE(16)).toBe(1200)
  }, 60_000)

  it('url_data_refused', async () => {
    await expect(render(bar({ url: 'https://example.com/a.csv' }), none)).rejects.toThrow(/cannot load/)
    await expect(render({ layer: [bar({ url: 'file:///etc/hosts' })] }, none)).rejects.toThrow(/cannot load/)
    await expect(render({ ...bar({ values: rows }), mark: { type: 'image' } }, none)).rejects.toThrow(/Image marks/)
    await expect(NO_LOADER.load('a.csv')).rejects.toThrow(/cannot load/)
  }, 60_000)

  it('sql_data_goes_through_safe_sql', async () => {
    const asked = []
    const rowsFor = async (sql) => {
      const safe = safeSql(sql)
      if (safe instanceof Error) throw safe
      asked.push(safe)
      return rows
    }
    await render(bar({ sql: 'SELECT region, units FROM sales;' }), rowsFor)
    expect(asked).toEqual(['SELECT region, units FROM sales'])
    await expect(render(bar({ sql: 'DROP TABLE sales' }), rowsFor)).rejects.toThrow(/read-only/)
  }, 60_000)
})
