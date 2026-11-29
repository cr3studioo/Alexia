// SPDX-License-Identifier: AGPL-3.0-only
// Stub: the body is P6-10. The exports are final.
export function createSpeakerId({ paths, storage, log }) {
  void [paths, storage, log]
  return {
    enrolled() {
      return false
    },
    async who(pcm16k) {
      void pcm16k
      return 'unknown'
    },
    startEnrolment() {},
    offer(pcm16k, text) {
      void [pcm16k, text]
      return null
    },
    forget() {},
  }
}
