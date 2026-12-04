// SPDX-License-Identifier: AGPL-3.0-only

/**
 * The Automations page (EX-07): everything that runs on its own, grouped by kind, with what it
 * did last and when it runs next. Plain DOM; every word from core goes in as text.
 */

import { copyText } from './chat.js'
import { el } from './widgets.js'

export interface Automation {
  kind: 'job' | 'watch' | 'hook'
  id: string
  title: string
  when: string
  next: number | null
  last: { at: number; outcome: string } | null
}

const GROUPS = [
  ['job', 'Scheduled jobs and reminders'],
  ['watch', 'Watches'],
  ['hook', 'Incoming hooks'],
] as const

const MINUTE = 60_000
const EVERY = 30_000

const clock = (d: Date): string => `${String(d.getHours())}:${String(d.getMinutes()).padStart(2, '0')}`

/** A coming time as a person says it: *today at 8:00*, *tomorrow at 8:00*, *5 Mar at 8:00*. */
export function nextWords(at: number, now: number): string {
  const d = new Date(at)
  const days = Math.round((new Date(at).setHours(0, 0, 0, 0) - new Date(now).setHours(0, 0, 0, 0)) / (24 * 60 * MINUTE))
  const day = days <= 0 ? 'today' : days === 1 ? 'tomorrow' : d.toLocaleDateString('en-GB', { day: 'numeric', month: 'short' })
  return `${day} at ${clock(d)}`
}

/** *ran 2 h ago: done*. */
export function lastWords(last: { at: number; outcome: string }, now: number): string {
  const minutes = Math.max(0, Math.floor((now - last.at) / MINUTE))
  const ago =
    minutes < 1 ? 'just now'
    : minutes < 60 ? `${String(minutes)} min ago`
    : minutes < 24 * 60 ? `${String(Math.floor(minutes / 60))} h ago`
    : `${String(Math.floor(minutes / (24 * 60)))} d ago`
  if (last.outcome === 'called') return `called ${ago}`
  return `ran ${ago}: ${last.outcome === 'ok' ? 'done' : last.outcome}`
}

const button = (label: string, act: () => void): HTMLButtonElement => {
  const made = el('button', 'quiet-button', label)
  made.type = 'button'
  made.addEventListener('click', act)
  return made
}

