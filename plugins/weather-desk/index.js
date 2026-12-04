// SPDX-License-Identifier: AGPL-3.0-only
import { realpathSync } from 'node:fs'
import { pathToFileURL } from 'node:url'
import { fromJsonSchema, log, plugin } from '@alexia/sdk'
import { describe, forecast, geocode, round } from './meteo.js'
import { rain, suggestions, temp } from './suggest.js'

/**
 * Weather: Open-Meteo for the owner's home or any place. Coordinates are private: never logged.
 * It only starts serving when run as the entry point.
 */

const HOUR = 3_600_000
const alexia = plugin()

/** The place the owner spent longest at in the last 30 days, from whatever keeps a location history. */
async function usualPlace() {
  const to = Date.now()
  const result = await alexia.capability('location.history', { from: to - 30 * 24 * HOUR, to, limit: 500 })
  if (result.isError) return undefined
  const { visits = [], points = [] } = result.structuredContent ?? {}
  const spent = new Map()
  const add = (p, weight) => {
    const key = `${round(p.lat)},${round(p.lon)}`
    spent.set(key, (spent.get(key) ?? 0) + weight)
  }
  for (const v of visits) add(v, (v.to ?? to) - v.from)
  if (!visits.length) for (const p of points) add(p, 1)
  const best = [...spent].sort((a, b) => b[1] - a[1])[0]
  if (!best) return undefined
  const [lat, lon] = best[0].split(',').map(Number)
  return { name: 'where you usually are', lat, lon }
}

/** Home: the coordinates set, else the name looked up once, else where the owner usually is. */
async function homePlace(settings) {
  const name = String(settings.home ?? '').trim()
  if (typeof settings.home_lat === 'number' && typeof settings.home_lon === 'number') {
    return { name: name || 'home', lat: settings.home_lat, lon: settings.home_lon }
  }
  if (!name) return usualPlace().catch(() => undefined)
  // A plugin may not write the owner's settings, so the looked-up coordinates are kept here.
  const kept = await alexia.storage.get('home')
  if (kept?.query === name) return kept.place
  const place = await geocode(name)
  if (place) await alexia.storage.set('home', { query: name, place })
  return place
}

/** Four days for a rounded position, kept for an hour. */
async function cached(lat, lon) {
  const key = `${round(lat)},${round(lon)}`
  const now = Date.now()
  const cache = (await alexia.storage.get('cache')) ?? {}
  let entry = cache[key]
  if (!entry || now - entry.at >= HOUR) {
    entry = { at: now, data: await forecast(lat, lon, 96) }
    // At most four places, to stay well under the 64 KB a kept value may be.
    const others = Object.entries(cache).filter(([k, v]) => k !== key && now - v.at < HOUR).slice(-3)
    await alexia.storage.set('cache', { ...Object.fromEntries(others), [key]: entry })
  }
  return { ...entry.data, hours: entry.data.hours.filter((h) => h.at > now - HOUR) }
}

const offsetOf = (args) => args.tz_offset_min ?? -new Date(args.now ?? Date.now()).getTimezoneOffset()
const reply = (text, structuredContent) => ({ content: [{ type: 'text', text }], structuredContent })
const refuse = (text) => ({ isError: true, content: [{ type: 'text', text }] })

const RO = { readOnlyHint: true, destructiveHint: false, openWorldHint: true }
const clockArgs = { now: { type: 'number' }, tz_offset_min: { type: 'number' } }

alexia.tool(
  'forecast',
  {
    description: 'The weather forecast, hourly and daily, for a place name, coordinates, or (with neither) the owner’s home.',
    inputSchema: fromJsonSchema({
      type: 'object',
      properties: {
        place: { type: 'string', maxLength: 200 },
        lat: { type: 'number', minimum: -90, maximum: 90 },
        lon: { type: 'number', minimum: -180, maximum: 180 },
        hours: { type: 'integer', minimum: 1, maximum: 72 },
      },
    }),
    annotations: RO,
    _meta: { 'alexia/provides': ['weather.forecast'] },
  },
  async ({ place, lat, lon, hours = 24 } = {}) => {
    try {
      const settings = await alexia.settings()
      let where
      if (typeof lat === 'number' && typeof lon === 'number') where = { name: place ?? `${round(lat)}, ${round(lon)}`, lat, lon }
      else if (place) where = await geocode(place)
      else where = await homePlace(settings)
      if (!where) return refuse(place ? `I don't know a place called ${place}.` : "I don't know where home is. Set it in the Weather settings.")
      const data = await cached(where.lat, where.lon)
      const next = data.hours.slice(0, hours)
      const lines = [
        ...data.daily.map((d) => `${d.date}: ${temp(d.minC, settings.units)} to ${temp(d.maxC, settings.units)}, rain ${rain(d.rainMm, settings.units)}`),
        ...next.map((h) => `${new Date(h.at).toISOString()}: ${temp(h.tempC, settings.units)}, ${describe(h.code)}, rain ${h.rainChance}%`),
      ]
      return reply(`${where.name}\n${lines.join('\n')}`, { place: where.name, hours: next, daily: data.daily })
    } catch (error) {
      return refuse(error.message)
    }
  },
)

