// SPDX-License-Identifier: AGPL-3.0-only
import PDFDocument from 'pdfkit'
import { existsSync } from 'node:fs'
import { join } from 'node:path'
import { clean, plain } from './markdown.js'

/** The PDF writer: `pdfkit` only, no browser and no converter. */

/**
 * The built-in Helvetica cannot draw Czech (or most non-Western) letters, so a system font is
 * embedded when there is one: [regular, bold, italic, bold italic].
 */
const SYSTEM = [
  ['', 'b', 'i', 'z'].map((face) => join(process.env.SystemRoot ?? 'missing', 'Fonts', `calibri${face}.ttf`)),
  ['', ' Bold', ' Italic', ' Bold Italic'].map((face) => `/System/Library/Fonts/Supplemental/Arial${face}.ttf`),
]
const BUILT_IN = ['Helvetica', 'Helvetica-Bold', 'Helvetica-Oblique', 'Helvetica-BoldOblique']

function faces() {
  const found = SYSTEM.find(([regular]) => existsSync(regular))
  if (found === undefined) return { text: BUILT_IN, mono: 'Courier' }
  const text = found.map((path) => (existsSync(path) ? path : found[0]))
  // Courier has the same gap as Helvetica, so code uses the embedded font too.
  return { text, mono: text[0] }
}

/** `Block[]` to the bytes of a PDF. */
export function toPdf(blocks, { title, accent = '#5B5BD6', images } = {}) {
  const doc = new PDFDocument({ size: 'A4', margin: 56, info: { Title: clean(title) } })
  const chunks = []
  const done = new Promise((resolve, reject) => {
    doc.on('data', (chunk) => chunks.push(chunk))
    doc.on('end', () => resolve(Buffer.concat(chunks)))
    doc.on('error', reject)
  })
  const { text: face, mono } = faces()
  const left = doc.page.margins.left
  const top = doc.page.margins.top
  const width = doc.page.width - left - doc.page.margins.right
  const bottom = () => doc.page.height - doc.page.margins.bottom
  const font = (run) => (run.code ? mono : face[(run.bold ? 1 : 0) + (run.italic ? 2 : 0)])

  /** Runs on one flowing line, starting `indent` points in. */
  const write = (runs, { size = 11, indent = 0, colour = 'black', ...style } = {}) => {
    const list = runs.filter((run) => run.text !== '')
    doc.x = left + indent
    list.forEach((run, at) => {
      doc
        .font(font({ ...style, ...run }))
        .fontSize(size)
        .fillColor(run.link ? '#1155cc' : colour)
        .text(run.text, {
          width: width - indent,
          continued: at < list.length - 1,
          // Options carry over between continued runs, so the absent ones are said too.
          link: run.link ?? null,
          underline: run.link !== undefined,
        })
    })
    doc.x = left
  }

  const table = ({ header, rows }) => {
    const cell = width / header.length
    const pad = 4
    const use = (bold) => doc.font(face[bold ? 1 : 0]).fontSize(10)
    const measure = (cells, bold) => {
      use(bold)
      const tallest = Math.max(...cells.map((one) => doc.heightOfString(plain(one) || ' ', { width: cell - 2 * pad })))
      // shortcut: a cell taller than a page is cut with an ellipsis; split rows if that matters.
      return Math.min(tallest + 2 * pad, bottom() - top)
    }
    const draw = (cells, bold, height) => {
      const y = doc.y
      cells.forEach((one, at) => {
        const x = left + at * cell
        doc.rect(x, y, cell, height).lineWidth(0.5).strokeColor('#888888').stroke()
        use(bold)
          .fillColor('black')
          .text(plain(one), x + pad, y + pad, { width: cell - 2 * pad, height: height - 2 * pad + 1, ellipsis: true })
      })
      doc.x = left
      doc.y = y + height
    }
    const head = measure(header, true)
    if (doc.y + head > bottom()) doc.addPage()
    draw(header, true, head)
    for (const row of rows) {
      const height = measure(row, false)
      if (doc.y + height > bottom()) {
        doc.addPage()
        if (head + height <= bottom() - top) draw(header, true, head)
      }
      draw(row, false, height)
    }
    doc.moveDown(0.8)
  }

  /** `false` when there is no picture to draw, so the alt text should stand in. */
  const picture = (found) => {
    if (found === undefined) return false
    const scale = Math.min(0.75, width / found.width, (bottom() - top) / found.height)
    const w = found.width * scale
    const h = found.height * scale
    if (doc.y + h > bottom()) doc.addPage()
    const y = doc.y
    try {
      doc.image(found.data, left + (width - w) / 2, y, { width: w, height: h })
    } catch {
      // A damaged picture pdfkit cannot decode.
      return false
    }
    doc.x = left
    doc.y = y + h
    return true
  }

  write([{ text: clean(title) }], { size: 22, bold: true, colour: accent })
  doc.moveDown()

  for (const block of blocks) {
    if (block.type === 'heading') {
      // Keep a heading off the very foot of a page.
      if (doc.y + 70 > bottom()) doc.addPage()
      doc.moveDown(0.4)
      write(block.runs, { size: [18, 15, 12][block.level - 1], bold: true, colour: accent })
      doc.moveDown(0.3)
      continue
    }
    if (block.type === 'paragraph') write(block.runs)
    else if (block.type === 'quote') write(block.runs, { indent: 24, italic: true })
    else if (block.type === 'list') {
      const counts = [0, 0]
      for (const item of block.items) {
        counts[item.level] += 1
        if (item.level === 0) counts[1] = 0
        const mark = item.ordered ? `${String(counts[item.level])}. ` : '• '
        write([{ text: mark }, ...item.runs], { indent: 14 + item.level * 18 })
      }
    } else if (block.type === 'code') write([{ text: block.text, code: true }], { size: 9, indent: 14 })
    else if (block.type === 'table') {
      table(block)
      continue
    } else if (block.type === 'image' && !picture(images?.get(block.path))) {
      write([{ text: block.alt }], { italic: true })
    }
    doc.moveDown(0.6)
  }
  doc.end()
  return done
}
