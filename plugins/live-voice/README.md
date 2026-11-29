# Live voice

Hears "Hey Alexia" and answers out loud, on this PC. It provides `voice.session`: a loopback
(127.0.0.1) socket speaking the engine wire in `docs/spec/capabilities.md` (*P6: voice*).

- `server.js` the socket and dispatch; `fetch.js` pinned downloads (size + sha256);
  `wav.js` sample conversions.
- `hear.js` (P6-08), `speak.js` (P6-09), `speaker.js` (P6-10) are filled by later tasks.
- `sherpa-onnx-node` is pinned to **2.0.3** (npm, checked 2026-11-29; prebuilt addons
  `sherpa-onnx-win-x64` and `sherpa-onnx-darwin-arm64` are its optional dependencies). It is
  imported lazily by the modules that need it, never by `index.js`.
- Whisper is whisper.cpp v1.8.2 (Windows zips only); `tune_voice` changes are kept in the
  plugin's store, since a plugin cannot write its own settings.
