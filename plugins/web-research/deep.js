// SPDX-License-Identifier: AGPL-3.0-only
/** Merges the evidence documents of several research runs into one report with one source list. */

/** Reads the worker's evidence layout. Each passage is one line after its `[S1:P1]` marker. */
function parse(markdown) {
  const rows = markdown.split('\n')
  const sources = []
  const gaps = []
  let question = ''
  let inGaps = false
  for (let i = 0; i < rows.length; i++) {
    const head = /^## \[S\d+\] (.*)$/.exec(rows[i])
    if (head && rows[i + 1]?.startsWith('URL: ')) {
      sources.push({ title: head[1], url: rows[i + 1].slice(5), retrieved: (rows[i + 2] ?? '').replace('Retrieved: ', '').slice(0, 10), passages: [] })
      i += 2
    } else if (/^\[S\d+:P\d+\]$/.test(rows[i])) sources.at(-1)?.passages.push(rows[++i] ?? '')
    else if (rows[i] === '## Gaps') inGaps = true
    else if (inGaps && rows[i].startsWith('- ')) gaps.push(rows[i].slice(2))
    else if (!question && rows[i].startsWith('Question: ')) question = rows[i].slice(10)
  }
  return { question, sources, gaps }
}

/** A run with no `markdown` is unknown and is listed as a gap. */
export function mergeReports(reports, title, summary) {
  const numbers = new Map()
  const list = []
  const sections = []
  const gaps = []
  for (const { runId, markdown } of reports) {
    if (!markdown) {
      gaps.push(`No evidence was found for run ${runId}.`)
      continue
    }
    const run = parse(markdown)
    const found = []
    for (const source of run.sources) {
      if (!numbers.has(source.url)) {
        numbers.set(source.url, list.length + 1)
        list.push(`[${list.length + 1}] ${source.title} — ${source.url} (retrieved ${source.retrieved})`)
      }
      for (const passage of source.passages) found.push(`> ${passage} [${numbers.get(source.url)}]`)
    }
    const heading = run.question || `Run ${runId}`
    sections.push(`## ${heading}\n\n${found.join('\n\n') || 'No usable evidence was read.'}`)
    gaps.push(...run.gaps.map((gap) => `${heading}: ${gap}`))
  }
  return [
    `# ${title}`,
    `## Summary\n\n${summary}`,
    ...sections,
    ...(gaps.length ? [`## Gaps\n\n${gaps.map((gap) => `- ${gap}`).join('\n')}`] : []),
    `## Sources\n\n${list.join('\n\n') || 'None.'}`,
  ].join('\n\n') + '\n'
}
