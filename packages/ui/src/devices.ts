// SPDX-License-Identifier: AGPL-3.0-only

/**
 * The Devices page: this hub and every paired device as one quiet card each, with whether it
 * is reachable, its battery, load, memory, disk and GPU, and the phone's last place. Read-only;
 * the numbers are what the hub last saw (every 30 s). Plain DOM; every word from core is text.
 */

import { el } from './widgets.js'

interface Vitals {
  at?: number
  cpuPct?: number
  memUsed?: number
  memTotal?: number
  diskFree?: number
  diskTotal?: number
  battery?: { percent: number; charging: boolean }
  gpu?: { name: string; utilPct: number; memUsed: number; memTotal: number }
  idleMs?: number
  locked?: boolean
}

export interface Device {
  id: string
  name: string
  platform: string
  role: 'hub' | 'limb' | 'phone' | string
  reach: 'self' | 'direct' | 'relayed' | 'offline' | string
  lastSeen: number | null
  plugins: string[]
  vitals: Vitals | null
}

export interface Place {
  at: number
  lat: number
  lon: number
  staying?: boolean
}

const EVERY = 30_000
const MINUTE = 60_000
/** Readings older than this are said with their age. */
const STALE_MS = 2 * MINUTE
const SVG = 'http://www.w3.org/2000/svg'

/** *just now*, *4 min ago*, *2 h ago*, *3 d ago*. */
export function ago(at: number, now: number): string {
  const minutes = Math.max(0, Math.floor((now - at) / MINUTE))
  if (minutes < 1) return 'just now'
  if (minutes < 60) return `${String(minutes)} min ago`
  if (minutes < 24 * 60) return `${String(Math.floor(minutes / 60))} h ago`
  return `${String(Math.floor(minutes / (24 * 60)))} d ago`
}

/** Bytes as a person reads them: *9.1 GB*, *812 MB*, *1.2 TB*. */
export function bytes(n: number): string {
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  let i = 0
  let v = n
  while (v >= 1000 && i < units.length - 1) {
    v /= 1000
    i += 1
  }
  return `${v >= 100 || i === 0 ? String(Math.round(v)) : v.toFixed(1)} ${units[i] ?? 'B'}`
}

/** The status pill's word and tone. */
export function status(d: Device): { word: string; tone: 'on' | 'far' | 'off' } {
  if (d.reach === 'self') return { word: 'Hub', tone: 'on' }
  if (d.reach === 'direct') return { word: 'Online', tone: 'on' }
  if (d.reach === 'relayed') return { word: 'Via relay', tone: 'far' }
  return { word: 'Offline', tone: 'off' }
}

const KIND_WORDS: Record<string, string> = { windows: 'Windows', macos: 'macOS', ios: 'iPhone', linux: 'Linux' }

/** A small line drawing of the device: a phone, a laptop or a desktop screen. */
function glyph(d: Device): SVGSVGElement {
  const svg = document.createElementNS(SVG, 'svg')
  svg.setAttribute('viewBox', '0 0 24 24')
  svg.setAttribute('aria-hidden', 'true')
  svg.classList.add('device-glyph')
  const shape = (tag: string, attrs: Record<string, string>): void => {
    const made = document.createElementNS(SVG, tag)
    for (const [k, v] of Object.entries(attrs)) made.setAttribute(k, v)
    svg.append(made)
  }
  if (d.role === 'phone' || d.platform === 'ios') {
    shape('rect', { x: '7', y: '2.5', width: '10', height: '19', rx: '2.5' })
    shape('line', { x1: '10.5', y1: '18.5', x2: '13.5', y2: '18.5' })
  } else if (d.platform === 'macos') {
    shape('rect', { x: '4', y: '5', width: '16', height: '11', rx: '1.5' })
    shape('path', { d: 'M2 19h20' })
  } else {
    shape('rect', { x: '3', y: '4', width: '18', height: '12', rx: '1.5' })
    shape('path', { d: 'M9 20h6M12 16v4' })
  }
  return svg
}

/** One labelled bar: *CPU ▁▁▁ 12%*. `part` of 0..1; the bar is decoration, the words are the value. */
function meter(label: string, part: number, value: string, detail?: string): HTMLElement {
  const row = el('div', 'device-meter')
  const bar = el('div', 'device-bar')
  const fill = el('span')
  const clamped = Math.min(1, Math.max(0, part))
  fill.style.transform = `scaleX(${String(clamped)})`
  if (clamped >= 0.9) row.classList.add('high')
  bar.append(fill)
  bar.setAttribute('role', 'meter')
  bar.setAttribute('aria-label', label)
  bar.setAttribute('aria-valuemin', '0')
  bar.setAttribute('aria-valuemax', '100')
  bar.setAttribute('aria-valuenow', String(Math.round(clamped * 100)))
  const said = el('span', 'device-value', value)
  if (detail) said.title = detail
  row.append(el('span', 'device-label', label), bar, said)
  return row
}

