// SPDX-License-Identifier: AGPL-3.0-only

/** Cutting long text into pieces and finding the ones a question is about. Pure. */

const STAMP = /^\[(\d+):(\d\d)\]/

export const stampSeconds = (line) => {
  const found = STAMP.exec(line)
  return found ? Number(found[1]) * 60 + Number(found[2]) : undefined
}

export const stamp = (seconds) => {
  const s = Math.max(0, Math.floor(seconds))
  return `[${String(Math.floor(s / 60)).padStart(2, '0')}:${String(s % 60).padStart(2, '0')}]`
}

/**
 * `keepStamps`: the text is `[mm:ss] words` lines; a chunk holds whole lines, so every line keeps
 * its stamp, and the chunk's `t` is its first one. Otherwise: windows cut at spaces.
 */
export function chunk(text, { size = 1200, overlap = 150, keepStamps = false } = {}) {
  if (keepStamps) return byLines(text, size, overlap)
  const all = String(text).trim()
  const out = []
  let start = 0
  while (start < all.length) {
    let end = Math.min(start + size, all.length)
    if (end < all.length) {
      const space = all.lastIndexOf(' ', end)
      if (space > start + overlap) end = space
    }
    out.push({ text: all.slice(start, end).trim() })
    if (end >= all.length) break
    let next = Math.max(end - overlap, start + 1)
    // Forward to a word boundary, so a chunk does not open on half a word.
    const space = all.indexOf(' ', next - 1)
    if (space !== -1 && space < end) next = space + 1
    start = next
  }
  return out
}

function byLines(text, size, overlap) {
  const lines = String(text).split('\n').filter((line) => line.trim() !== '')
  const out = []
  let start = 0
  while (start < lines.length) {
    let end = start
    let length = 0
    while (end < lines.length && (end === start || length + lines[end].length + 1 <= size)) {
      length += lines[end].length + 1
      end += 1
    }
    const t = stampSeconds(lines[start])
    out.push({ text: lines.slice(start, end).join('\n'), ...(t !== undefined && { t }) })
    if (end >= lines.length) break
    let back = end
    let repeated = 0
    while (back - 1 > start && repeated + lines[back - 1].length + 1 <= overlap) {
      back -= 1
      repeated += lines[back].length + 1
    }
    start = back
  }
  return out
}

// Written without diacritics, because words are compared that way.
const STOP = new Set(
  (
    'a an and are as at be been but by can did do does for from had has have how i if in into is it its me my no not of on or our ' +
    'say says said so than that the their them then there these they this those to us was we were what when where which who why will with would you your about ' +
    'aby ale ani asi az bez bude budou by byl byla byli bylo byt co coz dalsi do ho i jak jake jako je jeho jej jeji jejich jen jeste ji jine jiz jsem jsi jsme jsou jste k ' +
    'kam kde kdo kdyz ke ktera ktere kteri kterou ktery ku ma mate me mezi mi mit mne mnou muj muze my na nad nam nas nase ne nebo nejsou neni nez ni nic nove novy ' +
    'o od ode on ona oni ono pak po pod podle pokud pouze pred pres pri pro proc proto protoze prvni re s se si sve svuj svych svym svymi ta tak take takze tato te tedy ' +
    'ten tento teto tim timto tohle toho tohoto tom tomto tomuto tu tuto ty tyto u uz v vam vas vase ve vedle vice vsak vsechen z za zda zde ze rika rikaji'
  ).split(' '),
)

export const words = (text) =>
  (String(text).normalize('NFD').replace(/\p{M}/gu, '').toLowerCase().match(/[\p{L}\p{N}]+/gu) ?? []).filter((w) => !STOP.has(w))

/**
 * BM25 over words. Every chunk comes back, best first; ties keep their order.
 * shortcut: no stemming, so a Czech word matches only in the same form; add embeddings if that bites.
 */
export function rank(chunks, question, { k1 = 1.5, b = 0.75 } = {}) {
  const docs = chunks.map((one) => words(`${one.section ?? ''} ${one.text}`.replace(/\[\d+:\d\d\]/g, ' ')))
  const average = docs.reduce((sum, doc) => sum + doc.length, 0) / (docs.length || 1) || 1
  const terms = [...new Set(words(question))]
  const containing = new Map(terms.map((term) => [term, docs.filter((doc) => doc.includes(term)).length]))
  return chunks
    .map((one, at) => {
      const doc = docs[at]
      let score = 0
      for (const term of terms) {
        const times = doc.filter((w) => w === term).length
        if (times === 0) continue
        const n = containing.get(term)
        const idf = Math.log(1 + (docs.length - n + 0.5) / (n + 0.5))
        score += (idf * times * (k1 + 1)) / (times + k1 * (1 - b + (b * doc.length) / average))
      }
      return { ...one, score }
    })
    .sort((x, y) => y.score - x.score)
}
