// SPDX-License-Identifier: AGPL-3.0-only
// Stub: the body is P6-08. The exports are final.
export function createHearing({ paths, settings, speaker, send, log }) {
  void [paths, settings, speaker, send, log]
  return {
    open(src, mode) {
      void [src, mode]
    },
    audio(src, pcm) {
      void [src, pcm]
    },
    close(src) {
      void src
    },
    playing(src, on) {
      void [src, on]
    },
    follow(src, ms) {
      void [src, ms]
    },
    gpu(allowed) {
      void allowed
    },
    langs() {
      return ['en', 'cs']
    },
    stop() {},
  }
}
