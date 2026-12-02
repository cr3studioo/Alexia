// SPDX-License-Identifier: AGPL-3.0-only
/**
 * The whole D217 guarantee: only the owner's own Note to Self is read, and only it is written to.
 * Pure. `account` is the owner's own number, as `signal-cli link` reported it.
 */

const content = (envelope) => envelope?.syncMessage?.sentMessage ?? envelope?.dataMessage

export function canSendTo(recipient, account) {
  return typeof account === 'string' && account !== '' && recipient === account
}

export function isNoteToSelf(envelope, account) {
  // everything kept must come from the account itself
  if (!account || (envelope?.sourceNumber ?? envelope?.source) !== account) return false
  const message = content(envelope)
  if (!message || message.groupInfo) return false
  // a dataMessage from the account carries no destination: being from itself is the test
  const sent = envelope.syncMessage?.sentMessage
  return !sent || (sent.destinationNumber ?? sent.destination) === account
}

/** The `ChatIn` for a Note to Self message, or null (anything else, reactions, edits, deletions). */
export function toChatIn(envelope, account, files = []) {
  if (!isNoteToSelf(envelope, account)) return null
  const message = content(envelope)
  const text = message.message ?? ''
  if (!text && files.length === 0) return null
  const at = message.timestamp ?? envelope.timestamp
  return {
    chat: account,
    id: String(at),
    fromSelf: true,
    sender: account,
    text,
    files,
    at,
    ...(message.quote?.id && { replyTo: String(message.quote.id) }),
  }
}

export const attachmentsOf = (envelope) => content(envelope)?.attachments ?? []
