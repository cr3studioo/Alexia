// SPDX-License-Identifier: AGPL-3.0-only
import {
  AlignmentType,
  Document,
  ExternalHyperlink,
  HeadingLevel,
  ImageRun,
  LevelFormat,
  Packer,
  PageBreak,
  Paragraph,
  ShadingType,
  Table,
  TableCell,
  TableOfContents,
  TableRow,
  TextRun,
  WidthType,
} from 'docx'
import { open, readFile, realpath, stat, unlink } from 'node:fs/promises'
import { isAbsolute, join, relative, sep } from 'node:path'
import { fileURLToPath } from 'node:url'
import { clean } from './markdown.js'

/** The Word writer, plus the two file jobs every format shares: reading pictures, writing out. */

const MOST_IMAGE = 20 * 1024 * 1024
/** The text width of an A4 page with the default margins, in pixels at 96 dpi. */
const WIDEST = 600
const TALLEST = 800

// ---- files ------------------------------------------------------------------------------

const fold = (path) => (process.platform === 'win32' ? path.toLowerCase() : path)

function inside(path, root) {
  const rel = relative(fold(root), fold(path))
  return rel !== '..' && !rel.startsWith(`..${sep}`) && !isAbsolute(rel)
}

/** Type and size of a PNG or JPEG, from its own header. `undefined` for anything else. */
function measure(data) {
  if (data.length >= 24 && data.readUInt32BE(0) === 0x89504e47) {
    const width = data.readUInt32BE(16)
    const height = data.readUInt32BE(20)
    return width && height ? { type: 'png', width, height } : undefined
  }
  if (data[0] !== 0xff || data[1] !== 0xd8) return undefined
  for (let at = 2; at + 9 < data.length && data[at] === 0xff; ) {
    const marker = data[at + 1]
    if (marker === 0xff) {
      at += 1
      continue
    }
    // The start-of-frame markers, less the three in that range that are something else.
    if (marker >= 0xc0 && marker <= 0xcf && ![0xc4, 0xc8, 0xcc].includes(marker)) {
      const height = data.readUInt16BE(at + 5)
      const width = data.readUInt16BE(at + 7)
      return width && height ? { type: 'jpg', width, height } : undefined
    }
    at += 2 + data.readUInt16BE(at + 2)
  }
  return undefined
}

/**
 * The pictures the blocks name, keyed by the path as written. Only a PNG or JPEG whose real
 * path (links followed) is inside one of the roots is read; any other is absent, and shows as
 * its alt text.
 */
export async function loadImages(blocks, roots) {
  const opened = []
  for (const root of roots ?? []) {
    try {
      const uri = typeof root === 'string' ? root : root.uri
      opened.push(await realpath(uri.startsWith('file:') ? fileURLToPath(uri) : uri))
    } catch {
      // A folder that is gone holds no picture.
    }
  }
  const images = new Map()
  for (const block of blocks) {
    if (block.type !== 'image' || images.has(block.path)) continue
    try {
      const path = block.path.startsWith('file:') ? fileURLToPath(block.path) : block.path
      // Markdown may percent-encode a space; the path as written is tried first.
      const tries = isAbsolute(path) ? [path, decodeURI(path)] : [decodeURI(path)]
      if (!isAbsolute(tries[0])) continue
      const real = await realpath(tries[0]).catch(() => realpath(tries.at(-1)))
      if (!opened.some((root) => inside(real, root))) continue
      const found = await stat(real)
      if (!found.isFile() || found.size > MOST_IMAGE) continue
      const data = await readFile(real)
      const size = measure(data)
      if (size !== undefined) images.set(block.path, { data, ...size })
    } catch {
      // Missing or unreadable: the alt text stands in.
    }
  }
  return images
}