export function mountAutomations(section: HTMLElement, token: string): { refresh(): Promise<void> } {
  const heading = el('p', 'rail-label')
  heading.append(el('span', undefined, 'Automations'))
  const body = el('div', 'page-body')
  const said = el('p', 'hint')
  said.setAttribute('role', 'status')
  const list = el('div')
  const shown = el('div')
  body.append(said, list, adding(), shown)
  section.replaceChildren(heading, body)

  /** A request to core: the answer, or undefined with core's sentence shown. */
  async function call(path: string, send?: unknown): Promise<Record<string, unknown> | undefined> {
    try {
      const answer = await fetch(path, {
        ...(send !== undefined && { method: 'POST', body: JSON.stringify(send) }),
        headers: { 'content-type': 'application/json', 'x-alexia-token': token },
      })
      const got = (await answer.json().catch(() => ({}))) as Record<string, unknown>
      if (answer.ok) return got
      said.textContent = typeof got.said === 'string' ? got.said : 'That did not work.'
    } catch {
      said.textContent = 'Alexia could not be reached.'
    }
    return undefined
  }

  async function refresh(): Promise<void> {
    const got = await call('/api/automations')
    if (!got) return
    const items = (got.items ?? []) as Automation[]
    const now = Date.now()
    const focused = list.contains(document.activeElement) ? (document.activeElement as HTMLElement) : undefined
    const had = focused && [focused.closest<HTMLElement>('.automation')?.dataset.key, focused.textContent]
    list.replaceChildren()
    if (got.paused === true) list.append(el('p', 'hint', 'Everything is paused: nothing runs on its own until you resume.'))
    if (items.length === 0) list.append(el('p', 'nothing', 'Nothing runs on its own yet.'))
    for (const [kind, title] of GROUPS) {
      const mine = items.filter((one) => one.kind === kind)
      if (mine.length === 0) continue
      const group = el('section')
      group.dataset.kind = kind
      group.append(el('h3', undefined, title), ...mine.map((one) => row(one, now)))
      list.append(group)
    }
    if (!had) return
    const again = [...list.querySelectorAll('button')].find(
      (b) => b.closest<HTMLElement>('.automation')?.dataset.key === had[0] && b.textContent === had[1],
    )
    again?.focus()
  }

  function row(one: Automation, now: number): HTMLElement {
    const made = el('div', 'automation')
    made.dataset.key = `${one.kind}/${one.id}`
    const times = [one.when]
    if (one.next !== null) times.push(`next ${nextWords(one.next, now)}`)
    times.push(one.last ? lastWords(one.last, now) : 'not run yet')
    const actions = el('div', 'row')
    const path = `/api/automations/${one.kind}/${encodeURIComponent(one.id)}`
    const act = async (action: string, done: string): Promise<void> => {
      said.textContent = ''
      if (!(await call(path, { action, ...(action === 'delete' && { confirm: true }) }))) return
      said.textContent = done
      await refresh()
    }
    if (one.kind !== 'hook') {
      const run = button('Run now', () => {
        run.disabled = true
        void act('run_now', 'Started.').finally(() => (run.disabled = false))
      })
      actions.append(run)
    }
    const remove = button('Delete', () => {
      remove.hidden = true
      const ask = el('div', 'confirm')
      ask.append(
        el('p', undefined, `Delete “${one.title}”? This cannot be undone.`),
        button('Yes, delete', () => {
          ask.remove()
          void act('delete', 'Deleted.').finally(() => (remove.hidden = false))
        }),
        button('Keep it', () => {
          ask.remove()
          remove.hidden = false
        }),
      )
      made.append(ask)
    })
    actions.append(remove)
    made.append(el('p', undefined, one.title), el('p', 'hint', times.join(' · ')), actions)
    return made
  }

  /** *Add a hook*: its secret and address are shown once, here, until put away. */
  function adding(): HTMLElement {
    const form = el('form')
    const name = el('input')
    name.name = 'name'
    name.placeholder = 'build-done'
    name.setAttribute('aria-label', 'Hook name')
    const prompt = el('textarea')
    prompt.name = 'prompt'
    prompt.placeholder = 'What should she do when it is called?'
    prompt.setAttribute('aria-label', 'Hook instruction')
    const add = el('button', 'quiet-button', 'Add a hook')
    add.type = 'submit'
    form.append(el('p', 'hint', 'Whoever holds a hook’s secret can start this work from a program on this computer.'), name, prompt, add)
    form.addEventListener('submit', (event) => {
      event.preventDefault()
      if (add.disabled) return
      add.disabled = true
      said.textContent = ''
      void call('/v1/hooks', { add: { name: name.value.trim(), prompt: prompt.value }, confirm: true })
        .then(async (got) => {
          if (!got) return
          form.reset()
          showOnce(String(got.url), String(got.secret))
          await refresh()
        })
        .finally(() => (add.disabled = false))
    })
    return form
  }

  function showOnce(url: string, secret: string): void {
    const box = el('div', 'confirm')
    box.append(el('p', undefined, 'Copy these now. The secret is not shown again. Send it in the X-Alexia-Secret header.'))
    for (const [what, value] of [['Address', url], ['Secret', secret]] as const) {
      const line = el('p')
      const copy = button(`Copy ${what.toLowerCase()}`, () => {
        void copyText(value).then((ok) => (copy.textContent = ok ? 'Copied' : 'Select it and copy'))
      })
      line.append(el('span', undefined, `${what}: `), el('code', undefined, value), copy)
      box.append(line)
    }
    box.append(button('Done', () => box.remove()))
    shown.append(box)
  }

  /** The refresh nobody asked for: it must not take an open delete question away. */
  const tick = (): void => {
    if (!section.isConnected) {
      clearInterval(timer)
      document.removeEventListener('visibilitychange', tick)
      return
    }
    if (document.visibilityState === 'visible' && !list.querySelector('.confirm')) void refresh()
  }
  const timer = setInterval(tick, EVERY)
  document.addEventListener('visibilitychange', tick)

  void refresh()
  return { refresh }
}
