// SPDX-License-Identifier: AGPL-3.0-only

/** `opencode run --format json`: the arguments and the JSON lines. The task goes on stdin. */

export function argsFor(model) {
  const said = String(model ?? '').trim()
  return ['run', '--format', 'json', ...(said ? ['--model', said] : [])]
}

/** `{ final, progress, error }`. Lines that are not JSON are skipped. */
export function parseEvents(lines) {
  let final = ''
  let error = ''
  const progress = []
  for (const line of lines) {
    let event
    try {
      event = JSON.parse(line)
    } catch {
      continue
    }
    if (event?.type === 'text' && event.part?.text) final = event.part.text.trim()
    else if (event?.type === 'tool_use' && event.part?.tool) {
      progress.push(`${event.part.tool} ${event.part.state?.title ?? ''}`.trim().slice(0, 200))
    } else if (event?.type === 'error') {
      error = event.error?.data?.message ?? event.error?.name ?? 'OpenCode reported an error.'
    }
  }
  return { final, progress, error }
}
