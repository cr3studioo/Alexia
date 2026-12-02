// SPDX-License-Identifier: AGPL-3.0-only
/**
 * Whether a mail is really the owner's (D217), and what the hub gets of it. Pure.
 *
 * Anyone can write the owner's address in `From`. What is believed is the verdict the receiving
 * server stamped on top of the message, and anything unclear is refused.
 */

export const MOST_BYTES = 10 * 1024 * 1024

export const ownersOf = (value) =>
  String(value ?? '')
    .toLowerCase()
    .split(/[,;\s]+/)
    .filter((address) => /^[^@<>"]+@[^@<>"]+$/.test(address))

/** Quoted strings and comments carry text the sender chooses, so neither may reach the parser. */
function bare(value) {
  let out = ''
  let depth = 0
  let quoted = false
  for (let i = 0; i < value.length; i += 1) {
    const c = value[i]
    if (c === '\\' && (quoted || depth)) i += 1
    else if (quoted) quoted = c !== '"'
    else if (c === '(') depth += 1
    else if (depth) depth -= c === ')' ? 1 : 0
    else if (c === '"') {
      quoted = true
      out += 'q'
    } else out += c
  }
  // Unbalanced means we cannot tell what was hidden.
  return quoted || depth ? '' : out.toLowerCase()
}

const domainOf = (value) => String(value ?? '').split('@').pop()

/** The name the receiving server signs its verdicts with must be that server's. */
function isReceiver(id, imapHost) {
  const host = String(imapHost).trim().toLowerCase()
  // Microsoft writes no name at all.
  if (id === '') return /(^|\.)(outlook|office365)\.com$/.test(host)
  if (/(^|\.)(gmail|googlemail)\.com$/.test(host)) return id === 'mx.google.com'
  const base = host.split('.').slice(-2).join('.')
  return id === base || id.endsWith(`.${base}`)
}

function results(header) {
  const parts = bare(header).split(';')
  const first = parts[0].trim()
  const nameless = first.includes('=')
  const verdicts = (nameless ? parts : parts.slice(1)).map((part) => {
    const pairs = [...part.replace(/\s*=\s*/g, '=').matchAll(/([a-z0-9._-]+)=(\S+)/g)].map((match) => [match[1], match[2]])
    const [method, result] = pairs[0] ?? []
    return { method, result, props: Object.fromEntries(pairs.slice(1)) }
  })
  return { id: nameless ? '' : first.split(/\s+/)[0], verdicts }
}

export function fromOwner(parsedMail, ownerAddresses, imapHost = 'imap.gmail.com') {
  const lines = parsedMail?.headerLines ?? []
  const from = parsedMail?.from?.value
  if (lines.filter((header) => header.key === 'from').length !== 1 || from?.length !== 1) return false
  const address = String(from[0].address ?? '').toLowerCase()
  if (!ownerAddresses.some((owner) => owner.toLowerCase() === address)) return false

  const stamped = lines
    .filter((header) => header.key === 'authentication-results')
    .map((header) => results(header.line.slice(header.line.indexOf(':') + 1).replace(/\r?\n/g, ' ')))
  if (stamped.some(({ verdicts }) => verdicts.some((v) => v.method === 'dmarc' && v.result === 'fail'))) return false
  // Only the topmost: the receiving server adds its own above whatever arrived with the mail.
  const top = stamped[0]
  if (!top || !isReceiver(top.id, imapHost)) return false
  const domain = domainOf(address)
  return top.verdicts.some(({ method, result, props }) => {
    if (result !== 'pass') return false
    // Gmail names the signer in header.i and leaves header.d out.
    if (method === 'dkim') {
      const signer = props['header.d'] ?? props['header.i']
      return signer !== undefined && domainOf(signer) === domain
    }
    return method === 'spf' && props['smtp.mailfrom'] !== undefined && domainOf(props['smtp.mailfrom']) === domain
  })
}

/** The body without the history a mail client quotes under a reply. */
export function unquoted(text) {
  const lines = String(text ?? '').replace(/\r\n/g, '\n').split('\n')
  // A date has a digit, which keeps an ordinary sentence from being taken for a quote header.
  const quoteHeader = (line) =>
    /^(On\s.*\d.*\swrote|[Dd]ne\s.*\snapsal(\(a\)|a)?):$/.test(line) || /\d.*\snapsal(\(a\)|a)?:$/i.test(line)
  const kept = []
  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i].trim()
    const next = (lines[i + 1] ?? '').trim()
    // A long header is wrapped over two lines.
    if (quoteHeader(line) || (/\d/.test(line) &&!quoteHeader(next) && quoteHeader(`${line} ${next}`))) break
    if (/^-{2,}\s*(Original Message|Původní (e-mail|zpráva))\s*-{2,}$/i.test(line)) break
    if (!line.startsWith('>')) kept.push(lines[i])
  }
  return kept.join('\n').trim()
}

export function toChatIn(parsed) {
  const sender = String(parsed.from.value[0].address).toLowerCase()
  const files = []
  let dropped = false
  for (const part of parsed.attachments ?? []) {
    if (part.content.length > MOST_BYTES) dropped = true
    else
      files.push({
        name: part.filename || 'file',
        mime: part.contentType || 'application/octet-stream',
        data: part.content.toString('base64'),
      })
  }
  const text = unquoted(parsed.text)
  return {
    chat: sender,
    id: parsed.messageId,
    fromSelf: false,
    sender,
    text: dropped ? [text, '(A file over 10 MB came with this and was left out.)'].filter(Boolean).join('\n') : text,
    files,
    at: parsed.date?.getTime() || Date.now(),
    ...(parsed.inReplyTo ? { replyTo: parsed.inReplyTo } : {}),
  }
}
