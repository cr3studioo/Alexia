// SPDX-License-Identifier: AGPL-3.0-only
import { spawn } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { basename, dirname, join } from 'node:path'
import { createInterface } from 'node:readline'
import { fileURLToPath } from 'node:url'
import { assert, test } from './harness.js'

const dir = join(dirname(fileURLToPath(import.meta.url)), '..')
const manifest = JSON.parse(readFileSync(join(dir, 'plugin.json'), 'utf8'))
const PROVIDES = ['location.record', 'location.history']
const REQUIRES = ['fs.own_dir']

/** The tools of the plugin as the host sees them: started as its entry point and asked over stdio. */
async function listTools() {
  const child = spawn(process.execPath, ['index.js'], { cwd: dir, stdio: ['pipe', 'pipe', 'pipe'], env: { ...process.env, ALEXIA_PLUGIN_DIR: dir } })
  let said = ''
  child.stderr.on('data', (chunk) => (said += String(chunk)))
  const waiting = new Map()
  createInterface({ input: child.stdout }).on('line', (line) => {
    const message = JSON.parse(line)
    // A request from the plugin has its own ids, so only answers are matched to ours.
    if (message.method === undefined) waiting.get(message.id)?.resolve(message)
  })
  child.on('exit', () => {
    for (const { reject } of waiting.values()) reject(new Error(`the plugin stopped: ${said}`))
  })
  const send = (message) => child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', ...message })}\n`)
  const ask = (id, method, params) =>
    new Promise((resolve, reject) => {
      waiting.set(id, { resolve, reject })
      send({ id, method, params })
    })
  try {
    await ask(1, 'initialize', { protocolVersion: '2025-11-25', capabilities: {}, clientInfo: { name: 'test', version: '1' } })
    send({ method: 'notifications/initialized' })
    return (await ask(2, 'tools/list', {})).result.tools
  } finally {
    child.kill()
  }
}

test('the manifest parses, and its id is the folder name', () => {
  assert.equal(manifest.id, basename(dir))
  assert.equal(manifest.id, 'place-log')
  assert.equal(manifest.manifest_version, 1)
  assert.equal(manifest.alexia_protocol, 7)
  assert.equal(manifest.lifetime, 'lazy')
})

test('provides and requires match the plan, and every requirement says why', () => {
  assert.deepEqual(manifest.provides, PROVIDES)
  assert.deepEqual(
    manifest.requires.map((r) => r.cap),
    REQUIRES,
  )
  for (const r of manifest.requires) assert.ok(r.why.length > 0 && r.why.length <= 120)
  assert.deepEqual(manifest.storage, { namespace: 'place-log', tables: ['points'] })
})

test('the keep_days setting is as specified', () => {
  const days = manifest.settings.find((s) => s.key === 'keep_days')
  assert.equal(days.type, 'choice')
  assert.equal(days.default, '365')
  assert.deepEqual(
    days.options.map((o) => o.value),
    ['30', '90', '365', '0'],
  )
})

test('index.js imports without throwing and says who it is', async () => {
  process.env.ALEXIA_PLUGIN_DIR = dir
  const { default: alexia } = await import('../index.js')
  assert.equal(alexia.manifest.id, manifest.id)
})

test('every_declared_capability_is_bound_once_and_the_feed_is_hub_only', { timeout: 60_000 }, async () => {
  const tools = await listTools()
  const bound = tools.flatMap((tool) => (tool._meta?.['alexia/provides'] ?? []).map((cap) => ({ cap, tool })))
  assert.deepEqual(bound.map(({ cap }) => cap).sort(), [...manifest.provides].sort())
  for (const { cap, tool } of bound) {
    assert.equal(tool.name, cap.replace('.', '_'))
    assert.equal(tool._meta['alexia/hub-only'] === true, cap === 'location.record')
  }
})
