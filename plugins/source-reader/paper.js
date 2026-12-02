// SPDX-License-Identifier: AGPL-3.0-only

/** A paper by arXiv id, DOI or title: who it is, where its open PDF is, and its sections. */

const NOT_AVAILABLE = -32050
export const NO_OPEN_PDF = 'There is no open-access PDF of that paper that can be read without an account.'
export const NO_EXTRACTOR = 'Nothing installed here can read a PDF.'
export const NOT_FOUND = 'No paper was found for that.'

const NEW_ID = String.raw`\d{4}\.\d{4,5}(?:v\d+)?`
const OLD_ID = String.raw`[a-z-]+(?:\.[A-Z]{2})?\/\d{7}(?:v\d+)?`
const ARXIV = new RegExp(
  String.raw`^(?:arxiv:\s*|https?:\/\/(?:www\.|export\.)?arxiv\.org\/(?:abs|pdf|html)\/|(?:https?:\/\/(?:dx\.)?doi\.org\/|doi:\s*)?10\.48550\/arxiv\.)?(${NEW_ID}|${OLD_ID})(?:\.pdf)?\/?$`,
  'i',
)

export function parseRef(ref) {
  const text = String(ref ?? '').trim()
  const arxiv = ARXIV.exec(text)
  if (arxiv) return { kind: 'arxiv', value: arxiv[1] }
  const doi = /^(?:https?:\/\/(?:dx\.)?doi\.org\/|doi:\s*)?(10\.\d{4,9}\/\S+)$/i.exec(text)
  if (doi) return { kind: 'doi', value: doi[1] }
  return { kind: 'title', value: text }
}

const ENTITIES = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'" }
const decode = (text) =>
  text.replace(/&(#x[0-9a-f]+|#\d+|amp|lt|gt|quot|apos);/gi, (whole, name) => {
    if (name[0] !== '#') return ENTITIES[name.toLowerCase()]
    const code = name[1].toLowerCase() === 'x' ? parseInt(name.slice(2), 16) : Number(name.slice(1))
    return code <= 0x10ffff ? String.fromCodePoint(code) : whole
  })
const tag = (xml, name) => {
  const found = new RegExp(`<${name}(?:\\s[^>]*)?>([\\s\\S]*?)</${name}>`).exec(xml)
  return found ? decode(found[1]).replace(/\s+/g, ' ').trim() : ''
}

/** The first entry of arXiv's Atom answer, or `null` when there is none (or it is an error entry). */
export function parseArxivAtom(xml) {
  const entry = /<entry>([\s\S]*?)<\/entry>/.exec(String(xml))?.[1]
  if (!entry) return null
  const url = tag(entry, 'id')
  const id = /\/abs\/(.+?)(?:v\d+)?$/.exec(url)?.[1]
  const title = tag(entry, 'title')
  if (!id || !title) return null
  const pdf = /<link\b[^>]*title="pdf"[^>]*>/.exec(entry)?.[0]
  return {
    id,
    title,
    authors: [...entry.matchAll(/<author>([\s\S]*?)<\/author>/g)].map((one) => tag(one[1], 'name')).filter(Boolean),
    year: Number(tag(entry, 'published').slice(0, 4)) || null,
    url,
    pdfUrl: (pdf && /href="([^"]+)"/.exec(pdf)?.[1]) || `https://arxiv.org/pdf/${id}`,
  }
}

const same = (title) => String(title ?? '').toLowerCase().replace(/[^\p{L}\p{N}]+/gu, '')
const openPdf = (work) =>
  [work.best_oa_location, work.primary_location, ...(work.locations ?? [])].find((at) => at?.is_oa && at.pdf_url)?.pdf_url ?? null

/**
 * One OpenAlex work, or a search answer. For a search, only the first result and records with the
 * same title count: another paper's PDF is worse than none. `pdfUrl` is `null` when none is open.
 */
export function pickOpenAlex(json) {
  const works = Array.isArray(json?.results) ? json.results : json?.id ? [json] : []
  if (works.length === 0) return null
  const twins = works.filter((work) => same(work.title) === same(works[0].title))
  const work = twins.find((one) => openPdf(one)) ?? works[0]
  return {
    id: String(work.id).split('/').at(-1),
    title: String(work.title ?? work.display_name ?? 'Untitled'),
    authors: (work.authorships ?? []).map((one) => one.author?.display_name).filter(Boolean),
    year: work.publication_year ?? null,
    url: work.doi ?? work.id,
    pdfUrl: openPdf(work),
  }
}

const NAMED =
  /^(abstract|introduction|related work|background|methods?|methodology|materials and methods|experiments?|results|evaluation|discussion|limitations|conclusions?|references|acknowledge?ments?|appendix)$/i
const NUMBERED = /^(?:\d{1,2}(?:\.\d{1,2}){0,2}\.?|[IVX]{1,5}\.)\s+\p{Lu}[^.!?]{1,70}$/u

/**
 * Markdown to `[{name, text}]`. A heading is a `#` line, or, since text out of a PDF has none, a
 * numbered or well-known heading on a line of its own. Page markers are dropped.
 */
export function sections(markdown) {
  const out = []
  let name = 'Start'
  let body = []
  const close = () => {
    const text = body.join('\n').trim()
    if (text) out.push({ name, text })
    body = []
  }
  for (const line of String(markdown).replace(/\r/g, '').split('\n')) {
    const bare = line.trim()
    if (/^\*\*page \d+\*\*$/.test(bare)) continue
    const heading = /^#{1,6}\s+(.+)$/.exec(bare)?.[1] ?? (NAMED.test(bare) || NUMBERED.test(bare) ? bare : undefined)
    if (heading) {
      close()
      name = heading.trim()
    } else body.push(line)
  }
  close()
  return out
}

async function find({ kind, value }, fetchText) {
  if (kind === 'arxiv') {
    return parseArxivAtom(await fetchText(`https://export.arxiv.org/api/query?id_list=${encodeURIComponent(value)}`))
  }
  const url =
    kind === 'doi' ?
      `https://api.openalex.org/works/doi:${encodeURIComponent(value).replace(/%2F/g, '/')}`
    : `https://api.openalex.org/works?search=${encodeURIComponent(value)}&per-page=5`
  return pickOpenAlex(JSON.parse(await fetchText(url)))
}

/**
 * @param fetchText `(url) => Promise<string>`
 * @param fetchPdf `(url) => Promise<path>`: the PDF, saved inside the plugin's own folder
 * @param capability the plugin's `alexia.capability`
 */
export async function readPaper({ ref, fetchText, fetchPdf, capability }) {
  const asked = parseRef(ref)
  if (!asked.value) throw new Error('Which paper? Give an arXiv id, a DOI or a title.')
  const paper = await find(asked, fetchText)
  if (!paper) throw new Error(NOT_FOUND)
  if (!paper.pdfUrl) throw new Error(NO_OPEN_PDF)
  const file = await fetchPdf(paper.pdfUrl)
  let got
  try {
    got = await capability('document.extract', { file })
  } catch (error) {
    if (error?.code === NOT_AVAILABLE) throw new Error(NO_EXTRACTOR, { cause: error })
    throw error
  }
  const text = (got.content ?? []).flatMap((part) => (part.type === 'text' ? [part.text] : [])).join('\n')
  const parts = got.isError === true ? [] : sections(text)
  if (parts.length === 0) throw new Error((got.isError && text) || 'No text could be read out of that PDF.')
  return { ...paper, sections: parts }
}
