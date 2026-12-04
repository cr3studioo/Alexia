// SPDX-License-Identifier: AGPL-3.0-only
import { marked } from 'marked'

/** Markdown to a small block model that the Word, PowerPoint and PDF writers share. Pure. */

const MOST_BULLETS = 6
const MOST_ROWS = 10

const NAMED = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'", nbsp: ' ' }

/** Characters no XML file can hold, which would make Word refuse the whole document. */
export const clean = (text) =>
  // eslint-disable-next-line no-control-regex
  String(text).toWellFormed().replace(/[\u0000-\u0008\u000b\u000c\u000e-\u001f￾￿]/g, '')

const decode = (text) =>
  text.replace(/&(?:#x([0-9a-f]{1,6})|#([0-9]{1,7})|(amp|lt|gt|quot|apos|nbsp));/gi, (all, hex, digits, name) => {
    if (name !== undefined) return NAMED[name.toLowerCase()]
    const code = hex === undefined ? Number(digits) : parseInt(hex, 16)
    return code <= 0x10ffff ? String.fromCodePoint(code) : all
  })

/** Inline tokens as runs `{text, bold?, italic?, code?, link?}` and image blocks, in order. */
function inline(tokens, style = {}, out = []) {
  for (const token of tokens ?? []) {
    if (token.type === 'strong') inline(token.tokens, { ...style, bold: true }, out)
    else if (token.type === 'em') inline(token.tokens, { ...style, italic: true }, out)
    else if (token.type === 'link') {
      const safe = /^(https?:|mailto:)/i.test(token.href)
      inline(token.tokens, safe ? { ...style, link: token.href } : style, out)
    } else if (token.type === 'image') out.push({ type: 'image', path: token.href, alt: clean(decode(token.text)) })
    else if (token.type === 'codespan') out.push({ ...style, code: true, text: clean(token.text) })
    else if (token.type === 'br') out.push({ ...style, text: '\n' })
    else if (token.tokens) inline(token.tokens, style, out)
    else {
      // A single newline inside a paragraph is a space.
      const text = clean(decode(token.text ?? token.raw ?? '')).replace(/\n/g, ' ')
      if (text !== '') out.push({ ...style, text })
    }
  }
  return out
}

/** Runs only: where a picture cannot go (a heading, a list, a table), its alt text does. */
const runs = (tokens) => inline(tokens).map((one) => (one.type === 'image' ? { text: one.alt } : one))

export const plain = (list) => list.map((run) => run.text).join('')

function listItems(list, level, items) {
  for (const item of list.items) {
    let own = []
    const flush = () => {
      if (own.length > 0) items.push({ level, ordered: list.ordered, runs: own })
      own = []
    }
    for (const token of item.tokens) {
      if (token.type === 'list') {
        flush()
        listItems(token, 1, items)
      } else if (token.type !== 'space' && token.type !== 'checkbox') {
        if (own.length > 0) own.push({ text: ' ' })
        own.push(...runs(token.tokens ?? [token]))
      }
    }
    flush()
  }
  return items
}

function block(token, out) {
  if (token.type === 'space' || token.type === 'hr' || token.type === 'def') return
  if (token.type === 'heading') {
    out.push({ type: 'heading', level: Math.min(token.depth, 3), runs: runs(token.tokens) })
  } else if (token.type === 'list') {
    out.push({ type: 'list', items: listItems(token, 0, []) })
  } else if (token.type === 'table') {
    out.push({
      type: 'table',
      header: token.header.map((cell) => runs(cell.tokens)),
      rows: token.rows.map((row) => row.map((cell) => runs(cell.tokens))),
    })
  } else if (token.type === 'blockquote') {
    const parts = []
    for (const child of token.tokens) {
      if (child.type === 'space') continue
      if (parts.length > 0) parts.push({ text: '\n' })
      // The quote keeps its line breaks, so notes stay on the lines they were written on.
      parts.push(...runs(child.tokens ?? [child]))
    }
    out.push({ type: 'quote', runs: parts })
  } else if (token.type === 'code') {
    out.push({ type: 'code', text: clean(token.text) })
  } else {
    // A paragraph, or anything else as one. Pictures in it become blocks of their own.
    let text = []
    const flush = () => {
      if (plain(text).trim() !== '') out.push({ type: 'paragraph', runs: text })
      text = []
    }
    for (const one of inline(token.tokens ?? [{ type: 'text', text: token.text ?? token.raw }])) {
      if (one.type !== 'image') text.push(one)
      else {
        flush()
        out.push(one)
      }
    }
    flush()
  }
}

/** Markdown to `Block[]`. */
export function parse(markdown) {
  const out = []
  for (const token of marked.lexer(String(markdown))) block(token, out)
  return out
}

/**
 * `Block[]` to `Slide[]`: `{title, bullets, notes, image?, table?}`. A slide holds bullets
 * (at most six), or one picture, or one table; what does not fit continues on the next one.
 */
export function slides(blocks) {
  const out = []
  let slide
  const start = (title) => {
    slide = { title, bullets: [], notes: '' }
    out.push(slide)
  }
  const room = (forBullet) => {
    if (slide === undefined) start('')
    const taken =
      slide.image !== undefined ||
      slide.table !== undefined ||
      (forBullet ? slide.bullets.length >= MOST_BULLETS : slide.bullets.length > 0)
    if (taken) start(slide.title)
    return slide
  }
  const bullet = (list, level = 0, ordered = false) => room(true).bullets.push({ runs: list, level, ordered })

  for (const one of blocks) {
    if (one.type === 'heading' && one.level < 3) start(plain(one.runs))
    else if (one.type === 'heading') bullet(one.runs.map((run) => ({ ...run, bold: true })))
    else if (one.type === 'paragraph') bullet(one.runs)
    else if (one.type === 'list') for (const item of one.items) bullet(item.runs, item.level, item.ordered)
    else if (one.type === 'code') {
      for (const line of one.text.split('\n')) if (line.trim() !== '') bullet([{ text: line, code: true }])
    } else if (one.type === 'image') room(false).image = { path: one.path, alt: one.alt }
    else if (one.type === 'table') {
      for (let at = 0; at === 0 || at < one.rows.length; at += MOST_ROWS) {
        room(false).table = { header: one.header, rows: one.rows.slice(at, at + MOST_ROWS) }
      }
    } else if (one.type === 'quote') {
      const said = plain(one.runs)
      const note = /^\s*notes:\s*/i.exec(said)
      if (note === null) bullet(one.runs)
      else {
        if (slide === undefined) start('')
        slide.notes = [slide.notes, said.slice(note[0].length)].filter(Boolean).join('\n')
      }
    }
  }
  return out
}
