// SPDX-License-Identifier: AGPL-3.0-only

/**
 * The allow-list: the owner's `name = url` lines. Only what is written here is ever called.
 * A private address is reachable only when the line names it as an IP address.
 */

import { BlockList, isIP } from 'node:net'

const blocks = (subnets) => {
  const list = new BlockList()
  for (const [net, bits, family = 'ipv4'] of subnets) list.addSubnet(net, bits, family)
  return list
}

/** The owner's own network: what may be listed as a bare IP. */
const LAN = blocks([
  ['10.0.0.0', 8],
  ['172.16.0.0', 12],
  ['192.168.0.0', 16],
  ['127.0.0.0', 8],
  ['::1', 128, 'ipv6'],
  ['fc00::', 7, 'ipv6'],
])

/** Everything else that is not the public internet. An IPv4 rule also matches its `::ffff:` form. */
const RESERVED = blocks([
  ['0.0.0.0', 8],
  ['100.64.0.0', 10],
  ['169.254.0.0', 16],
  ['192.0.0.0', 24],
  ['198.18.0.0', 15],
  ['224.0.0.0', 3],
  ['::', 96, 'ipv6'],
  ['64:ff9b::', 96, 'ipv6'],
  ['64:ff9b:1::', 48, 'ipv6'],
  ['2001::', 32, 'ipv6'],
  ['2002::', 16, 'ipv6'],
  ['fe80::', 10, 'ipv6'],
  ['fec0::', 10, 'ipv6'],
  ['ff00::', 8, 'ipv6'],
])

const family = (ip) => (isIP(ip) === 4 ? 'ipv4' : 'ipv6')
export const isLan = (ip) => LAN.check(ip, family(ip))
export const isPublic = (ip) => !isLan(ip) && !RESERVED.check(ip, family(ip))

/** A URL's host without an IPv6 literal's brackets. */
export const hostOf = (url) => url.hostname.replace(/^\[|\]$/g, '')

/** The parsed URL if it may be listed, else undefined. */
function allowed(raw) {
  let url
  try {
    url = new URL(raw)
  } catch {
    return undefined
  }
  if (url.username || url.password) return undefined
  const host = hostOf(url)
  if (isIP(host)) {
    if (isLan(host)) return url.protocol === 'https:' || url.protocol === 'http:' ? url : undefined
    if (!isPublic(host)) return undefined
  }
  return url.protocol === 'https:' ? url : undefined
}

/** `{ [name]: url }` from the settings text. Lines that may not be called are left out. */
export function parse(text) {
  const list = Object.create(null)
  for (const line of String(text ?? '').split(/\r?\n/)) {
    const at = line.indexOf('=')
    if (at < 0) continue
    const name = line.slice(0, at).trim()
    const url = allowed(line.slice(at + 1).trim())
    if (name && !name.startsWith('#') && url) list[name] = url.href
  }
  return list
}

/** The listed URL for `name`, or an error whose message the owner can read. */
export function check(name, list) {
  if (Object.hasOwn(list, name)) return list[name]
  const names = Object.keys(list)
  throw new Error(
    `There is no webhook called "${String(name).slice(0, 80)}" on the list. ` +
      (names.length ? `Listed: ${names.join(', ')}.` : 'The list is empty: add one in the Webhooks settings.'),
  )
}
