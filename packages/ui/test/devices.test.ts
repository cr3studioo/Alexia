// @vitest-environment happy-dom
// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { ago, bytes, card, status, type Device } from '../src/devices.js'

const NOW = 1_800_000_000_000
const pc: Device = {
  id: 'hub',
  name: 'WINDOWSPC',
  platform: 'windows',
  role: 'hub',
  reach: 'self',
  lastSeen: NOW,
  plugins: [],
  vitals: {
    at: NOW,
    cpuPct: 12,
    memUsed: 17_000_000_000,
    memTotal: 34_000_000_000,
    diskFree: 640_000_000_000,
    diskTotal: 1_000_000_000_000,
    gpu: { name: 'NVIDIA GeForce RTX 4060 Ti', utilPct: 95, memUsed: 7_900_000_000, memTotal: 8_000_000_000 },
  },
}

test('numbers read the way a person says them', () => {
  expect(bytes(17_000_000_000)).toBe('17.0 GB')
  expect(bytes(640_000_000_000)).toBe('640 GB')
  expect(bytes(812)).toBe('812 B')
  expect(ago(NOW - 30_000, NOW)).toBe('just now')
  expect(ago(NOW - 4 * 60_000, NOW)).toBe('4 min ago')
  expect(ago(NOW - 3 * 3_600_000, NOW)).toBe('3 h ago')
  expect(status({ ...pc, reach: 'relayed' }).word).toBe('Via relay')
  expect(status({ ...pc, reach: 'offline' }).tone).toBe('off')
})

test('a hub card shows its meters, and a nearly full one stands out', () => {
  const made = card(pc, null, NOW, 0)
  const labels = [...made.querySelectorAll('.device-label')].map((l) => l.textContent)
  expect(labels).toEqual(['CPU', 'Memory', 'Disk', 'GPU'])
  expect(made.querySelector('.device-status')?.textContent).toBe('Hub')
  expect(made.querySelectorAll('.device-meter.high')).toHaveLength(1) // the GPU at 99 %
  expect(made.querySelector('.device-plugins')).toBeNull() // the hub's own plugins are not counted here
})

test('a phone shows its battery and place; an offline Mac says when it was seen', () => {
  const phone: Device = { ...pc, id: 'iphone', name: 'iPhone', platform: 'ios', role: 'phone', reach: 'direct', vitals: { battery: { percent: 15, charging: false } } }
  const made = card(phone, { at: NOW - 5 * 60_000, lat: 50.0761, lon: 14.4378 }, NOW, 1)
  expect(made.querySelector('.device-battery.low')).not.toBeNull()
  expect(made.querySelector('.device-place')?.textContent).toBe('50.076, 14.438')
  expect(made.textContent).toContain('5 min ago')
  const mac: Device = { ...pc, id: 'mac', name: 'MacBook Air', platform: 'macos', role: 'limb', reach: 'offline', lastSeen: NOW - 2 * 3_600_000, plugins: ['computer'], vitals: null }
  const off = card(mac, null, NOW, 2)
  expect(off.dataset.tone).toBe('off')
  expect(off.textContent).toContain('seen 2 h ago')
  expect(off.querySelector('.device-plugins')?.textContent).toBe('1 plugin')
})
