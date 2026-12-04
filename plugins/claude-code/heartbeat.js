// SPDX-License-Identifier: AGPL-3.0-only

/**
 * Keeps a long call alive (P7-42). The host ends a tools/call that stays quiet for its call
 * limit (two minutes), however busy the job is; each progress frame moves that limit on, up to
 * a fixed ceiling. `send` reports progress; it runs every `everyMs` until `stop()`.
 */
export function heartbeat(send, everyMs = 30_000) {
  const timer = setInterval(() => {
    try {
      send()
    } catch {
      // a missed beat is not worth a crashed plugin: the next one may get through
    }
  }, everyMs)
  return () => clearInterval(timer)
}
