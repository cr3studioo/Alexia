// SPDX-License-Identifier: AGPL-3.0-only
/**
 * The whole of D217 for WhatsApp: what counts as the owner's own "Message yourself" chat.
 * Pure, so every rule here is tested without a socket.
 *
 * `me` is the signed-in account as Baileys reports it: `{ id: '<number>:<device>@s.whatsapp.net',
 * lid: '<other>:<device>@lid' }`.
 */

/** The bare self jids: device suffix removed. Empty when who we are is not known. */
function selfJids(me) {
  return [
    [me?.id, 's.whatsapp.net'],
    [me?.lid, 'lid'],
  ].flatMap(([jid, server]) => {
    const found = typeof jid === 'string' ? /^(\d+)(?::\d+)?@(.+)$/.exec(jid) : null
    return found && found[2] === server ? [`${found[1]}@${server}`] : []
  })
}

/** Exact match only: a group, a broadcast, a newsletter or anybody else's jid is never equal. */
export function isSelfChat(jid, me) {
  return typeof jid === 'string' && selfJids(me).includes(jid)
}

/** Whether a message, reaction or file may be written to `jid`. */
export function canSendTo(jid, me) {
  return isSelfChat(jid, me)
}

/** The message inside WhatsApp's wrappers (disappearing, view once, captioned document). */
function contentOf(message) {
  let content = message
  for (let depth = 0; depth < 5; depth += 1) {
    const inner =
      content?.ephemeralMessage ?? content?.viewOnceMessage ?? content?.viewOnceMessageV2 ??
      content?.documentWithCaptionMessage ?? content?.deviceSentMessage
    if (!inner?.message) break
    content = inner.message
  }
  return content ?? {}
}

const EXTENSIONS = { 'image/jpeg': 'jpg', 'image/png': 'png', 'image/webp': 'webp', 'audio/ogg': 'ogg', 'audio/mp4': 'm4a', 'audio/mpeg': 'mp3' }

/** The picture, voice note or document a message carries, or null. `size` is what it declares. */
export function mediaOf(msg) {
  const content = contentOf(msg?.message)
  for (const [key, stem, fallback] of [
    ['imageMessage', 'picture', 'image/jpeg'],
    ['audioMessage', 'voice', 'audio/ogg'],
    ['documentMessage', 'file', 'application/octet-stream'],
  ]) {
    const node = content[key]
    if (!node) continue
    const mime = String(node.mimetype || fallback).split(';')[0].trim()
    const name = node.fileName || `${stem}.${EXTENSIONS[mime] ?? 'bin'}`
    // A protobuf Long turns into its digits through String, not through Number.
    return { name, mime, size: Number(String(node.fileLength ?? 0)) }
  }
  return null
}

/**
 * A WhatsApp message as P7-01's `ChatIn`, or null for anything that is not the owner writing in
 * their own chat. `files` is left empty: the bytes are fetched by the link.
 */
export function toChatIn(msg, me) {
  const key = msg?.key
  if (!key?.id || key.fromMe !== true || !isSelfChat(key.remoteJid, me)) return null
  const content = contentOf(msg.message)
  const media = content.imageMessage ?? content.audioMessage ?? content.documentMessage
  const text =
    content.conversation || content.extendedTextMessage?.text ||
    content.imageMessage?.caption || content.documentMessage?.caption || content.videoMessage?.caption || ''
  // Reactions, edits, deletions and key exchanges carry neither.
  if (text === '' && !media) return null
  const replyTo = (content.extendedTextMessage ?? media)?.contextInfo?.stanzaId
  const seconds = Number(String(msg.messageTimestamp ?? 0))
  return {
    chat: key.remoteJid,
    id: key.id,
    fromSelf: true,
    sender: selfJids(me)[0],
    text,
    files: [],
    at: seconds > 0 ? seconds * 1000 : Date.now(),
    ...(replyTo && { replyTo }),
  }
}
