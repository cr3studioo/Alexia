// SPDX-License-Identifier: AGPL-3.0-only
import assert from 'node:assert/strict'
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { basename, join } from 'node:path'
import { pathToFileURL } from 'node:url'
import { Refused } from '../edit.js'
import { chunksOf, translateDocument } from '../translate.js'
import { unzip } from '../zip.js'
import { docx, docxParagraph, docxTable, pdf, zip } from './making.js'

// These run under the repo's vitest and under `node --test` alike.
const { test } = process.env.VITEST ? await import('vitest') : await import('node:test')

async function inFolder(run) {
  const made = realpathSync(mkdtempSync(join(tmpdir(), 'alexia-translate-')))
  const folder = join(made, 'opened')
  mkdirSync(folder)
  const put = (name, content) => {
    const path = join(folder, name)
    writeFileSync(path, content)
    return path
  }
  // A model that "translates" by shouting, and remembers what it was asked.
  const asked = []
  const shout = async (prompt, system) => {
    asked.push({ prompt, system })
    return prompt.toUpperCase()
  }
  const translate = (args, sample = shout) =>
    translateDocument({ to: 'cs', ...args }, { roots: async () => [{ uri: pathToFileURL(folder).href }], sample })
  try {
    await run({ made, folder, put, translate, asked })
  } finally {
    rmSync(made, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 })
  }
}

const part = (path, name = 'word/document.xml') => unzip(readFileSync(path)).get(name).toString('utf8')
const count = (text, pattern) => text.match(pattern)?.length ?? 0

test('chunks never split a paragraph, and a long one is cut between sentences', () => {
  assert.deepEqual(chunksOf(['aaaa', 'bbbb', 'cccc'], 8), [['aaaa', 'bbbb'], ['cccc']])
  assert.deepEqual(chunksOf(['a', 'One two. Three four. Five.', 'b'], 12), [
    ['a'],
    ['One two. '],
    ['Three four. '],
    ['Five.'],
    ['b'],
  ])
})

test('docx_paragraph_count_and_styles_kept', () =>
  inFolder(async ({ folder, put, translate }) => {
    const bold = '<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>fish &amp; </w:t></w:r><w:r><w:t>chips</w:t></w:r></w:p>'
    const path = put('menu.docx', docx(docxParagraph('title', 'Heading1') + bold + docxTable([['cell', '12']])))
    const done = await translate({ path })

    assert.equal(done.path, join(folder, 'menu (cs).docx'))
    assert.equal(done.chunks, 1)
    assert.equal(done.text, 'Translated into Czech: menu (cs).docx')
    const xml = part(done.path)
    assert.equal(count(xml, /<w:p>/g), count(part(path), /<w:p>/g))
    assert.match(xml, /<w:pStyle w:val="Heading1"\/>/)
    assert.match(xml, /<w:tbl>/)
    assert.match(xml, /TITLE/)
    // The whole paragraph is in the first run; the second keeps its place with no text.
    assert.match(xml, /<w:rPr><w:b\/><\/w:rPr><w:t xml:space="preserve">FISH &amp; CHIPS<\/w:t><\/w:r><w:r><\/w:r>/)
    assert.match(xml, />12</)
  }))

test('headers_and_footnotes_translated', () =>
  inFolder(async ({ put, translate }) => {
    const one = (root, text) => `<w:${root} xmlns:w="x">${docxParagraph(text)}</w:${root}>`
    const path = put(
      'a.docx',
      zip({
        'word/document.xml': `<w:document xmlns:w="x"><w:body>${docxParagraph('body')}</w:body></w:document>`,
        'word/header1.xml': one('hdr', 'head'),
        'word/footer1.xml': one('ftr', 'foot'),
        'word/footnotes.xml': one('footnotes', 'note'),
      }),
    )
    const done = await translate({ path })
    assert.match(part(done.path, 'word/header1.xml'), />HEAD</)
    assert.match(part(done.path, 'word/footer1.xml'), />FOOT</)
    assert.match(part(done.path, 'word/footnotes.xml'), />NOTE</)
  }))

test('missing_number_retried_then_kept', () =>
  inFolder(async ({ put, translate }) => {
    const path = put('a.txt', 'one\ntwo\nthree\n')
    const prompts = []
    const done = await translate({ path }, async (prompt) => {
      prompts.push(prompt)
      return prompts.length === 1 ? '⟦1⟧ jedna' : '⟦2⟧ dva'
    })
    assert.equal(prompts.length, 2)
    assert.equal(prompts[1], '⟦2⟧ two\n\n⟦3⟧ three')
    assert.equal(readFileSync(done.path, 'utf8'), 'jedna\ndva\nthree\n')
    assert.match(done.text, /1 left untranslated/)
  }))

test('markdown_code_blocks_untouched', () =>
  inFolder(async ({ put, translate, asked }) => {
    const source = [
      '# title',
      '',
      'run `npm test` and see [the docs](https://example.com/a_b) or https://example.com/x.',
      '',
      '```js',
      'const keep = "me"',
      '```',
      '',
      '    indented code',
      '',
      '- item',
      '',
    ].join('\r\n')
    const done = await translate({ path: put('a.md', source) })
    assert.equal(
      readFileSync(done.path, 'utf8'),
      source
        .replace('# title', '# TITLE')
        .replace('run `npm test` and see [the docs]', 'RUN `npm test` AND SEE [THE DOCS]')
        .replace(' or https', ' OR https')
        .replace('- item', '- ITEM'),
    )
    const sent = asked.map(({ prompt }) => prompt).join('\n')
    assert.doesNotMatch(sent, /npm test|example\.com|keep|indented/)
  }))

test('never_overwrites', () =>
  inFolder(async ({ folder, put, translate }) => {
    const path = put('a.txt', 'word\n')
    put('a (cs).txt', 'mine\n')
    const first = await translate({ path })
    const second = await translate({ path })
    assert.equal(basename(first.path), 'a (cs 2).txt')
    assert.equal(basename(second.path), 'a (cs 3).txt')
    assert.equal(readFileSync(join(folder, 'a (cs).txt'), 'utf8'), 'mine\n')
    assert.equal(readFileSync(path, 'utf8'), 'word\n')
  }))

test('glossary_passed_to_prompt', () =>
  inFolder(async ({ put, translate, asked }) => {
    await translate({ path: put('a.txt', 'word\n'), from: 'en', glossary: { rent: 'nájem' } })
    assert.match(asked[0].system, /from English into Czech/)
    assert.match(asked[0].system, /rent => nájem/)
  }))

test('path_outside_roots_refused', () =>
  inFolder(async ({ made, folder, translate, asked }) => {
    const outside = join(made, 'secret.txt')
    writeFileSync(outside, 'private\n')
    for (const path of [outside, `${folder}/../secret.txt`, join(folder, 'missing.txt')]) {
      await assert.rejects(translate({ path }), (error) => error instanceof Refused && /outside the folders/.test(error.message))
    }
    assert.equal(asked.length, 0)
    assert.deepEqual(readdirSync(made).sort(), ['opened', 'secret.txt'])
  }))

test('pdf_comes_back_as_docx_or_md', () =>
  inFolder(async ({ folder, put, translate }) => {
    const path = put('a.pdf', pdf([{ text: 'The rent is due on the first of the month.', x: 72, y: 700 }]))
    const done = await translate({ path })
    assert.equal(done.path, join(folder, 'a (cs).docx'))
    assert.match(part(done.path), /THE RENT IS DUE/)
    assert.match(done.text, /this is a Word document/)
  }))