function battery(b: { percent: number; charging: boolean }): HTMLElement {
  const made = el('span', 'device-battery')
  made.classList.toggle('low', b.percent <= 20 && !b.charging)
  const cell = el('span', 'device-cell')
  const level = el('span')
  level.style.transform = `scaleX(${String(Math.min(100, Math.max(0, b.percent)) / 100)})`
  cell.append(level)
  made.append(cell, el('span', undefined, `${String(b.percent)}%${b.charging ? ' · charging' : ''}`))
  return made
}

/** One device's card. `place` only for the phone. */
export function card(d: Device, place: Place | null, now: number, index: number): HTMLElement {
  const made = el('article', 'device')
  made.style.setProperty('--index', String(index))
  const { word, tone } = status(d)
  made.dataset.tone = tone

  const top = el('header', 'device-top')
  const names = el('div', 'device-names')
  names.append(el('h3', undefined, d.name))
  const kind = KIND_WORDS[d.platform] ?? d.platform
  names.append(el('p', 'device-kind', d.role === 'hub' ? `${kind} · this hub` : kind))
  const pill = el('span', 'device-status', word)
  top.append(glyph(d), names, pill)
  made.append(top)

  const v = d.vitals ?? {}
  const meters = el('div', 'device-meters')
  if (v.cpuPct !== undefined) meters.append(meter('CPU', v.cpuPct / 100, `${String(v.cpuPct)}%`))
  if (v.memUsed !== undefined && v.memTotal) {
    meters.append(meter('Memory', v.memUsed / v.memTotal, `${bytes(v.memUsed)} of ${bytes(v.memTotal)}`))
  }
  if (v.diskFree !== undefined && v.diskTotal) {
    meters.append(meter('Disk', 1 - v.diskFree / v.diskTotal, `${bytes(v.diskFree)} free`, `of ${bytes(v.diskTotal)}`))
  }
  if (v.gpu) {
    const g = v.gpu
    meters.append(meter('GPU', g.memUsed / g.memTotal, `${bytes(g.memUsed)} of ${bytes(g.memTotal)} · ${String(g.utilPct)}%`, g.name))
  }
  if (meters.childElementCount > 0) made.append(meters)

  const foot = el('footer', 'device-foot')
  if (v.battery) foot.append(battery(v.battery))
  if (place) {
    const link = el('a', 'device-place', `${place.lat.toFixed(3)}, ${place.lon.toFixed(3)}`)
    link.href = `https://www.openstreetmap.org/?mlat=${String(place.lat)}&mlon=${String(place.lon)}#map=16/${String(place.lat)}/${String(place.lon)}`
    link.target = '_blank'
    link.rel = 'noreferrer'
    link.title = 'Open on a map'
    foot.append(el('span', 'device-where', place.staying ? 'At' : 'Near'), link, el('span', 'device-age', ago(place.at, now)))
  }
  if (d.role !== 'phone' && d.reach !== 'self') {
    const count = d.plugins.length
    const said = el('span', 'device-plugins', count === 0 ? 'No plugins yet' : `${String(count)} ${count === 1 ? 'plugin' : 'plugins'}`)
    if (count > 0) said.title = d.plugins.join(', ')
    foot.append(said)
  }
  if (d.reach === 'offline') {
    foot.append(el('span', 'device-age', d.lastSeen ? `seen ${ago(d.lastSeen, now)}` : 'never seen'))
  } else if (v.at && now - v.at > STALE_MS) {
    foot.append(el('span', 'device-age', `read ${ago(v.at, now)}`))
  } else if (!d.vitals && d.role !== 'phone') {
    foot.append(el('span', 'device-age', 'No readings yet'))
  }
  if (foot.childElementCount > 0) made.append(foot)
  return made
}

export function mountDevices(section: HTMLElement, token: string): { refresh(): Promise<void> } {
  const heading = el('p', 'rail-label')
  heading.append(el('span', undefined, 'Devices'))
  const body = el('div', 'page-body')
  const said = el('p', 'hint')
  said.setAttribute('role', 'status')
  const grid = el('div', 'devices')
  body.append(grid, said)
  section.replaceChildren(heading, body)
  let first = true

  async function refresh(): Promise<void> {
    try {
      const answer = await fetch('/api/devices', { headers: { 'x-alexia-token': token } })
      const got = (await answer.json().catch(() => ({}))) as { devices?: Device[]; place?: Place | null; said?: string }
      if (!answer.ok) {
        said.textContent = typeof got.said === 'string' ? got.said : 'The devices could not be read.'
        return
      }
      said.textContent = ''
      const now = Date.now()
      const devices = got.devices ?? []
      grid.classList.toggle('arriving', first)
      first = false
      grid.replaceChildren(...devices.map((d, i) => card(d, d.role === 'phone' ? (got.place ?? null) : null, now, i)))
      if (devices.length <= 1) said.textContent = 'Only this hub so far. Pair a computer or the iPhone to see it here.'
    } catch {
      said.textContent = 'Alexia could not be reached.'
    }
  }

  const tick = (): void => {
    if (!section.isConnected) {
      clearInterval(timer)
      document.removeEventListener('visibilitychange', tick)
      return
    }
    if (document.visibilityState === 'visible') void refresh()
  }
  const timer = setInterval(tick, EVERY)
  document.addEventListener('visibilitychange', tick)
  void refresh()
  return { refresh }
}
