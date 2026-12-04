// SPDX-License-Identifier: AGPL-3.0-only
import { realpathSync } from 'node:fs'
import { pathToFileURL } from 'node:url'
import { fromJsonSchema, log, plugin } from '@alexia/sdk'
import * as codex from './codex.js'
import { exec, program, scopedDir } from './find.js'
import { heartbeat } from './heartbeat.js'
import * as opencode from './opencode.js'
import * as orca from './orca.js'

/**
 * Coding workers: Codex, OpenCode and Orca, the owner's own installs and sign-ins. No credential
 * is read here. None of them has a per-action approval Alexia can answer, so the owner is asked
 * before anything starts.
 */

const ASK_MS = 5 * 60_000
const NAMES = { codex: 'Codex', opencode: 'OpenCode', orca: 'Orca' }
const NO = 'You did not say yes, so nothing was started.'
const NO_SANDBOX = 'OpenCode has no sandbox: it can change any file and run any command your account can.'
const MOST = 399

/** The owner's start question. OpenCode's always ends with its warning; the task is cut to fit. */
export function startQuestion(name, where, task) {
  if (name !== 'opencode') return `Start ${NAMES[name]} in ${where}: ${task.slice(0, 200)}?`
  const room = MOST - `Start OpenCode in ${where}: ? ${NO_SANDBOX}`.length
  return `Start OpenCode in ${where}: ${task.slice(0, Math.max(0, Math.min(200, room)))}? ${NO_SANDBOX}`
}

/** The tools' work, with the host passed in so a test can fake it. */
export function service({ settings, roots, elicit, spawnIt = exec, find = program }) {
  async function need(name) {
    const command = find(name, (await settings())[`${name}_path`])
    if (!command) throw new Error(`${NAMES[name]} was not found on this computer. Install it, or point at it in these settings.`)
    return command
  }

  const folder = async (dir) => scopedDir(dir, (await settings()).project_dir, await roots())

  /** Only an explicit yes. No answer, or a host that cannot ask, is a no. */
  async function allowed(message) {
    try {
      const answer = await elicit(
        {
          mode: 'form',
          message,
          requestedSchema: {
            type: 'object',
            properties: { allow: { type: 'boolean', title: 'Allow it', default: false } },
            required: ['allow'],
          },
        },
        { timeout: ASK_MS },
      )
      return answer?.action === 'accept' && answer.content?.allow === true
    } catch {
      return false
    }
  }

  /** `git status --porcelain` lines, or null when the folder is not a repository. */
  async function changes(dir) {
    const git = find('git', '')
    if (!git) return null
    try {
      // fsmonitor off: a repository's own config must not choose a program for us to run
      const out = await spawnIt(git, ['-c', 'core.fsmonitor=false', 'status', '--porcelain'], { cwd: dir, timeoutMs: 60_000 })
      return out.code === 0 ? out.stdout.split('\n').filter(Boolean) : null
    } catch {
      return null
    }
  }

  async function job(name, { task, dir }, { signal, progress } = {}) {
    const said = String(task ?? '').trim()
    if (said === '') throw new Error('There was no task.')
    const command = await need(name)
    const where = await folder(dir)
    if (!(await allowed(startQuestion(name, where, said)))) throw new Error(NO)
    const { timeout_minutes: minutes, opencode_model: model } = await settings()
    const events = name === 'codex' ? codex : opencode
    const lines = []
    let steps = 0
    const before = await changes(where)
    const out = await spawnIt(command, name === 'codex' ? codex.argsFor(where) : opencode.argsFor(model), {
      cwd: where,
      // opencode takes its folder from PWD before the process's own
      env: { ...process.env, PWD: where },
      input: said,
      timeoutMs: Math.min(60, Math.max(1, Number(minutes) || 10)) * 60_000,
      signal,
      onLine: (line) => {
        lines.push(line)
        for (const step of events.parseEvents([line]).progress) progress?.(++steps, step)
      },
    })
    const { final, error } = events.parseEvents(lines)
    if (out.code !== 0 || error) {
      throw new Error(error || out.stderr.trim().split('\n').at(-1) || `${NAMES[name]} exited ${out.code}.`)
    }
    const after = await changes(where)
    // shortcut: a file already changed before the job keeps the same status line and is not listed; hash files if that matters.
    const changed = before && after ? after.filter((line) => !before.includes(line)) : null
    const files =
      changed === null ? ''
      : changed.length === 0 ? '\n\ngit shows no newly changed files.'
      : `\n\nChanged files:\n${changed.join('\n')}`
    return `${final || 'It finished and said nothing.'}${files}`
  }

  const ask = async (args, options) => orca.run(args, { command: await need('orca'), spawnIt, ...options })

  /** Orca writes are made as the run's coordinator: Alexia has no Orca terminal of its own. */
  async function as(run) {
    const handle = (await ask(['orchestration', 'run-show', '--id', run])).run?.coordinator_handle
    return ['--run', run, ...(handle ? ['--from', orca.id(handle, 'terminal')] : [])]
  }

  return {
    codex: (args, how) => job('codex', args, how),
    opencode: (args, how) => job('opencode', args, how),

    async runs() {
      return JSON.stringify(orca.runs(await ask(['orchestration', 'run-list'])))
    },

    async status({ run }) {
      const r = orca.id(run, 'run')
      const tasks = orca.tasks(await ask(['orchestration', 'task-list', '--run', r, '--brief']))
      const workers = orca.workers(await ask(['orchestration', 'worker-list', '--run', r, '--limit', '100']))
      // shortcut: the inbox is every run's, newest first; a question older than 500 messages is missed.
      const questions = orca.openQuestions(await ask(['orchestration', 'inbox', '--limit', '500']), r)
      return JSON.stringify({ tasks, workers, questions })
    },

    async dispatch({ run, task }) {
      const r = orca.id(run, 'run')
      const t = orca.id(task, 'task')
      await need('orca')
      const where = await folder('')
      if (!(await allowed(`Start an Orca Claude worker on ${t} (run ${r}) in ${where}?`))) throw new Error(NO)
      const result = await ask(
        ['orchestration', 'worker-start', '--task', t, '--agent', 'claude', '--worktree', `path:${where}`, ...(await as(r))],
        { timeoutMs: 5 * 60_000 },
      )
      return `Dispatched. ${JSON.stringify(result).slice(0, 2000)}`
    },

    async answer({ run, messageId, answer }) {
      const r = orca.id(run, 'run')
      const message = orca.id(messageId, 'message')
      const body = String(answer ?? '').trim()
      // a leading dash would be read as another flag
      if (body === '' || body.startsWith('-')) throw new Error('Give an answer that does not start with a dash.')
      await need('orca')
      // the whole answer: the owner sees every word that goes
      if (!(await allowed(`Send this answer to Orca question ${message}: ${body}`))) throw new Error(NO)
      await ask(['orchestration', 'reply', '--id', message, '--body', body, ...(await as(r))])
      return 'Answered.'
    },

    /** One line for the settings pane. */
    async found() {
      const own = await settings()
      return Object.keys(NAMES)
        .map((name) => `${NAMES[name]}: ${find(name, own[`${name}_path`]) ? 'found' : 'not found'}`)
        .join(' · ')
    },
  }
}

