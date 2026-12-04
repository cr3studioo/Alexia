// @vitest-environment happy-dom
// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, beforeEach, expect, test, vi } from 'vitest'
import { lastWords, mountAutomations, nextWords, type Automation } from '../src/automations.js'

const items: Automation[] = [
  { kind: 'hook', id: 'build', title: 'build: say so', when: 'when it is called', next: null, last: null },
  { kind: 'job', id: '1', title: 'Check the portal', when: 'every day at 08:00', next: Date.now() + 3_600_000, last: { at: Date.now() - 7_200_000, outcome: 'ok' } },
  { kind: 'watch', id: '2', title: 'Tell me', when: 'when page.text changes', next: null, last: null },
]
const SECRET = ['s3cr', 'et-value'].join('')

let sent: { path: string; body: unknown }[] = []
let reads = 0
beforeEach(() => {
  sent = []
  reads = 0
  vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval'] })
  document.body.replaceChildren()
  vi.stubGlobal('fetch', async (path: string, init?: { body?: string }) => {
    if (init?.body === undefined) {
      reads++
      return new Response(JSON.stringify({ items, paused: true }))
    }
    sent.push({ path, body: JSON.parse(init.body) as unknown })
    return new Response(JSON.stringify({ ok: true, secret: SECRET, url: 'http://127.0.0.1:1/hook/new' }))
  })
})
afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

async function mount() {
  const section = document.createElement('section')
  document.body.append(section)
  const view = mountAutomations(section, 'token')
  await vi.waitFor(() => expect(section.querySelector('[data-kind]')).not.toBeNull())
  return { section, view }
}
const press = (root: ParentNode, label: string): void => {
  const found = [...root.querySelectorAll('button')].find((b) => b.textContent === label)
  expect(found, label).toBeDefined()
  found!.click()
}

test('groups_by_kind', async () => {
  const { section } = await mount()
  expect([...section.querySelectorAll<HTMLElement>('[data-kind]')].map((g) => g.dataset.kind)).toEqual(['job', 'watch', 'hook'])
  expect(section.querySelector('[data-kind="job"]')!.textContent).toContain('ran 2 h ago: done')
  expect(section.textContent).toContain('Everything is paused')
  const hook = section.querySelector('[data-kind="hook"]')!
  expect([...hook.querySelectorAll('button')].map((b) => b.textContent)).toEqual(['Delete'])
  const noon = new Date(2026, 2, 4, 12, 0).getTime()
  expect(nextWords(new Date(2026, 2, 5, 8, 0).getTime(), noon)).toBe('tomorrow at 8:00')
  expect(lastWords({ at: noon, outcome: 'called' }, noon)).toBe('called just now')
})

test('delete_confirms', async () => {
  const { section } = await mount()
  const job = section.querySelector('[data-kind="job"]')!
  press(job, 'Delete')
  expect(sent).toEqual([])
  press(job, 'Keep it')
  expect(sent).toEqual([])
  press(job, 'Delete')
  press(job, 'Yes, delete')
  await vi.waitFor(() => expect(sent).toEqual([{ path: '/api/automations/job/1', body: { action: 'delete', confirm: true } }]))
})

test('secret_shown_once', async () => {
  const { section, view } = await mount()
  section.querySelector('input')!.value = 'new'
  section.querySelector('textarea')!.value = 'Say so'
  press(section, 'Add a hook')
  await vi.waitFor(() => expect(section.textContent).toContain(SECRET))
  expect(sent[0]).toEqual({ path: '/v1/hooks', body: { add: { name: 'new', prompt: 'Say so' }, confirm: true } })
  await view.refresh()
  expect(section.textContent!.split(SECRET).length - 1).toBe(1)
  press(section, 'Done')
  await view.refresh()
  expect(section.textContent).not.toContain(SECRET)
})

test('refreshes_every_30_s', async () => {
  await mount()
  expect(reads).toBe(1)
  await vi.advanceTimersByTimeAsync(30_000)
  expect(reads).toBe(2)
})

test('stops_when_removed', async () => {
  const { section } = await mount()
  section.remove()
  await vi.advanceTimersByTimeAsync(90_000)
  expect(reads).toBe(1)
  expect(vi.getTimerCount()).toBe(0)
})

test('secret_survives_refresh', async () => {
  const { section } = await mount()
  section.querySelector('input')!.value = 'new'
  section.querySelector('textarea')!.value = 'Say so'
  press(section, 'Add a hook')
  await vi.waitFor(() => expect(section.textContent).toContain(SECRET))
  const before = reads
  await vi.advanceTimersByTimeAsync(30_000)
  expect(reads).toBeGreaterThan(before)
  expect(section.textContent).toContain(SECRET)
})
