// SPDX-License-Identifier: AGPL-3.0-only
// Stub: the body is P6-09. The exports are final.
export function createSpeaking({ paths, settings, capability, send, log }) {
  void [paths, settings, capability, log]
  return {
    say(line) {
      send({ t: 'said', id: line.id })
    },
    hush(id) {
      void id
    },
    stop() {},
  }
}
