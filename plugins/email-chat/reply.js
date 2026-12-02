// SPDX-License-Identifier: AGPL-3.0-only
/** The mail she writes back, and whom she may write it to (D217). Pure. */

export const canSendTo = (address, ownerAddresses) =>
  typeof address === 'string' && ownerAddresses.some((owner) => owner.toLowerCase() === address.toLowerCase())

const oneLine = (value) => String(value ?? '').replace(/[\r\n]+/g, ' ').trim()

export function buildReply({ to, subject, text, inReplyTo, references = [], files = [] }) {
  const plain = oneLine(subject).replace(/^(re\s*:\s*)+/i, '')
  const chain = [...new Set([references, inReplyTo].flat().filter(Boolean).map(oneLine))]
  return {
    to,
    subject: inReplyTo ? `Re: ${plain}` : plain || 'Alexia',
    text: String(text ?? ''),
    ...(inReplyTo ? { inReplyTo: oneLine(inReplyTo), references: chain } : {}),
    attachments: files.map(({ name, mime, data }) => ({
      filename: String(name),
      contentType: String(mime),
      content: Buffer.from(String(data), 'base64'),
    })),
  }
}
