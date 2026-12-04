// SPDX-License-Identifier: AGPL-3.0-only

/** `codex exec --json`: the arguments and the JSONL events. The task goes on stdin (`-`). */

export const argsFor = (dir) => ['exec', '--sandbox', 'workspace-write', '--skip-git-repo-check', '--json', '-C', dir, '-']

function step(item) {
  if (item?.type === 'command_execution') return `Ran ${item.command}`
  if (item?.type === 'file_change') return `Changed ${(item.changes ?? []).map((c) => c.path).join(', ')}`
  if (item?.type === 'mcp_tool_call') return `Used ${item.tool}`
  if (item?.type === 'web_search') return 'Searched the web'
  return null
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
    if (event?.type === 'turn.failed') error = event.error?.message ?? 'The turn failed.'
    else if (event?.type === 'error') error = event.message ?? 'Codex reported an error.'
    // Codex reports errors it then retries; a completed turn means it got past them.
    else if (event?.type === 'turn.completed') error = ''
    else if (event?.type === 'item.completed') {
      if (event.item?.type === 'agent_message') final = event.item.text ?? ''
      const said = step(event.item)
      if (said) progress.push(said.slice(0, 200))
    }
  }
  return { final, progress, error }
}
