// SPDX-License-Identifier: AGPL-3.0-only
import { Refused } from './db.js'

/**
 * A Vega-Lite spec to a PNG, with nothing fetched: no address in the spec is accepted, the Vega
 * loader refuses every URL, and an SVG holding an image reference is never rasterised.
 */

export const WIDTH = 1200
const MOST_HEIGHT = 6000

const refuseUrl = async () => {
  throw new Refused('A chart cannot load anything from an address or a file.')
}
export const NO_LOADER = { load: refuseUrl, sanitize: refuseUrl, http: refuseUrl, file: refuseUrl }

/** A copy of the spec with `data: {sql}` filled in; addresses and image marks are refused. */
async function prepare(node, rowsFor, key) {
  if (Array.isArray(node)) return Promise.all(node.map((child) => prepare(child, rowsFor)))
  if (node === null || typeof node !== 'object') {
    if (node === 'image' && (key === 'mark' || key === 'type')) throw new Refused('Image marks are not drawn.')
    return node
  }
  if ('url' in node || 'href' in node) await refuseUrl()
  if (key === 'data' && typeof node.sql === 'string') {
    const { sql, ...rest } = node
    return { ...rest, values: await rowsFor(sql) }
  }
  const out = {}
  for (const [name, child] of Object.entries(node)) {
    // Inline rows are data, whatever their columns are called.
    out[name] = name === 'values' || name === 'datasets' ? child : await prepare(child, rowsFor, name)
  }
  return out
}

/** `rowsFor(sql)` answers with an array of row objects. */
export async function render(spec, rowsFor) {
  if (spec === null || typeof spec !== 'object' || Array.isArray(spec)) {
    throw new Refused('Give a Vega-Lite spec as an object.')
  }
  const ready = await prepare(spec, rowsFor)
  const [{ compile }, vega, { Resvg }] = await Promise.all([
    import('vega-lite'),
    import('vega'),
    import('@resvg/resvg-js'),
  ])
  const view = new vega.View(vega.parse(compile(ready).spec), { renderer: 'none', loader: NO_LOADER })
  let svg
  try {
    svg = await view.toSVG()
  } finally {
    view.finalize()
  }
  // The rasteriser would read a local file named by an <image>.
  if (/<(image|feImage)\b/i.test(svg)) throw new Refused('Image marks are not drawn.')
  const [, w, h] = /<svg[^>]*?\swidth="([\d.]+)"[^>]*?\sheight="([\d.]+)"/.exec(svg) ?? []
  if (!(Number(w) > 0) || !((Number(h) * WIDTH) / Number(w) <= MOST_HEIGHT)) {
    throw new Refused('That chart is empty or far taller than it is wide. Aggregate the data or set width and height.')
  }
  const image = new Resvg(svg, { fitTo: { mode: 'width', value: WIDTH }, background: 'white' })
  return image.render().asPng()
}
