// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { NO_OPEN_PDF, parseArxivAtom, parseRef, pickOpenAlex, readPaper, sections } from '../paper.js'

const ATOM = `<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <title type="html">ArXiv Query</title>
  <entry>
    <id>http://arxiv.org/abs/2401.01234v2</id>
    <published>2024-01-02T00:00:00Z</published>
    <title>A Study of
      Things &amp; Stuff</title>
    <summary>We study.</summary>
    <author><name>Ada Example</name></author>
    <author><name>Bob Example</name></author>
    <link href="http://arxiv.org/abs/2401.01234v2" rel="alternate" type="text/html"/>
    <link title="pdf" href="http://arxiv.org/pdf/2401.01234v2" rel="related" type="application/pdf"/>
  </entry>
</feed>`

const work = (over) => ({
  id: 'https://openalex.org/W1',
  title: 'Open Things',
  publication_year: 2023,
  authorships: [{ author: { display_name: 'Ada Example' } }],
  best_oa_location: null,
  locations: [],
  ...over,
})

test('arxiv_atom_parsed', () => {
  expect(parseArxivAtom(ATOM)).toMatchObject({
    id: '2401.01234',
    title: 'A Study of Things & Stuff',
    authors: ['Ada Example', 'Bob Example'],
    year: 2024,
    pdfUrl: 'http://arxiv.org/pdf/2401.01234v2',
  })
  expect(parseArxivAtom('<feed></feed>')).toBeNull()
  for (const ref of ['arXiv:2401.01234', 'https://arxiv.org/abs/2401.01234', '10.48550/arXiv.2401.01234']) {
    expect(parseRef(ref)).toEqual({ kind: 'arxiv', value: '2401.01234' })
  }
  expect(parseRef('https://doi.org/10.1000/xyz')).toEqual({ kind: 'doi', value: '10.1000/xyz' })
  expect(parseRef('Open Things').kind).toBe('title')
})

test('openalex_picks_open_pdf', () => {
  const twin = work({
    id: 'https://openalex.org/W2',
    locations: [
      { is_oa: false, pdf_url: 'https://paywall.example/a.pdf' },
      { is_oa: true, pdf_url: 'https://repo.example/a.pdf' },
    ],
  })
  const other = work({ title: 'Other', best_oa_location: { is_oa: true, pdf_url: 'https://repo.example/other.pdf' } })
  expect(pickOpenAlex({ results: [work(), other, twin] })).toMatchObject({ id: 'W2', pdfUrl: 'https://repo.example/a.pdf', year: 2023 })
  expect(pickOpenAlex({ results: [work(), other] }).pdfUrl).toBeNull()
})

test('no_open_pdf_says_so', async () => {
  let fetched = false
  const asking = readPaper({
    ref: '10.1000/xyz',
    fetchText: async () => JSON.stringify(work()),
    fetchPdf: async () => (fetched = true),
  })
  await expect(asking).rejects.toThrow(NO_OPEN_PDF)
  expect(fetched).toBe(false)
})

test('sections_split_on_headings', () => {
  const text = '# Title\nby us\n\nAbstract\nShort.\n\n**page 2**\n\n1 Introduction\nWe begin.\n2.1 Data Used\nRows.\n## Results\n3 of them were fine.'
  expect(sections(text).map((one) => one.name)).toEqual(['Title', 'Abstract', '1 Introduction', '2.1 Data Used', 'Results'])
  expect(sections(text).at(-1).text).toBe('3 of them were fine.')
})
