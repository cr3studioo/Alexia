// SPDX-License-Identifier: AGPL-3.0-only
import { simpleParser } from 'mailparser'
import { expect, test } from 'vitest'
import { fromOwner } from '../trust.js'

// Shapes of real headers from Gmail, Outlook and Seznam; every address is made up.
const GMAIL = [
  'mx.google.com;',
  '       dkim=pass header.i=@gmail.com header.s=20230601 header.b=AbCdEf12;',
  '       spf=pass (google.com: domain of owner@gmail.com designates 209.85.220.41 as permitted sender) smtp.mailfrom=owner@gmail.com;',
  '       dmarc=pass (p=NONE sp=QUARANTINE dis=NONE) header.from=gmail.com',
].join('\r\n')
const OUTLOOK = [
  'spf=pass (sender IP is 40.92.1.1)',
  ' smtp.mailfrom=outlook.com; dkim=pass (signature was verified)',
  ' header.d=outlook.com;dmarc=pass action=none header.from=outlook.com;compauth=pass reason=100',
].join('\r\n')
const SEZNAM = 'email.seznam.cz; spf=pass (seznam.cz: domain of owner@seznam.cz) smtp.mailfrom=owner@seznam.cz; dkim=none'

const OWNERS = ['owner@gmail.com', 'owner@outlook.com', 'owner@seznam.cz']

const mail = (from, ...headers) =>
  simpleParser(
    [
      ...headers.map((value) => `Authentication-Results: ${value}`),
      `From: Me <${from}>`,
      'Subject: hi',
      'Message-ID: <1@x>',
      '',
      'hello',
    ].join('\r\n'),
  )

test('owner_with_dkim_pass_trusted', async () => {
  const dkimOnly = 'mx.google.com; dkim=pass header.i=@gmail.com; spf=fail smtp.mailfrom=owner@gmail.com'
  expect(fromOwner(await mail('Owner@Gmail.com', dkimOnly), OWNERS)).toBe(true)
  expect(fromOwner(await mail('owner@gmail.com', GMAIL), OWNERS)).toBe(true)
  expect(fromOwner(await mail('owner@outlook.com', OUTLOOK), OWNERS, 'outlook.office365.com')).toBe(true)
})

test('owner_with_spf_pass_trusted', async () => {
  expect(fromOwner(await mail('owner@seznam.cz', SEZNAM), OWNERS, 'imap.seznam.cz')).toBe(true)
})

test('spoofed_from_without_auth_refused', async () => {
  const cases = [
    [],
    ['mx.google.com; dkim=pass header.d=evil.example; spf=pass smtp.mailfrom=x@evil.example'],
    ['mx.google.com; spf=fail smtp.mailfrom=owner@gmail.com; dkim=none'],
    // The sender's own words inside a quoted address or a comment are not a verdict.
    ['mx.google.com; spf=pass smtp.mailfrom="a;dkim=pass header.d=gmail.com"@evil.example'],
    ['mx.google.com; spf=softfail (x; dkim=pass header.d=gmail.com) smtp.mailfrom=x@evil.example'],
  ]
  for (const headers of cases) expect(fromOwner(await mail('owner@gmail.com', ...headers), OWNERS)).toBe(false)
  const two = await simpleParser(`Authentication-Results: ${GMAIL}\r\nFrom: owner@gmail.com, x@evil.example\r\n\r\nhi`)
  expect(fromOwner(two, OWNERS)).toBe(false)
})

test('dmarc_fail_refused', async () => {
  expect(fromOwner(await mail('owner@gmail.com', GMAIL.replace('dmarc=pass', 'dmarc=fail')), OWNERS)).toBe(false)
  expect(fromOwner(await mail('owner@gmail.com', GMAIL, 'other.example; dmarc=fail'), OWNERS)).toBe(false)
})

test('stranger_refused', async () => {
  const header = 'mx.google.com; dkim=pass header.d=gmail.com'
  expect(fromOwner(await mail('stranger@gmail.com', header), OWNERS)).toBe(false)
})

test('authentication_results_from_other_server_ignored', async () => {
  const forged = 'mail.evil.example; dkim=pass header.d=gmail.com'
  expect(fromOwner(await mail('owner@gmail.com', forged), OWNERS)).toBe(false)
  // A passing one under the server's own failing verdict does not count either.
  const failed = 'mx.google.com; dkim=fail header.d=gmail.com'
  expect(fromOwner(await mail('owner@gmail.com', failed, GMAIL), OWNERS)).toBe(false)
  // A nameless one is only Microsoft's way.
  expect(fromOwner(await mail('owner@outlook.com', OUTLOOK), OWNERS)).toBe(false)
})
