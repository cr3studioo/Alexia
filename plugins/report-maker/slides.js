// SPDX-License-Identifier: AGPL-3.0-only
import PptxGenJS from 'pptxgenjs'
import { clean, plain } from './markdown.js'

/** The PowerPoint writer: a title slide, then one slide for each `Slide`. Inches, 13.33 x 7.5. */

const BOX = { x: 0.6, y: 1.6, w: 12.13, h: 5.4 }

function bulletText(bullets) {
  return bullets.flatMap(({ runs, level, ordered }, at) => {
    const list = runs.length > 0 ? runs : [{ text: '' }]
    return list.map((run, i) => ({
      text: run.text,
      options: {
        // The bullet opens the paragraph and `breakLine` closes it; the runs between share it.
        ...(i === 0 && { bullet: ordered ? { type: 'number' } : true, indentLevel: level }),
        ...(i === list.length - 1 && at < bullets.length - 1 && { breakLine: true }),
        bold: run.bold === true,
        italic: run.italic === true,
        ...(run.code && { fontFace: 'Consolas' }),
        ...(run.link && { hyperlink: { url: run.link } }),
      },
    }))
  })
}

/** `Slide[]` to the bytes of a .pptx. */
export async function toPptx(slides, { title, font = 'Calibri', accent = '#5B5BD6', images } = {}) {
  const colour = accent.replace('#', '')
  const deck = new PptxGenJS()
  deck.layout = 'LAYOUT_WIDE'
  deck.title = clean(title)
  deck.theme = { headFontFace: font, bodyFontFace: font }

  const bar = (slide, h) =>
    slide.addShape(deck.ShapeType.rect, { x: 0, y: 0, w: '100%', h, fill: { color: colour } })

  const first = deck.addSlide()
  bar(first, 0.25)
  first.addText(clean(title), {
    x: 0.8, y: 2.4, w: 11.73, h: 2, fontSize: 40, bold: true, align: 'center', fontFace: font, fit: 'shrink',
  })

  // A deck often opens with `# <its title>`, which the title slide already says.
  const [head] = slides
  const repeats =
    head !== undefined && head.title === title && head.bullets.length === 0 && !head.image && !head.table && !head.notes

  for (const one of repeats ? slides.slice(1) : slides) {
    const slide = deck.addSlide()
    bar(slide, 0.12)
    if (one.title) {
      slide.addText(one.title, {
        x: 0.6, y: 0.4, w: 12.13, h: 0.9, fontSize: 28, bold: true, color: colour, fontFace: font, fit: 'shrink',
      })
    }
    if (one.bullets.length > 0) {
      slide.addText(bulletText(one.bullets), { ...BOX, fontSize: 20, valign: 'top', fontFace: font, fit: 'shrink' })
    } else if (one.image) {
      const found = images?.get(one.image.path)
      if (found === undefined) {
        slide.addText(one.image.alt || ' ', { ...BOX, fontSize: 20, italic: true, align: 'center', fontFace: font })
      } else {
        const scale = Math.min(BOX.w / found.width, BOX.h / found.height)
        const w = found.width * scale
        const h = found.height * scale
        slide.addImage({
          data: `image/${found.type === 'jpg' ? 'jpeg' : 'png'};base64,${found.data.toString('base64')}`,
          x: BOX.x + (BOX.w - w) / 2,
          y: BOX.y + (BOX.h - h) / 2,
          w,
          h,
          altText: one.image.alt,
        })
      }
    } else if (one.table) {
      const rows = [one.table.header, ...one.table.rows].map((cells, at) =>
        cells.map((cell) => ({ text: plain(cell), options: { bold: at === 0 } })),
      )
      slide.addTable(rows, {
        x: BOX.x, y: BOX.y, w: BOX.w, fontSize: 14, fontFace: font, border: { pt: 1, color: colour },
      })
    }
    if (one.notes) slide.addNotes(one.notes)
  }
  return deck.write({ outputType: 'nodebuffer' })
}