/** A file name from a title, safe on Windows and macOS. */
export function stem(title) {
  const safe = clean(title)
    .replace(/[<>:"/\\|?*\t\r\n]+/g, ' ')
    .replace(/\s+/g, ' ')
    .slice(0, 80)
    .replace(/^[. ]+|[. ]+$/g, '')
  if (safe === '') return 'document'
  return /^(con|prn|aux|nul|com\d|lpt\d)(\.|$)/i.test(safe) ? `_${safe}` : safe
}

/** Write `bytes` as `name.ext`, or `name (2).ext` and so on. Never replaces a file. */
export async function writeNew(folder, name, extension, bytes) {
  for (let n = 1; n < 10_000; n += 1) {
    const file = `${name}${n === 1 ? '' : ` (${String(n)})`}.${extension}`
    const path = join(folder, file)
    let handle
    try {
      // `wx` fails when anything is at the path already.
      handle = await open(path, 'wx')
    } catch (error) {
      if (error?.code === 'EEXIST') continue
      throw error
    }
    try {
      await handle.writeFile(bytes)
    } catch (error) {
      await handle.close()
      await unlink(path).catch(() => {})
      throw error
    }
    await handle.close()
    return { path, name: file }
  }
  throw new Error('There are too many files with that name already.')
}

// ---- Word -------------------------------------------------------------------------------

function inline(runs, extra = {}) {
  return runs.flatMap((run) => {
    const made = run.text.split('\n').map(
      (text, at) =>
        new TextRun({
          text,
          ...(at > 0 && { break: 1 }),
          bold: run.bold || extra.bold,
          italics: run.italic || extra.italics,
          ...(run.code && { font: 'Consolas' }),
          ...(run.link && { style: 'Hyperlink' }),
        }),
    )
    return run.link ? [new ExternalHyperlink({ link: run.link, children: made })] : made
  })
}

function picture(block, images) {
  const found = images?.get(block.path)
  if (found === undefined) return new Paragraph({ children: [new TextRun({ text: block.alt, italics: true })] })
  const scale = Math.min(1, WIDEST / found.width, TALLEST / found.height)
  return new Paragraph({
    alignment: AlignmentType.CENTER,
    children: [
      new ImageRun({
        type: found.type,
        data: found.data,
        transformation: { width: Math.round(found.width * scale), height: Math.round(found.height * scale) },
        altText: { name: block.alt || 'picture', title: block.alt, description: block.alt },
      }),
    ],
  })
}

function table(block, fill) {
  const row = (cells, header) =>
    new TableRow({
      tableHeader: header,
      children: cells.map(
        (cell) =>
          new TableCell({
            ...(header && { shading: { type: ShadingType.CLEAR, color: 'auto', fill } }),
            children: [new Paragraph({ children: inline(cell, header ? { bold: true } : {}) })],
          }),
      ),
    })
  return new Table({
    width: { size: 100, type: WidthType.PERCENTAGE },
    rows: [row(block.header, true), ...block.rows.map((cells) => row(cells, false))],
  })
}

/** `Block[]` to the bytes of a .docx: title page, table of contents, then the body. */
export async function toDocx(blocks, { title, font = 'Calibri', accent = '#5B5BD6', images } = {}) {
  const colour = accent.replace('#', '')
  // Header cells take a pale tint of the accent, so black text stays readable.
  const tint = colour
    .match(/../g)
    .map((hex) => Math.round(parseInt(hex, 16) * 0.2 + 204).toString(16))
    .join('')
  const levels = (format, text) =>
    [0, 1].map((level) => ({
      level,
      format,
      text: text(level),
      alignment: AlignmentType.LEFT,
      style: { paragraph: { indent: { left: 720 * (level + 1), hanging: 360 } } },
    }))

  let lists = 0
  const body = []
  for (const block of blocks) {
    if (block.type === 'heading') {
      body.push(new Paragraph({ heading: HeadingLevel[`HEADING_${String(block.level)}`], children: inline(block.runs) }))
    } else if (block.type === 'paragraph') {
      body.push(new Paragraph({ children: inline(block.runs) }))
    } else if (block.type === 'list') {
      // One instance per list, so each numbered list starts again at 1.
      lists += 1
      for (const item of block.items) {
        body.push(
          new Paragraph({
            numbering: { reference: item.ordered ? 'numbers' : 'bullets', level: item.level, instance: lists },
            children: inline(item.runs),
          }),
        )
      }
    } else if (block.type === 'table') {
      body.push(table(block, tint), new Paragraph({}))
    } else if (block.type === 'quote') {
      body.push(new Paragraph({ indent: { left: 720 }, children: inline(block.runs, { italics: true }) }))
    } else if (block.type === 'code') {
      for (const line of block.text.split('\n')) {
        body.push(new Paragraph({ indent: { left: 360 }, children: [new TextRun({ text: line, font: 'Consolas' })] }))
      }
    } else if (block.type === 'image') {
      body.push(picture(block, images))
    }
  }

  const heading = (size) => ({
    run: { size, bold: true, color: colour, font },
    paragraph: { spacing: { before: 240, after: 120 } },
  })
  const document = new Document({
    title: clean(title),
    features: { updateFields: true },
    styles: {
      default: {
        document: { run: { font, size: 22 }, paragraph: { spacing: { after: 120 } } },
        title: heading(56),
        heading1: heading(32),
        heading2: heading(28),
        heading3: heading(24),
      },
    },
    numbering: {
      config: [
        { reference: 'bullets', levels: levels(LevelFormat.BULLET, (level) => (level === 0 ? '•' : '◦')) },
        { reference: 'numbers', levels: levels(LevelFormat.DECIMAL, (level) => `%${String(level + 1)}.`) },
      ],
    },
    sections: [
      {
        children: [
          new Paragraph({
            heading: HeadingLevel.TITLE,
            alignment: AlignmentType.CENTER,
            children: [new TextRun(clean(title))],
          }),
          new Paragraph({ children: [new PageBreak()] }),
          new TableOfContents('Contents', { hyperlink: true, headingStyleRange: '1-3' }),
          new Paragraph({ children: [new PageBreak()] }),
          ...body,
        ],
      },
    ],
  })
  return Packer.toBuffer(document)
}
