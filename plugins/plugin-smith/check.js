// SPDX-License-Identifier: AGPL-3.0-only
import { Manifest, PERMISSIONS } from '@alexia/sdk'
import { spawn } from 'node:child_process'
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, symlinkSync } from 'node:fs'
import { createRequire } from 'node:module'
import { basename, dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

/** Whether a draft is fit to hand over. Static checks only read it; the rest runs its code. */

const REPO = fileURLToPath(new URL('../../', import.meta.url))

const read = (path) => {
  try {
    return readFileSync(path, 'utf8')
  } catch {
    return null
  }
}

function manifestProblems(dir, problems) {
  let raw
  try {
    raw = JSON.parse(readFileSync(join(dir, 'plugin.json'), 'utf8'))
  } catch (error) {
    problems.push(`plugin.json could not be read as JSON: ${error.message}.`)
    return null
  }
  const parsed = Manifest.safeParse(raw)
  if (!parsed.success) {
    for (const issue of parsed.error.issues.slice(0, 5)) {
      problems.push(`plugin.json is not valid at ${issue.path.join('.') || 'the top'}: ${issue.message}.`)
    }
    return null
  }
  if (parsed.data.id !== basename(dir)) problems.push(`The id in plugin.json must be "${basename(dir)}", like its folder.`)
  return parsed.data
}

function capabilityChecks(requires, repo, problems, notes) {
  const unknown = requires.map((r) => r.cap).filter((cap) => !PERMISSIONS.includes(cap))
  if (unknown.length === 0) return
  const doc = read(join(repo, 'docs', 'spec', 'capabilities.md'))
  if (doc === null) {
    notes.push(`capabilities.md is not here, so these were not checked: ${unknown.join(', ')}.`)
    return
  }
  const listed = new Set([...doc.matchAll(/^\| `([a-z][\w.]*)` \|/gm)].map((m) => m[1]))
  for (const cap of unknown) {
    if (!listed.has(cap)) problems.push(`"${cap}" is not a permission or a listed service capability.`)
  }
}

/** A regex pass: a warning, not proof. */
function sourceWarnings(source, caps, notes) {
  if (/child_process|\bspawn(Sync)?\s*\(/.test(source) && !caps.has('proc.spawn')) {
    notes.push('Warning: index.js seems to start programs, but proc.spawn is not in requires.')
  }
  if (/\bfetch\s*\(|['"](node:)?https?['"]/.test(source) && !caps.has('net.request') && !caps.has('net.download')) {
    notes.push('Warning: index.js seems to use the network, but net.request or net.download is not in requires.')
  }
}

/** Only what node needs: a draft is not handed this process's environment. */
function bareEnv(dir) {
  const keep = ['PATH', 'Path', 'SystemRoot', 'SYSTEMROOT', 'TEMP', 'TMP', 'TMPDIR', 'HOME', 'USERPROFILE']
  const env = Object.fromEntries(keep.filter((k) => process.env[k] !== undefined).map((k) => [k, process.env[k]]))
  return { ...env, ALEXIA_PLUGIN_DIR: dir }
}

function killTree(child) {
  if (process.platform === 'win32') {
    spawn('taskkill', ['/pid', String(child.pid), '/T', '/F'], { stdio: 'ignore', windowsHide: true }).on('error', () => child.kill())
    return
  }
  try {
    process.kill(-child.pid, 'SIGKILL')
  } catch {
    child.kill('SIGKILL')
  }
}

/** Run node to its end or `timeoutMs`, then take the whole tree down. */
function node(args, dir, timeoutMs) {
  return new Promise((done) => {
    const child = spawn(process.execPath, args, {
      cwd: dir,
      env: bareEnv(dir),
      windowsHide: true,
      detached: process.platform !== 'win32',
      stdio: ['ignore', 'pipe', 'pipe'],
    })
    let out = ''
    let late = false
    const take = (chunk) => (out = (out + chunk).slice(-20_000))
    child.stdout.on('data', take)
    child.stderr.on('data', take)
    const timer = setTimeout(() => {
      late = true
      killTree(child)
    }, timeoutMs)
    const end = (code) => {
      clearTimeout(timer)
      done({ code, out, late })
    }
    child.on('error', (error) => {
      out = error.message
      end(1)
    })
    child.on('close', end)
  })
}

/** A draft has no node_modules, so lend it the SDK this plugin uses, for the length of the run. */
async function withSdk(dir, run) {
  const modules = join(dir, 'node_modules')
  const sdk = resolve(dirname(createRequire(import.meta.url).resolve('@alexia/sdk')), '..', '..')
  const unlend = () => rmSync(modules, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 })
  unlend()
  mkdirSync(join(modules, '@alexia'), { recursive: true })
  symlinkSync(sdk, join(modules, '@alexia', 'sdk'), 'junction')
  try {
    return await run()
  } finally {
    // removes the link itself, never what it points at
    unlend()
  }
}

/**
 * `mayRun` is asked before any of the draft's code runs, and the default is no.
 * `ok` is true only when there is no problem, which needs the code to have run.
 */
export async function check(given, { mayRun = async () => false, timeoutMs = 60_000, repo = REPO } = {}) {
  const dir = resolve(given)
  const problems = []
  const notes = []

  const manifest = manifestProblems(dir, problems)
  if (manifest) {
    const requires = manifest.requires ?? []
    capabilityChecks(requires, repo, problems, notes)
    const source = read(join(dir, 'index.js'))
    if (source === null) problems.push('There is no index.js.')
    else sourceWarnings(source, new Set(requires.map((r) => r.cap)), notes)
  }

  const testDir = join(dir, 'test')
  const tests = existsSync(testDir) ? readdirSync(testDir).filter((f) => f.endsWith('.test.js')) : []
  if (tests.length === 0) problems.push('It has no tests: add test/<name>.test.js using node:test.')

  if (!(await mayRun())) {
    problems.push('Its tests and the conformance run were not run, because the owner did not say yes.')
    return { ok: false, problems, notes }
  }

  await withSdk(dir, async () => {
    if (tests.length > 0) {
      const run = await node(['--test', '--test-reporter=tap', ...tests.map((f) => `test/${f}`)], dir, timeoutMs)
      if (run.late) problems.push(`Its tests did not finish within ${Math.round(timeoutMs / 1000)} seconds.`)
      else if (run.code !== 0) {
        const failed = [...run.out.matchAll(/^\s*not ok \d+ - (.*)$/gm)].map((m) => m[1].trim())
        problems.push(`Its tests failed: ${failed.slice(0, 5).join(', ') || run.out.trim().slice(-500)}.`)
      }
    }

    const cli = join(repo, 'packages', 'conformance', 'dist', 'src', 'cli.js')
    if (!existsSync(cli)) notes.push('The conformance suite is not built here, so it was not run.')
    else if (manifest) {
      const run = await node([cli, dir, '--no-exercise'], dir, timeoutMs)
      if (run.late) problems.push('The conformance run did not finish in time.')
      else if (run.code !== 0) {
        const failed = run.out.split('\n').filter((line) => line.includes('FAIL')).map((line) => line.trim())
        problems.push(`The conformance run failed: ${failed.join('; ') || run.out.trim().slice(-500)}.`)
      }
    }
  })

  return { ok: problems.length === 0, problems, notes }
}
