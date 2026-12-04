// SPDX-License-Identifier: AGPL-3.0-only
import { existsSync, lstatSync, mkdirSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, join, relative, sep } from 'node:path'
import { crc32 } from 'node:zlib'

/** The drafts, kept in a folder of this plugin's own. Nothing here writes anywhere else. */

const ID = /^(?=.{3,31}$)[a-z][a-z0-9]*(?:-[a-z0-9]+)*$/
const WRITABLE = /^(?:plugin\.json|index\.js|README\.md|test\/[\w.-]+\.test\.js|skills\/[a-z0-9-]+\/SKILL\.md)$/
const LIMIT = 200 * 1024
const TEMPLATE = new URL('../../packages/create-plugin/dist/src/index.js', import.meta.url)

/** A hyphenated id from a name (D-P7-13): a single plain word gets `-plugin`. */
export function idFor(name) {
  let id = String(name ?? '')
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^[^a-z]+|-+$/g, '')
  if (id === '') throw new Error('Give the plugin a name with some letters in it.')
  if (!id.includes('-')) id = `${id.slice(0, 24)}-plugin`
  return id.slice(0, 31).replace(/-+$/, '')
}

// The template puts both inside a comment and a string of index.js, so neither may end one.
const oneLine = (text) =>
  String(text ?? '')
    .replace(/\*\/|[`\\]|\$\{/g, ' ')
    .replace(/\s+/g, ' ')
    .trim()

/** Plain files only: a link is never followed out of a draft. */
function files(dir, under = '') {
  return readdirSync(join(dir, under), { withFileTypes: true }).flatMap((entry) => {
    const path = under ? `${under}/${entry.name}` : entry.name
    if (entry.isDirectory()) return entry.name === 'node_modules' ? [] : files(dir, path)
    return entry.isFile() ? [path] : []
  })
}

export function drafts(ownDir) {
  const root = join(ownDir, 'drafts')
  const zips = join(ownDir, 'zips')

  function folder(id) {
    if (!ID.test(String(id))) throw new Error(`${String(id)} is not a draft id.`)
    return join(root, id)
  }

  function existing(id) {
    const dir = folder(id)
    if (!lstatSync(dir, { throwIfNoEntry: false })?.isDirectory()) throw new Error(`There is no draft called ${id}.`)
    return dir
  }

  /** The path of one allowed file, refused when a link on the way would leave the draft. */
  function inside(id, file) {
    if (typeof file !== 'string' || file.includes('..') || !WRITABLE.test(file)) {
      throw new Error('Only plugin.json, index.js, README.md, test/*.test.js and skills/*/SKILL.md can be used.')
    }
    const dir = existing(id)
    const path = join(dir, file)
    let near = path
    while (!lstatSync(near, { throwIfNoEntry: false })) near = dirname(near)
    const rel = relative(realpathSync(dir), realpathSync(near))
    if (rel === '..' || rel.startsWith(`..${sep}`) || lstatSync(near).isSymbolicLink()) {
      throw new Error(`${file} leads outside the draft.`)
    }
    return path
  }

  return {
    dir: existing,

    async create(name, summary) {
      const id = idFor(name)
      const dir = folder(id)
      if (existsSync(dir)) throw new Error(`There is already a draft called ${id}.`)
      const { scaffold } = await import(TEMPLATE.href)
      mkdirSync(root, { recursive: true })
      scaffold(dir, {
        id,
        name: oneLine(name),
        summary: oneLine(summary) || 'Does one useful thing.',
        tool: 'do_something',
        license: 'Apache-2.0',
      })
      return { id, dir }
    },

    write(id, file, text) {
      const path = inside(id, file)
      if (typeof text !== 'string') throw new Error('There was no text.')
      if (Buffer.byteLength(text) > LIMIT) throw new Error('A file can be at most 200 KiB.')
      mkdirSync(dirname(path), { recursive: true })
      writeFileSync(path, text)
    },

    read(id, file) {
      const path = inside(id, file)
      const info = lstatSync(path, { throwIfNoEntry: false })
      if (!info?.isFile()) throw new Error(`${id} has no ${file}.`)
      if (info.size > LIMIT) throw new Error(`${file} is over 200 KiB.`)
      return readFileSync(path, 'utf8')
    },

    list() {
      if (!existsSync(root)) return []
      return readdirSync(root, { withFileTypes: true })
        .filter((entry) => entry.isDirectory() && ID.test(entry.name))
        .map(({ name: id }) => ({ id, files: files(join(root, id)) }))
    },

    remove(id) {
      rmSync(existing(id), { recursive: true, force: true, maxRetries: 10, retryDelay: 200 })
      rmSync(join(zips, `${id}.zip`), { force: true })
    },

    zip(id) {
      const dir = existing(id)
      const path = join(zips, `${id}.zip`)
      mkdirSync(zips, { recursive: true })
      writeFileSync(path, zipStored(files(dir).map((file) => [`${id}/${file}`, readFileSync(join(dir, file))])))
      return path
    },
  }
}

/** A ZIP of stored (uncompressed) entries. A plugin cannot import another's, so it has its own. */
function zipStored(parts) {
  const bodies = []
  const directory = []
  let at = 0
  for (const [name, body] of parts) {
    const named = Buffer.from(name, 'utf8')
    // version, UTF-8 name flag, method 0, 1 January 1980, checksum, both sizes, name length
    const shared = Buffer.alloc(26)
    shared.writeUInt16LE(20, 0)
    shared.writeUInt16LE(0x0800, 2)
    shared.writeUInt16LE(0x0021, 8)
    shared.writeUInt32LE(crc32(body), 10)
    shared.writeUInt32LE(body.length, 14)
    shared.writeUInt32LE(body.length, 18)
    shared.writeUInt16LE(named.length, 22)

    const local = Buffer.alloc(30)
    local.writeUInt32LE(0x04034b50, 0)
    shared.copy(local, 4)

    const entry = Buffer.alloc(46)
    entry.writeUInt32LE(0x02014b50, 0)
    entry.writeUInt16LE(20, 4)
    shared.copy(entry, 6)
    entry.writeUInt32LE(at, 42)

    bodies.push(local, named, body)
    directory.push(entry, named)
    at += local.length + named.length + body.length
  }
  const listing = Buffer.concat(directory)
  const end = Buffer.alloc(22)
  end.writeUInt32LE(0x06054b50, 0)
  end.writeUInt16LE(parts.length, 8)
  end.writeUInt16LE(parts.length, 10)
  end.writeUInt32LE(listing.length, 12)
  end.writeUInt32LE(at, 16)
  return Buffer.concat([...bodies, listing, end])
}
