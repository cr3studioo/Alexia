// SPDX-License-Identifier: AGPL-3.0-only
import { expect, test } from 'vitest'
import { check, parse } from '../allow.js'

test('https_only', () => {
  const list = parse(
    [
      'ok = https://example.org/hook/a?key=1',
      'plain = http://example.org/hook',
      'public-ip = http://93.184.216.34/hook',
      'file = file:///etc/passwd',
      'login = https://user:pass@example.org/',
      'metadata = http://169.254.169.254/latest',
      'metadata-tls = https://169.254.169.254/latest',
      'nonsense',
      '# off = https://example.org/',
    ].join('\r\n'),
  )
  expect(Object.keys(list)).toEqual(['ok'])
  expect(list.ok).toBe('https://example.org/hook/a?key=1')
})

test('lan_ip_allowed_when_listed', () => {
  const list = parse('ha = http://192.168.1.20:8123/api/webhook/x\nsix = http://[fd00::1]/x\nname = http://homeassistant.local/x')
  expect(Object.keys(list)).toEqual(['ha', 'six'])
  expect(check('ha', list)).toBe('http://192.168.1.20:8123/api/webhook/x')
})

test('unlisted_name_refused', () => {
  const list = parse('ha = https://example.org/')
  expect(() => check('other', list)).toThrow(/no webhook called "other".*Listed: ha/)
  expect(() => check('toString', list)).toThrow(/no webhook/)
  expect(() => check('ha', parse(''))).toThrow(/list is empty/)
})
