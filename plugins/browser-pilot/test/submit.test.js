// SPDX-License-Identifier: AGPL-3.0-only
/* global Event */
import { EventEmitter } from 'node:events'
import { readFileSync } from 'node:fs'
import vm from 'node:vm'
import { browserTools, createPilot } from '../pilot.js'
import { CANNOT_ASK, NO_CARDS, isPaymentField, isSubmitLike, question, submit } from '../submit.js'
import { assert, test } from './harness.js'

const FORM = {
  tabId: 4,
  title: 'Checkout',
  url: 'https://shop.example/pay',
  host: 'shop.example',
  action: '/pay',
  fields: [{ name: 'email', label: 'Email', type: 'email', value: 'me@example.com' }],
}

/** A fake extension that describes `form` and records every request. `elicit: null` is none at all. */
function setup(said, { form = FORM, elicit } = {}) {
  const pilot = createPilot()
  const ext = new EventEmitter()
  ext.requests = []
  ext.send = (r) => {
    ext.requests.push(r)
    const result = r.do === 'describeForm' ? form : { url: 'https://shop.example/done' }
    void Promise.resolve().then(() => ext.emit('message', { id: r.id, ok: true, result }))
  }
  pilot.attach(ext)
  const asked = []
  const ask = elicit === undefined ? async (message) => (asked.push(message), said) : (elicit ?? undefined)
  const tools = Object.fromEntries(browserTools(pilot, { elicit: ask }).map((t) => [t.name, t]))
  const did = () => ext.requests.map((r) => r.do)
  return { pilot, ext, tools, asked, ask, did }
}

test('submit_asks_then_submits_on_accept', async () => {
  const { pilot, ask, asked, did, ext } = setup('accept')
  const done = await submit({ selector: 'form', pilot, elicit: ask })
  assert.deepEqual(done, { submitted: true, url: 'https://shop.example/done' })
  assert.equal(asked.length, 1)
  assert.deepEqual(did(), ['describeForm', 'describeForm', 'submitForm'])
  assert.deepEqual(ext.requests[2].args, { tabId: 4, selector: 'form' })
})

for (const [name, said] of [['decline_does_not_submit', 'decline'], ['cancel_does_not_submit', 'cancel']]) {
  test(name, async () => {
    const { tools, did } = setup(said)
    const result = await tools.browser_submit.run({})
    assert.equal(result.structuredContent.submitted, false)
    assert.deepEqual(did(), ['describeForm'])
  })
}

test('a page that changed while asking is not submitted', async () => {
  const form = structuredClone(FORM)
  const did = []
  const pilot = { request: async (what) => (did.push(what), structuredClone(form)) }
  const elicit = async () => ((form.fields[0].value = 'other@example.com'), 'accept')
  await assert.rejects(submit({ pilot, elicit }), /changed/)
  assert.deepEqual(did, ['describeForm', 'describeForm'])
})

test('purchase_question_names_total_and_merchant', () => {
  const said = question(FORM, { total: '499', currency: 'CZK', merchant: 'Knihy' })
  assert.equal(said, 'Buy at Knihy for 499 CZK?\nCheckout — shop.example')
})

test('password_values_masked_in_question', () => {
  const secret = ['hunter', '2-pw'].join('')
  const fields = [{ name: 'pw', label: 'Password', type: 'password', value: secret }]
  for (let i = 0; i < 12; i++) fields.push({ name: `f${i}`, label: `F${i}`, type: 'text', value: 'v' })
  const said = question({ ...FORM, fields, action: 'https://other.example/x' }, null)
  assert.ok(!said.includes(secret))
  assert.match(said, /^Submit the form on shop\.example\?\nSends to: other\.example\nCheckout\nPassword: ••••/)
  assert.match(said, /…and 6 more fields$/)
})

test('click_on_buy_button_goes_through_question', async () => {
  const form = { ...FORM, target: { ref: 'e2', tag: 'button', type: 'button', text: 'Buy now', inForm: false } }
  const no = setup('decline', { form })
  await no.tools.browser_click.run({ text: 'Buy now' })
  assert.equal(no.asked.length, 1)
  assert.ok(!no.did().includes('click') && !no.did().includes('submitForm'))

  const yes = setup('accept', { form })
  await yes.tools.browser_click.run({ text: 'Buy now' })
  assert.equal(yes.asked.length, 1)
  assert.equal(yes.ext.requests.at(-1).do, 'submitForm')
  assert.equal(yes.ext.requests.at(-1).args.selector, '[data-alexia-ref="e2"]')
})