alexia.tool(
  'brief_section',
  {
    description: 'Today’s weather as one section of the morning brief.',
    inputSchema: fromJsonSchema({ type: 'object', properties: { kind: { type: 'string' }, ...clockArgs }, required: ['kind'] }),
    annotations: RO,
    _meta: { 'alexia/provides': ['brief.section'] },
  },
  async (args) => {
    const nothing = reply('', { title: 'Weather', text: '' })
    if (args.kind !== 'morning') return nothing
    try {
      const settings = await alexia.settings()
      const home = await homePlace(settings)
      if (!home) return nothing
      const data = await cached(home.lat, home.lon)
      const tz = offsetOf(args)
      const iso = (ms) => new Date(ms + tz * 60_000).toISOString()
      const today = iso(args.now ?? Date.now()).slice(0, 10)
      const day = data.daily.find((d) => d.date === today)
      const hours = data.hours.filter((h) => iso(h.at).startsWith(today))
      if (!day || !hours.length) return nothing
      const noon = hours.find((h) => iso(h.at).slice(11, 13) >= '12') ?? hours[0]
      const wettest = hours.reduce((a, b) => (b.rainChance > a.rainChance ? b : a))
      const text =
        `Weather: ${temp(day.minC, settings.units)} to ${temp(day.maxC, settings.units)}, ${describe(noon.code)}, ` +
        `rain ${rain(day.rainMm, settings.units)} (${wettest.rainChance}% around ${iso(wettest.at).slice(11, 16)})`
      return reply(text, { title: 'Weather', text })
    } catch (error) {
      log.warn(`No weather for the brief: ${error.name}`)
      return nothing
    }
  },
)

alexia.tool(
  'notice_items',
  {
    description: 'Weather that changes the owner’s plans: umbrella, frost, heat, storms, a good weekend morning.',
    inputSchema: fromJsonSchema({ type: 'object', properties: { horizon_days: { type: 'number' }, ...clockArgs } }),
    annotations: RO,
    _meta: { 'alexia/provides': ['notice.items'] },
  },
  async (args = {}) => {
    const none = reply('Nothing about the weather.', { items: [] })
    try {
      const settings = await alexia.settings()
      if (settings.suggest === false) return none
      const home = await homePlace(settings)
      if (!home) return none
      const forecastNow = await cached(home.lat, home.lon)
      const now = args.now ?? Date.now()
      let events = []
      try {
        const result = await alexia.capability('calendar.events', { from: new Date(now).toISOString(), to: new Date(now + 48 * HOUR).toISOString() })
        if (!result.isError) events = result.structuredContent?.events ?? []
      } catch {
        // No calendar here: the other suggestions still stand.
      }
      const done = (await alexia.storage.get('done')) ?? []
      const items = suggestions({ forecast: forecastNow, events, now, tz: offsetOf(args), units: settings.units }).filter((i) => !done.includes(i.key))
      return items.length ? reply(items.map((i) => i.text).join('\n'), { items }) : none
    } catch (error) {
      log.warn(`No weather suggestions: ${error.name}`)
      return none
    }
  },
)

alexia.tool(
  'notice_done',
  {
    description: 'The owner is done with a weather suggestion; do not say it again.',
    inputSchema: fromJsonSchema({ type: 'object', properties: { key: { type: 'string' } }, required: ['key'] }),
    annotations: { readOnlyHint: false, destructiveHint: false, idempotentHint: true, openWorldHint: false },
    _meta: { 'alexia/provides': ['notice.done'] },
  },
  async ({ key }) => {
    const closed = key.startsWith('weather:')
    if (closed) {
      const done = (await alexia.storage.get('done')) ?? []
      await alexia.storage.set('done', [...done.filter((k) => k !== key), key].slice(-100))
    }
    return reply(closed ? 'Done.' : 'Not a weather suggestion.', { closed })
  },
)

if (isEntry()) {
  await alexia.start()
  log.info(`${alexia.manifest.name} is ready`)
}

/** True when run as the entry point (argv[1] resolved through links, as Node resolves import.meta.url). */
function isEntry() {
  if (!process.argv[1]) return false
  try {
    return import.meta.url === pathToFileURL(realpathSync(process.argv[1])).href
  } catch {
    return false
  }
}

export default alexia
