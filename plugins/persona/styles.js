// SPDX-License-Identifier: AGPL-3.0-only

/** (CO-14) Conversation styles: length and register, never how cheeky she is. */
export const STYLES = {
  brief: 'Answer in at most three sentences; lead with the answer.',
  detailed: 'Answer thoroughly: give the reasoning, the relevant details and the caveats that matter.',
  casual: 'Talk casually, in plain everyday words, as you would to someone you know.',
  formal: 'Keep a formal, polite register: full sentences, no slang.',
  teacher: 'Explain like a patient teacher: one step at a time, with a short example where it helps.',
}

/**
 * The style in force on `channel`, or null. `settings` is `{ style, channels: { name: style } }`;
 * a channel's own style wins over the global one.
 */
export function styleLine(settings, channel) {
  const where = String(channel ?? '').trim().toLowerCase()
  const name = settings?.channels?.[where] ?? settings?.style
  return Object.hasOwn(STYLES, name) ? STYLES[name] : null
}

/**
 * What is in force, from the settings choice and what `/style` kept (kv `styles`). A plugin cannot
 * write its settings, so the command's global choice holds until the settings choice is changed.
 */
export function inForce(chosen, kept) {
  const setting = String(chosen ?? 'default')
  return {
    style: kept?.all !== undefined && kept.seen === setting ? kept.all : setting,
    channels: kept?.channels ?? {},
  }
}

/** The kv value after `/style name [channel]`. `default` clears. */
export function choose(kept, chosen, name, channel) {
  const where = String(channel ?? '').trim().toLowerCase()
  const channels = { ...kept?.channels }
  if (where === '') return { all: name, seen: String(chosen ?? 'default'), channels }
  if (name === 'default') delete channels[where]
  else channels[where] = name
  return { ...kept, channels }
}

/**
 * The `persona.personality` result with the style and bond lines appended to each length. The
 * small length gets the style line only. With no personality, the lines are the whole of it.
 */
export function appended(result, style, bond) {
  const join = (...parts) => parts.filter(Boolean).join('\n\n')
  if (!style && !bond) return result
  const sizes = result.structuredContent
  const high = join(result.content[0].text, style, bond)
  const content = [{ type: 'text', text: high }]
  if (!sizes) {
    // Nobody chose a personality: still keep the bond out of what a small model reads.
    return { content, ...(style && { structuredContent: { high, small: style } }) }
  }
  return {
    content,
    structuredContent: {
      high,
      ...(sizes.medium && { medium: join(sizes.medium, style, bond) }),
      ...(sizes.small && { small: join(sizes.small, style) }),
    },
  }
}