test('click_on_ordinary_link_does_not_ask', async () => {
  const form = { ...FORM, target: { ref: 'e1', tag: 'a', type: '', text: 'About us', inForm: false } }
  const { tools, asked, did } = setup('accept', { form })
  await tools.browser_click.run({ ref: 'e1' })
  assert.equal(asked.length, 0)
  assert.deepEqual(did(), ['describeForm', 'click'])
})

test('czech_words_detected', () => {
  for (const text of ['Odeslat', 'Koupit', 'Objednat', 'ZAPLATIT', 'Dokončit objednávku', 'Potvrdit', 'Rezervovat']) {
    assert.equal(isSubmitLike({ tag: 'button', type: 'button', text }), true, text)
  }
  assert.equal(isSubmitLike({ tag: 'button', type: 'submit', text: 'Go', inForm: true }), true)
  assert.equal(isSubmitLike({ tag: 'a', text: 'Facebook' }), false)
  assert.equal(isSubmitLike({ tag: 'input', type: 'text', text: 'Order number' }), false)
})

test('purchase_words_ask', () => {
  const words = [
    'Purchase', 'Complete purchase', 'Subscribe', 'Payment', 'Continue to payment', 'Proceed to payment', 'Donate',
    'Zakoupit', 'Předplatit', 'Pokračovat k platbě', 'Přejít k platbě', 'Platba', 'Darovat',
  ]
  for (const text of words) {
    assert.equal(isSubmitLike({ tag: 'button', text }), true, text)
    // Decomposed, shouted text from a page reads the same once normalised.
    assert.equal(isSubmitLike({ tag: 'button', text: text.toUpperCase().normalize('NFD') }), true, text)
  }
  assert.equal(isSubmitLike({ tag: 'input', type: 'text', text: 'Payment' }), false)
  assert.equal(isSubmitLike({ tag: 'input', type: 'text', value: 'Complete purchase' }), false)
})

test('card_field_fill_refused', async () => {
  for (const field of [
    { autocomplete: 'cc-number' },
    { name: 'cardNumber' },
    { id: 'card_cvc' },
    { label: 'Expiry date' },
    { name: 'iban' },
    { label: 'Číslo karty' },
  ]) {
    assert.equal(isPaymentField(field), true, JSON.stringify(field))
  }
  assert.equal(isPaymentField({ name: 'email', label: 'Email' }), false)
  const { tools, did } = setup('accept', { form: { ...FORM, target: { ref: 'e1', autocomplete: 'cc-csc' } } })
  const result = await tools.browser_fill.run({ ref: 'e1', value: '123' })
  assert.equal(result.content[0].text, NO_CARDS)
  assert.deepEqual(did(), ['describeForm'])
})

test('no_elicitation_refuses', async () => {
  const thrown = async () => {
    throw new Error('Client does not support form elicitation.')
  }
  for (const elicit of [null, thrown]) {
    const { tools, did } = setup('accept', { elicit })
    const result = await tools.browser_submit.run({})
    assert.equal(result.isError, true)
    assert.equal(result.content[0].text, CANNOT_ASK)
    assert.ok(!did().includes('submitForm'))
  }
})

test('tool_annotations_destructive_open_world', () => {
  const tool = browserTools(createPilot()).find((t) => t.name === 'browser_submit')
  assert.deepEqual(tool.config.annotations, { readOnlyHint: false, destructiveHint: true, openWorldHint: true })
  assert.deepEqual(tool.config._meta, { 'alexia/provides': ['browser.submit'] })
})

test('content.js describes a form with the password masked, and submits it only when valid', () => {
  const secret = ['hunter', '2-page'].join('')
  const el = (tagName, props) => ({ tagName, getAttribute: () => null, setAttribute() {}, ...props })
  let valid = false
  let submitted = 0
  const form = el('FORM', {
    elements: [el('INPUT', { type: 'password', value: secret }), el('INPUT', { type: 'hidden', value: 'h' })],
    checkValidity: () => valid,
    requestSubmit: () => submitted++,
  })
  const doc = { title: 'Login', location: { href: 'https://a.example/', host: 'a.example' }, querySelectorAll: () => [form] }
  const ctx = vm.createContext({ document: doc, Event, setTimeout: () => 0 })
  vm.runInContext(readFileSync(new URL('../extension/content.js', import.meta.url), 'utf8'), ctx)
  const run = (what) => structuredClone(ctx.__alexiaPilot.run({ do: what, args: {} }, doc))

  const seen = run('describeForm')
  assert.equal(seen.result.host, 'a.example')
  assert.deepEqual(seen.result.fields, [{ name: '', label: '', type: 'password', value: '••••' }])
  assert.equal(run('submitForm').ok, false)
  assert.equal(submitted, 0)
  valid = true
  assert.equal(run('submitForm').ok, true)
  assert.equal(submitted, 1)
})