async function main() {
  const alexia = plugin()
  const work = service({
    settings: () => alexia.settings(),
    roots: async () => (await alexia.server.server.listRoots()).roots ?? [],
    elicit: (params, options) => alexia.server.server.elicitInput(params, options),
  })
  const report = async () => {
    const line = await work.found()
    await alexia.status('status', `${line.includes(': found') ? '●' : '▲'} ${line}`).catch(() => {})
  }

  const str = { type: 'string' }
  const tool = (name, description, properties, required, readOnly, run) =>
    alexia.tool(
      name,
      {
        description,
        inputSchema: fromJsonSchema({ type: 'object', properties, required }),
        annotations: { readOnlyHint: readOnly, destructiveHint: !readOnly, openWorldHint: !readOnly },
      },
      async (args, ctx) => {
        // One count for the job's own steps and the heartbeat, so progress only goes up; the
        // beat repeats the latest step, which keeps the host's call open (P7-42).
        let beats = 0
        let said = 'Working'
        const report = (message) => {
          if (message) said = message
          alexia.progress(ctx, ++beats, undefined, said)
        }
        const stop = heartbeat(() => report())
        try {
          const text = await run(args ?? {}, {
            signal: ctx?.mcpReq?.signal,
            progress: (_n, message) => report(message),
          })
          return { content: [{ type: 'text', text }] }
        } catch (error) {
          return { isError: true, content: [{ type: 'text', text: String(error?.message ?? error) }] }
        } finally {
          stop()
        }
      },
    )

  const job = { task: str, dir: { ...str, description: 'Full path of the folder. Empty means the project folder.' } }
  tool('codex_task', "Hand a coding job to OpenAI's Codex CLI in a folder. It edits files. The owner is asked first.", job, ['task'], false, work.codex)
  tool('opencode_task', 'Hand a coding job to OpenCode in a folder. It edits files. The owner is asked first.', job, ['task'], false, work.opencode)
  tool('orca_runs', "List the runs in Orca, the owner's multi-agent IDE.", {}, [], true, work.runs)
  tool('orca_status', "One Orca run's tasks, workers and open questions.", { run: str }, ['run'], true, work.status)
  tool(
    'orca_dispatch',
    'Start a Claude worker in Orca, in the project folder, on a task that already exists in the run. `task` is its id from orca_status; this cannot create tasks. The owner is asked first.',
    { run: str, task: str },
    ['run', 'task'],
    false,
    work.dispatch,
  )
  tool(
    'orca_answer',
    "Answer an Orca worker's open question. The owner is asked first.",
    { run: str, messageId: str, answer: str },
    ['run', 'messageId', 'answer'],
    false,
    work.answer,
  )

  await alexia.start()
  await report()
  alexia.onSettingsChanged(() => void report())
  log.info(`${alexia.manifest.name} is ready`)
}

/** True when run as the entry point, so importing it never attaches to stdio. */
function isEntry() {
  if (!process.argv[1]) return false
  try {
    return import.meta.url === pathToFileURL(realpathSync(process.argv[1])).href
  } catch {
    return false
  }
}

if (isEntry()) await main()
