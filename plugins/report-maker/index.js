// SPDX-License-Identifier: AGPL-3.0-only
import { fromJsonSchema, log, plugin } from '@alexia/sdk'
import { mkdir } from 'node:fs/promises'
import { join } from 'node:path'
import { loadImages, stem, toDocx, writeNew } from './docx.js'
import { clean, parse, slides } from './markdown.js'
import { toPdf } from './pdf.js'
import { toPptx } from './slides.js'

const alexia = plugin()

const MIME = {
  docx: 'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
  pptx: 'application/vnd.openxmlformats-officedocument.presentationml.presentation',
  pdf: 'application/pdf',
  md: 'text/markdown',
}
const FORMATS = { report: ['docx', 'pdf', 'md'], slides: ['pptx', 'md'] }

const refuse = (text) => ({ isError: true, content: [{ type: 'text', text }] })

/** The folders the owner opened; none when the host cannot list them, so no picture is read. */
const roots = async () => {
  try {
    return (await alexia.server.server.listRoots()).roots ?? []
  } catch {
    return []
  }
}

alexia.tool(
  'create',
  {
    description:
      'Make a finished file from Markdown you wrote: a report (docx, pdf or md) or a slide deck (pptx or md). ' +
      'Use when the user wants a document or presentation they can open. In a deck each # or ## heading starts ' +
      'a slide, and a "> Notes:" quote becomes speaker notes. Pictures are ![alt](full path) to a PNG or JPEG ' +
      'in a folder the user opened. The file is attached to the answer and never replaces an existing one.',
    inputSchema: fromJsonSchema({
      type: 'object',
      properties: {
        kind: { type: 'string', enum: ['report', 'slides'] },
        title: { type: 'string', minLength: 1, maxLength: 200 },
        markdown: { type: 'string', minLength: 1, maxLength: 200_000 },
        format: {
          type: 'string',
          enum: ['docx', 'pptx', 'pdf', 'md'],
          description: 'Default: docx for a report, pptx for slides.',
        },
      },
      required: ['kind', 'title', 'markdown'],
      additionalProperties: false,
    }),
    annotations: { readOnlyHint: false, destructiveHint: false, openWorldHint: false },
    _meta: { 'alexia/provides': ['document.create'] },
  },
  async ({ kind, title, markdown, format = kind === 'slides' ? 'pptx' : 'docx' }) => {
    if (!FORMATS[kind].includes(format)) {
      const what = kind === 'slides' ? 'slide deck' : 'report'
      return refuse(`A ${what} can be ${FORMATS[kind].join(' or ')}, not ${format}.`)
    }
    const heading = clean(title).trim() || 'Document'
    try {
      const settings = await alexia.settings()
      const font = String(settings.font ?? '').trim() || 'Calibri'
      const hex = /^#?([0-9a-f]{6})$/i.exec(String(settings.accent ?? '').trim())?.[1] ?? '5B5BD6'
      const blocks = parse(markdown)
      const images = format === 'md' ? new Map() : await loadImages(blocks, await roots())
      const options = { title: heading, font, accent: `#${hex}`, images }
      const bytes =
        format === 'docx' ? await toDocx(blocks, options)
        : format === 'pptx' ? await toPptx(slides(blocks), options)
        : format === 'pdf' ? await toPdf(blocks, options)
        : Buffer.from(/^\s*# /.test(markdown) ? markdown : `# ${heading}\n\n${markdown}`, 'utf8')

      const folder = join((await alexia.host()).paths.ownDir, 'documents')
      await mkdir(folder, { recursive: true })
      const { path, name } = await writeNew(folder, stem(heading), format, bytes)
      const mime = MIME[format]
      const missing = format === 'md' ? 0 : blocks.filter((b) => b.type === 'image' && !images.has(b.path)).length
      const note = missing > 0 ? ` ${String(missing)} picture(s) could not be used and show as their alt text.` : ''
      return {
        content: [{ type: 'text', text: `Made ${name}.${note}` }, alexia.file(path, { mime })],
        structuredContent: { path, name, mime },
      }
    } catch (error) {
      log.warn(`a document could not be made (${String(error?.code ?? error?.name)})`)
      return refuse(`That file could not be made: ${String(error?.message ?? error).slice(0, 300)}`)
    }
  },
)

await alexia.start()
log.info(`${alexia.manifest.name} is ready`)
