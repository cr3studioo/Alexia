// SPDX-License-Identifier: AGPL-3.0-only
import { existsSync, mkdtempSync, readFileSync, realpathSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, test } from 'vitest'
import { drafts, idFor } from '../drafts.js'

const fresh = () => drafts(realpathSync(mkdtempSync(join(tmpdir(), 'smith drafts '))))

test('scaffold_has_manifest_and_index', async () => {
  const d = fresh()
  const { id, dir } = await d.create('Dice roller', 'Rolls */ dice.')
  expect(id).toBe('dice-roller')
  expect(JSON.parse(readFileSync(join(dir, 'plugin.json'), 'utf8'))).toMatchObject({ id, name: 'Dice roller' })
  expect(d.read(id, 'index.js')).toContain('Dice roller')
  expect(d.read(id, 'index.js')).not.toContain('Rolls */')
  await expect(d.create('dice roller', 'again')).rejects.toThrow('already')
})

test('write_outside_allowed_files_refused', async () => {
  const d = fresh()
  const { id } = await d.create('dice roller', 'Rolls dice.')
  for (const file of ['package.json', 'other.js', 'test/a.js', 'skills/SKILL.md', 'node_modules/x/index.js']) {
    expect(() => d.write(id, file, 'x')).toThrow('Only')
  }
  expect(() => d.write(id, 'index.js', 'x'.repeat(200 * 1024 + 1))).toThrow('200 KiB')
  d.write(id, 'test/a.test.js', 'x')
  d.write(id, 'skills/roll/SKILL.md', 'y')
  expect(d.read(id, 'skills/roll/SKILL.md')).toBe('y')
})

test('dotdot_refused', async () => {
  const d = fresh()
  const { id } = await d.create('dice roller', 'Rolls dice.')
  for (const file of ['../index.js', 'test/../../x.test.js', 'C:/index.js', '/index.js', 'test\\a.test.js']) {
    expect(() => d.write(id, file, 'x')).toThrow('Only')
    expect(() => d.read(id, file)).toThrow('Only')
  }
  expect(() => d.remove('..')).toThrow('not a draft id')
})

test('id_made_hyphenated', () => {
  expect(idFor('Weather')).toBe('weather-plugin')
  expect(idFor('  3D  Print -- Helper!')).toBe('d-print-helper')
  expect(idFor('x'.repeat(60))).toBe(`${'x'.repeat(24)}-plugin`)
  expect(() => idFor('123')).toThrow('letters')
})

test('zip_contains_draft', async () => {
  const d = fresh()
  const { id, dir } = await d.create('dice roller', 'Rolls dice.')
  const path = d.zip(id)
  const bytes = readFileSync(path)
  expect(bytes.readUInt32LE(0)).toBe(0x04034b50)
  for (const file of ['plugin.json', 'index.js', 'README.md']) expect(bytes.includes(`${id}/${file}`)).toBe(true)
  expect(bytes.includes(readFileSync(join(dir, 'index.js')))).toBe(true)
  // the end record counts the four template files
  expect(bytes.readUInt16LE(bytes.length - 12)).toBe(4)
  d.remove(id)
  expect(existsSync(path)).toBe(false)
  expect(d.list()).toEqual([])
})
