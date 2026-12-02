// SPDX-License-Identifier: AGPL-3.0-only
import { exec } from './find.js'

/** The Orca CLI, `--json` only. Its output is read defensively: it is not a contract. */

const ID = /^[A-Za-z]+_[A-Za-z0-9_-]+$/

export function id(value, what) {
  const said = String(value ?? '').trim()
  if (!ID.test(said)) throw new Error(`That is not an Orca ${what} id.`)
  return said
}

/** The `result` of one `--json` answer, or a sentence about why there is none. */
export function parse(json) {
  let said
  try {
    said = JSON.parse(json)
  } catch {
    throw new Error('Orca gave an answer I cannot read. Is the app running, and up to date?')
  }
  if (said?.ok !== true || typeof said.result !== 'object' || said.result === null) {
    throw new Error(`Orca refused: ${said?.error?.message ?? 'no reason given.'}`)
  }
  return said.result
}

/** `orca <args> --json`. */
export async function run(args, { command, spawnIt = exec, timeoutMs = 60_000, signal } = {}) {
  const { stdout, stderr, code } = await spawnIt(command, [...args, '--json'], { timeoutMs, signal })
  if (stdout.trim() === '') throw new Error(stderr.trim().split('\n').at(-1) || `Orca exited ${code}.`)
  return parse(stdout)
}

const list = (value) => (Array.isArray(value) ? value : [])
const short = (value, most) => String(value ?? '').slice(0, most)

export const runs = (result) => list(result.runs).map((r) => ({ id: r.id, objective: short(r.objective, 200), updated: r.updated_at }))

export const tasks = (result) =>
  list(result.tasks).map((t) => ({ id: t.id, title: short(t.task_title ?? t.spec, 120), status: t.status }))

export const workers = (result) =>
  list(result.workers).map((w) => ({ dispatch: w.dispatchId, task: w.taskId, worker: w.workerState, status: w.dispatchStatus }))

/** Questions of this run that no message in the same thread has answered. */
export function openQuestions(result, runId) {
  const all = list(result.messages)
  const answered = new Set(all.filter((m) => m.thread_id && m.thread_id !== m.id).map((m) => m.thread_id))
  return all
    .filter((m) => m.type === 'question' && m.run_id === runId && !answered.has(m.id))
    .map((m) => ({ id: m.id, question: short(m.body, 1000) }))
}
