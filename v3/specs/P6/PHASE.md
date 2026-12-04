# P6: Voice (V3-6)

> Planned 2026-11-29 from `v3-plan.md` (the authority: *Shape*, D211, D212, D213, D214, D215,
> D216, *V3-6*), `Alexia.md` (*The load-bearing invariant*, *Architecture*, *The plugin contract*,
> *The agent loop*, *Voice — the first plugin*), `v3/specs/INTERFACES.md` (§0, §1.1, §2.4, §2.7,
> §2.9, §2.10, §3), `v3/specs/P5/PHASE.md`, `docs/spec/capabilities.md` and the code under
> `v3/crates/`, `plugins/voice` and `apps/ios` as merged on `cr3studioo/v3` at `ddb9535e`
> (2026-11-29: P0–P3 done, P4 43/46, P5 21/22, review-8 fixes G-01..G-04 merged). Feature titles
> are from `v3/picks.md`.

## Goal

Alexia can be talked to. On the PC and the Mac the microphone is always open and gated by a
wake word, "Hey Alexia", detected **on the hub** (D216, VO-01, VO-15); the Mac streams its mic to
the hub over the mesh. What she hears is recognised fast on the PC's GPU (VO-02), in the language
it was said in (VO-09), and is a turn in the owner's one conversation like any other face. She
answers out loud in a free local voice (VO-03) or one the owner chose or cloned (VO-04), tuned
to taste (VO-07) and, where the engine can, expressive (VO-14). She starts speaking with the
first finished sentence while the rest is still being written (VO-06), stops the moment the
owner says "stop" or her name over her (VO-05), knows the owner's voice from others' (VO-08),
speaks softly in quiet hours (VO-12), shows live captions (VO-13), can speak into the owner's
Zoom/Meet/Discord call through a virtual cable (VO-11), and on the iPhone can be **called** like
a phone from the app or "Hey Siri, call Alexia" (VO-10, D216). Voice notes become text the owner
can read (VO-16).

## Feature IDs (the owner's picks)

| ID | Title | Task(s) |
|---|---|---|
| VO-01 | "Hey Alexia" wake word → Detected on the hub | P6-08, P6-11, P6-12 |
| VO-02 | Fast local speech recognition | P6-08 |
| VO-03 | Free local voice | P6-09 |
| VO-04 | A voice of your choosing | P6-09 |
| VO-05 | Interrupt her mid-sentence | P6-06, P6-08, P6-12 |
| VO-06 | Speaks while thinking | P6-05, P6-12 |
| VO-07 | Voice tuning | P6-02, P6-09 |
| VO-08 | Knows your voice | P6-10, P6-12 |
| VO-09 | Many languages | P6-08, P6-09, P6-12 |
| VO-10 | Call her like a phone | P6-06, P6-17, P6-18 |
| VO-11 | Speaks in your calls | P6-04, P6-14 |
| VO-12 | Quiet hours voice | P6-02, P6-12 |
| VO-13 | Live captions | P6-08, P6-13, P6-14 |
| VO-14 | Expressive speech | P6-09 |
| VO-15 | Always-on listening → Wake word | P6-11, P6-15 |
| VO-16 | Voice notes to text | P6-16, P6-19 |

Every feature also rests on the plumbing: P6-01 (the capability and its wire), P6-02 (the
`alexia-voice` crate), P6-03 (the mesh voice link), P6-07 (the engine plugin), P6-20
(INTERFACES), P6-21 and P6-22 (proof).

## Done when

`v3-plan.md` gives V3-6 no done-when. Proposed here (the owner may change it):

**Proven by tasks:**

1. **A voice day, simulated** (P6-21): `cargo test -p alexia-hub --test voice_day` runs the real
   hub binary with a fake Telegram, a scripted model, the `mcp-fixture` plugin providing
   `voice.session` (pointing at a fake engine the test runs on 127.0.0.1) and a voice link
   dialled from the test process with an ephemeral mesh node (as `phone_day` does), and asserts:
   - the hub opens the engine session (`hello` with the token) and the device's mic is an `open`;
   - `wake` then `heard "what time is it"` from the device makes one turn in the owner's one
     conversation (CH-17), and the fake Telegram gets nothing for it;
   - the engine gets the reply's **first sentence as a `say` before the reply has finished**
     (VO-06), and the device gets `play` chunks for it, then `stop` after a `barge` (VO-05);
   - with quiet hours set and now inside them, the `play` volume is the quiet volume (VO-12) and
     an unprompted `Say` below Urgent is not spoken;
   - a `heard` with `speaker: "other"` while an owner print exists makes no turn (VO-08);
   - a `heard` with `lang: "cs"` gets a `say` with `lang: "cs"` (VO-09);
   - `GET /api/captions` (SSE) streams the `partial` and the spoken sentence (VO-13);
   - a Telegram voice note's transcript comes back as a quote under it (VO-16).
2. **The pieces hold on their own**: each task's tests; `pnpm exec vitest run --project unit plugins/live-voice`;
   `swift test` in `apps/ios/AlexiaKit` and the `ios` CI job build (P6-18, P6-19);
   `node v3/ci/invariants.mjs`; `pnpm check`.
3. **On the owner's devices** (P6-22): "Hey Alexia, what's on today?" answered aloud on the PC and
   on the Mac; she starts talking within about a second of the first sentence being written; "stop"
   cuts her off; a Czech question gets a Czech answer; a guest's voice is not obeyed after
   enrolment; at 23:30 she answers quietly; captions show in the window; she says one line into a
   real call through VB-CABLE; the iPhone calls her from the app and from Siri; a voice note on
   Telegram comes back as text. Recorded in `v3/ops/reports/P6-e2e.md`.
4. Per task: `cargo fmt --all --check`, `cargo clippy -p <crate> --all-targets -- -D warnings` and
   `cargo test -p <crate>` for each touched crate, with `CARGO_BUILD_JOBS=1` (16 GB machine). The
   CEO runs the full workspace once after merges.

## Decisions (planner; the owner may overrule)

- **D-P6-1: audio is moved by Rust, understood by a plugin.** Capturing and playing sound on a
  computer is the new lib crate **`alexia-voice`** (with `cpal`), used by the hub (the PC's own
  mic and speakers) and the limb (the Mac's). Everything that *interprets* audio (voice activity,
  wake word, recognition, speaker match, synthesis) is a plugin behind the capability
  **`voice.session`**. Core moves PCM bytes between devices and the engine, never stores them
  and never decides what was said. Delete the engine plugin: `voice.session` is not answered,
  the hub never opens a microphone, and nothing else changes (D209's invariant). This revises v2's
  "the plugin captures the mic itself" (Alexia.md *Voice*), because D216 needs audio from other
  devices, and only core owns the mesh.
- **D-P6-2: the engine is a new plugin, `plugins/live-voice`.** The v2 `voice` plugin stays as it
  is (voice notes, `voice.transcribe`, `voice.render`, cloning). `live-voice` provides
  `voice.session` only, runs **on the hub** (the PC), and uses sherpa-onnx (npm
  `sherpa-onnx-node`) for voice activity (Silero VAD), the wake word (open-vocabulary keyword
  spotting: no training), speaker embeddings, and the local voices (Kokoro for English and the
  languages it has; Piper voices for the rest, Czech included); and whisper.cpp's `whisper-server`
  (cuBLAS build, `large-v3-turbo` q5) for recognition, resident on the GPU (D213). Everything
  is downloaded once from pinned URLs on GitHub and Hugging Face; nothing is sent away.
- **D-P6-3: the engine wire.** `voice.session` (no arguments) starts the plugin's listener on
  **127.0.0.1** (a random port, `net.listen`) and returns as its text the JSON
  `{"port": <u16>, "token": "<32 hex>"}`. The hub connects with TCP and both sides send
  newline-delimited JSON, one object per line, tagged by `"t"`, camelCase, at most 1 MiB a line.
  `pcm` is base64 of 16-bit little-endian mono samples.
  - Hub → engine (`EngineUp`): `hello {token, appVersion}` (first line; a wrong token closes the
    socket) · `open {src, mode: "converse"|"captions"}` · `audio {src, pcm}` (16 kHz, 20–200 ms) ·
    `close {src}` · `playing {src, on}` (her voice is playing where `src` hears it) ·
    `follow {src, ms}` (listen without the wake word for `ms`; 0 ends it) ·
    `say {id, text, lang?, speed?, mood?}` · `hush {id?}` (stop rendering; none = all) ·
    `gpu {allowed}`.
  - Engine → hub (`EngineDown`): `ready {wake, langs, enrolled}` · `wake {src}` ·
    `partial {src, text}` · `heard {src, text, lang, speaker: "owner"|"other"|"unknown"}` ·
    `barge {src}` · `audio {id, pcm, rate}` · `said {id}` · `error {id?, text}` (a sentence).
  `src` is a device id, or `hub` (the PC's own mic), `hub:call` or `hub:screen` (loopbacks).
  The same shapes are written into `capabilities.md` (P6-01) and as Rust in
  `alexia_voice::engine` (P6-02). Neither depends on the other being merged first.
- **D-P6-4: the voice link.** One long `POST /alexia/voice/1` (`VOICE_PATH`) from a device to its
  hub, the same ndjson framing, keepalive and limits as the phone link (D-P5-2). The hub accepts
  it from any paired, non-revoked limb, the iPhone included. Lines (`alexia_mesh::voice`):
  device → hub `VoiceUp`: `hello {mic, speaker, appVersion}` · `audio {pcm}` (16 kHz, 100 ms) ·
  `played {id}` · `call {on}`; hub → device `VoiceDown`: `play {id, pcm, rate, volume}` ·
  `stop {id?}` · `state {listening, speaking}`. The mesh knows nothing about audio; it carries
  strings.
- **D-P6-5: the speech channel.** The hub registers a gateway channel named **`speech`** (a
  channel name, not a plugin id; `voice` is a plugin id and may not be quoted in v3 source, §7),
  whose chat is the `src` that heard the owner. So voice turns use all of the gateway: the
  instant reaction is a short chime, `draft` speaks each finished sentence (VO-06), `send` speaks
  what is left, `ask` asks aloud and takes a spoken yes/no, Stop and steering work as on
  Telegram, and CH-17's one conversation applies. Budget `Budget { first_byte_ms: 1_500 }`.
- **D-P6-6: turn-taking.** One pure state machine (`alexia_voice::turns`, P6-06) per hub: after a
  wake, the source's next `heard` is a turn; after her answer, 6 s of follow-up without the wake
  word (`_core`/`voice_settings.followMs`); in a call (phone call screen, VO-10) follow-up never ends until
  the call does. **Barge-in** (VO-05): while she plays where the source hears her, the engine
  reports `barge` only for the wake word or "stop" (keyword spotting, robust to her own echo, as
  there is no echo cancellation on PC speakers). A barge stops playback at once (`stop` to the device, `hush` to the engine); the
  words after it are the next turn (a steer while the run is steerable). "Stop" alone is
  `InKind::Stop`.
- **D-P6-7: whose voice** (VO-08). Not enrolled (the default): every voice is the owner's, and
  `ask` by voice is never answered by voice: it says "I'll ask on your phone." and asks in the
  first other channel's primary chat, as the Asker does for a scheduled run (AC-10's approval row
  can then be answered from any face). Enrolled ("Alexia, learn my
  voice": three sentences, kept in the plugin's namespace): a `heard` with `speaker: "other"` is
  not a turn (captions still show it), and a spoken yes counts only from the owner's voice.
- **D-P6-8: languages** (VO-09). Whisper detects the language of each utterance; the hub passes
  the last heard `lang` on each `say`; the engine picks that language's voice. The model answers
  in the language it is spoken to without a hint. Default voices: English Kokoro `af_heart`,
  Czech Piper `cs_CZ-jirka-medium`; others download on first use.
- **D-P6-9: which voice speaks** (VO-03, VO-04, VO-14). `live-voice` setting `speaker`:
  `local` (default: Kokoro/Piper, free, on this PC) or `chosen` (each sentence through the
  capability `voice.render`, so whatever the `voice` plugin is set to speaks: Piper, Qwen, a
  cloned voice, fish.audio with expression). `mood` on `say` is passed through to `voice.render`
  and ignored by local voices. Tuning (VO-07): `speed` 0.5–2.0 (engine setting, and the model's
  `tune_voice` tool), volume and quiet volume in kv `_core`/`voice_settings` (the hub's).
- **D-P6-10: quiet hours** (VO-12) are the scheduler's (`_core`/`proactive`.quiet, P3). Inside
  them: replies play at `quietVolume` (default 0.35) instead of `volume` (default 1.0), no chime,
  and nothing unprompted is spoken unless Urgent. Outside them unprompted speech is still off by
  default (`_core`/`voice_settings.speakNotices` false): notices go where P4's follow sends them.
- **D-P6-11: always on, honestly** (VO-15). The PC's mic is open while `voice.session` is
  answered and `_core`/`voice_settings.listening` is true (default true; `alexia-hub speech off`). The Mac
  streams only while it is unlocked and its user was active in the last 5 minutes (presence,
  D-P4-7). Audio before a wake is never written anywhere and never leaves the PC; transcripts
  that are not turns are only captions. The tray/orb shows `state.listening` (V3-7 draws it).
- **D-P6-12: the GPU** (D213, MO-09). `whisper-server` is resident on the GPU. On
  `GpuEvent::StepAside` the hub sends `gpu {allowed: false}` to the engine, which stops it and
  falls back to CPU recognition with whisper `base` until `gpu {allowed: true}` after `GameOver`.
  Voice keeps working during a game, slower.
- **D-P6-13: in a call** (VO-11). `alexia-hub speech call on` (or kv `_core`/`voice_settings.inCall`): the
  hub mixes the PC mic into the output device named in `_core`/`voice_settings.callDevice` (default
  `CABLE Input`, VB-CABLE) and her speech into it too (and quietly to the owner's speakers);
  the owner picks "CABLE Output" as the microphone in the call app. What the others say (the
  default output's loopback, `hub:call`) is captioned. She speaks into the call only when the
  owner asks her something there.
- **D-P6-14: captions** (VO-13) are an SSE stream from the window's server, `GET /api/captions`,
  and a small page `GET /captions` the window can open always-on-top. Lines are the owner's
  partials, her spoken sentences, and (when on) the call's or the screen's loopback
  (`alexia-hub speech captions on`). Nothing is kept.
- **D-P6-15: the iPhone call** (VO-10, D216). The app's Call screen (and the App Shortcut "Call
  Alexia", so "Hey Siri, call Alexia" opens it) holds the voice link open through the phone's
  Rust core with `call {on}`: AVAudioEngine with voice processing (echo cancellation), 16 kHz
  mono, the `audio` background mode while the call lasts. No CallKit, no push (D215). The phone
  has no wake word: the Call screen is the wake.
- **D-P6-16: voice notes to text** (VO-16). Every voice note the gateway hears gets its transcript
  back as a quote under it (Telegram: a reply with a `>` quote, drawn as `<blockquote>` by
  P5-04), with kv `_core`/`voice_transcripts` (default true) to turn it off. The iPhone's
  conversation screen gets hold-to-record, which sends the note as a `Say` file (P6-19).

## Crates and files this phase creates or changes

| Where | P6 content |
|---|---|
| `docs/spec/capabilities.md` | `voice.session` and its engine wire (P6-01) |
| `v3/specs/INTERFACES.md` | §1.1 `alexia-voice`; §2.4 the `speech` channel, transcripts; §2.6 the hub's voice; §2.7 the limb's voice; §2.8 captions; §2.9 the voice link; new §2.11 `alexia-voice`; §2.10 phone voice ops (P6-20) |
| `alexia-voice` (new lib) | `pcm`, `engine`, `policy` (P6-02); `device` (P6-04); `speak` (P6-05); `turns` (P6-06) |
| `v3/Cargo.toml`, `v3/Cargo.lock`, `v3/ci/invariants.mjs` | `cpal`, the new crate and its edges (P6-02); hub/limb lock lines (P6-11, P6-15) |
| `alexia-mesh` | `VOICE_PATH`; `src/voice.rs` the lines; `link.rs`: `dial_voice`, `accept_voice` (P6-03) |
| `alexia-hub` | `src/listen.rs` the engine session and the PC's mic (P6-11); `src/speech.rs` the channel (P6-12); `src/call.rs` in-call and captions (P6-14); `src/main.rs` a few lines each; `tests/voice_day.rs` (P6-21) |
| `alexia-limb` | `src/voice.rs` the Mac's mic and speaker (P6-15) |
| `alexia-gateway` | voice-note transcripts (P6-16) |
| `alexia-api` | `src/captions.rs`, the SSE stream and page (P6-13) |
| `alexia-phone` | voice ops over the voice link (P6-17) |
| `plugins/live-voice` (new) | the engine (P6-07..P6-10); `pnpm-lock.yaml` (P6-07 only) |
| `apps/ios` | Call screen, Siri "Call Alexia" (P6-18); hold-to-record (P6-19) |
| reports | `v3/ops/reports/P6-e2e.md` (P6-22) |

`connect/`, `packages/`, `src-tauri/`, `plugins/voice` and the workflows are not touched. Alexia
Dev (`scripts/dev-app.mjs`) is not used by any task.

## Order of work, and what can start now

Open work on 2026-11-29: P4-43/P4-44 and P5-22 (owner, Mac/iPhone) touch no file a P6 task
touches. Nothing in P6 waits for P4 or P5.

```
START NOW:
P6-01 capabilities.md ── P6-07 live-voice scaffold + session server ─┬─ P6-08 hearing
                                                                     ├─ P6-09 speaking
                                                                     └─ P6-10 whose voice
P6-02 alexia-voice: types, pcm, engine wire, policy ─┬─ P6-04 devices (cpal)
                                                     ├─ P6-05 speaking while thinking
                                                     └─ P6-06 turn-taking
P6-03 mesh: voice link ── P6-17 alexia-phone voice ── P6-18 iOS call ── P6-19 iOS voice notes
P6-13 api: captions          P6-16 gateway: voice notes to text
THEN:
P6-02 + P6-03 + P6-04 ── P6-11 hub: engine session, PC mic ── P6-12 hub: speech channel (+P6-05, P6-06)
P6-03 + P6-04 ── P6-15 limb: Mac mic and speaker
P6-12 + P6-13 ── P6-14 hub: in-call and captions
P6-12 + P6-14 + P6-16 ── P6-21 a voice day, simulated
P6-03 + P6-11..P6-14 + P6-17 ── P6-20 INTERFACES.md
OWNER'S HANDS (last): everything ── P6-22 voice on the PC, the Mac and the iPhone
```

**Can start now: P6-01, P6-02, P6-03, P6-13, P6-16** (no deps); the other 17 follow as their deps merge.

Shared files and the order they force: `alexia-hub/src/main.rs`: P6-11 → P6-12 → P6-14 (a few
lines each). `v3/Cargo.lock`: P6-02 → P6-11, P6-15 (each adds one `alexia-voice` line; the
second rebases with `cargo update -w`). `v3/ci/invariants.mjs`: P6-02 only (it adds the hub and
limb edges ahead). `alexia-voice/src/lib.rs` and `Cargo.toml`: P6-02 only; P6-04/05/06 each
replace one stub file. `plugins/live-voice/{plugin.json, index.js, server.js}`: P6-07 only;
P6-08/09/10 each fill one stub module. `apps/ios/Alexia/Views/ChatView.swift`: P6-18 → P6-19.
`apps/ios/Alexia/Info.plist`: P6-18 only.

**Builds.** Rust is checked per task with the touched crates' commands (*Done when*), on Windows.
`cpal` on Windows CI has no audio device: device tests are `#[ignore]` and run by the owner
(P6-22). Swift is checked by the `ios` job (P5-10). The plugin's tests use fakes for sherpa-onnx
and whisper-server; real models run only on the PC (P6-22).

## Tasks

Crate paths are under `v3/crates/`; app paths under `apps/ios/`.

| ID | Title | Model | Depends on | Touches |
|---|---|---|---|---|
| P6-01 | Capabilities for P6: `voice.session` and the engine wire | opus | none | `docs/spec/capabilities.md` |
| P6-02 | `alexia-voice`: the crate, PCM, the engine wire, voice settings | opus | none | `alexia-voice/{Cargo.toml, src/lib.rs, src/pcm.rs, src/engine.rs, src/policy.rs, src/device.rs, src/speak.rs, src/turns.rs, tests/types.rs}`, `v3/Cargo.toml`, `v3/Cargo.lock`, `v3/ci/invariants.mjs` |
| P6-03 | Mesh: the voice link and its lines | opus | none | `alexia-mesh/{src/types.rs, src/lib.rs, src/voice.rs (new), src/link.rs, tests/voice.rs}` |
| P6-04 | `alexia-voice`: microphones, speakers, loopback | opus | P6-02 | `alexia-voice/{src/device.rs, tests/device.rs}` |
| P6-05 | `alexia-voice`: speaking while thinking | sonnet | P6-02 | `alexia-voice/{src/speak.rs, tests/speak.rs}` |
| P6-06 | `alexia-voice`: turn-taking, barge-in, follow-up | opus | P6-02 | `alexia-voice/{src/turns.rs, tests/turns.rs}` |
| P6-07 | live-voice: the plugin, its downloads, the session server | sonnet | P6-01 | `plugins/live-voice/{plugin.json, package.json, README.md, index.js, server.js, fetch.js, wav.js, hear.js, speak.js, speaker.js, test/server.test.js, test/fetch.test.js}`, `pnpm-lock.yaml` |
| P6-08 | live-voice: hearing (VAD, wake word, whisper on the GPU, languages) | sonnet | P6-07 | `plugins/live-voice/{hear.js, vad.js, wake.js, stt.js, test/hear.test.js, test/stt.test.js}` |
| P6-09 | live-voice: speaking (local voices, chosen voice, tuning, expression) | sonnet | P6-07 | `plugins/live-voice/{speak.js, tts.js, test/speak.test.js, test/tts.test.js}` |
| P6-10 | live-voice: knows your voice | sonnet | P6-07 | `plugins/live-voice/{speaker.js, test/speaker.test.js}` |
| P6-11 | Hub: the engine session and the PC's own mic | opus | P6-02, P6-03, P6-04 | `alexia-hub/{src/listen.rs (new), src/main.rs, Cargo.toml}`, `v3/Cargo.lock` |
| P6-12 | Hub: the speech channel | opus | P6-05, P6-06, P6-11 | `alexia-hub/{src/speech.rs (new), src/main.rs}` |
| P6-13 | Window: live captions stream and page | sonnet | none | `alexia-api/{src/captions.rs (new), src/lib.rs, tests/captions.rs}` |
| P6-14 | Hub: in-call mode and captions | sonnet | P6-12, P6-13 | `alexia-hub/{src/call.rs (new), src/main.rs}` |
| P6-15 | Limb: the Mac's mic and speaker over the voice link | sonnet | P6-03, P6-04 | `alexia-limb/{src/voice.rs (new), src/cli.rs, Cargo.toml, tests/voice.rs}`, `v3/Cargo.lock` |
| P6-16 | Gateway: voice notes to text | sonnet | none | `alexia-gateway/{src/voice.rs, src/gateway.rs, tests/voice_notes.rs}` |
| P6-17 | `alexia-phone`: voice over the voice link | opus | P6-03 | `alexia-phone/{src/phone.rs, src/ffi.rs, tests/voice.rs}` |
| P6-18 | iOS: call her like a phone | sonnet | P6-17 | `apps/ios/Alexia/{Voice/CallView.swift, Voice/CallAudio.swift, Intents/CallAlexiaIntent.swift, Intents/AlexiaShortcuts.swift, Core/Core.swift, Views/ChatView.swift, Info.plist}`, `apps/ios/AlexiaKit/{Sources/AlexiaKit/VoiceWire.swift, Tests/AlexiaKitTests/VoiceWireTests.swift}` |
| P6-19 | iOS: voice notes from the phone | sonnet | P6-18 | `apps/ios/Alexia/{Voice/Recorder.swift, Views/ChatView.swift}`, `apps/ios/AlexiaKit/{Sources/AlexiaKit/VoiceNote.swift, Tests/AlexiaKitTests/VoiceNoteTests.swift}` |
| P6-20 | INTERFACES.md for P6 | opus | P6-03, P6-11, P6-12, P6-13, P6-14, P6-17 | `v3/specs/INTERFACES.md` |
| P6-21 | A voice day, simulated | sonnet | P6-12, P6-14, P6-16 | `alexia-hub/tests/voice_day.rs (new)` |
| P6-22 | Owner: voice on the PC, the Mac and the iPhone | sonnet | P6-08, P6-09, P6-10, P6-15, P6-18, P6-19, P6-21 | `v3/ops/reports/P6-e2e.md` |
| P6-23 | Follow-up: only the owner's voice once enrolled and in calls; urgent notices spoken | opus | none (P6 merged) | `alexia-voice/{src/turns.rs, tests/turns.rs}`, `alexia-hub/src/speech.rs`, `alexia-gateway/{src/channel.rs, src/gateway.rs, tests/unprompted.rs (new)}` |
| P6-24 | Follow-up: `voice.render` gives WAV and takes a mood | sonnet | none (P6 merged) | `plugins/voice/{render.js (new), index.js, test/render.test.js (new)}` |

22 tasks: 8 opus (new cross-crate interfaces, audio threads, the turn machine, the hub's
concurrency, FFI), 14 sonnet.

## Owner needs

Asked now so nothing waits. None blocks a task before P6-22; each default lets the build go on.

1. **The wake phrase.** Default "Hey Alexia" (also "Alexia" alone during follow-up). Another, or
   a Czech one ("Ahoj Alexie")? Open-vocabulary spotting means any phrase works without training.
2. **Languages and voices.** Default Czech and English: English Kokoro `af_heart` (female),
   Czech Piper `cs_CZ-jirka-medium` (male; the only free Czech Piper voice). Others?
3. **Microphone permission.** PC: Settings → Privacy → Microphone → "Let desktop apps access your
   microphone" on. Mac: allow `alexia-limb` under Privacy → Microphone when asked (P6-22 checks).
   iPhone: allow the microphone when the Call screen first opens.
4. **Always listening.** Default on for the PC and the Mac (D-P6-11): nothing before the wake
   word is kept or leaves the PC. `alexia-hub speech off` stops it. Agree?
5. **Enrolment** (VO-08). Say "Alexia, learn my voice" and three sentences once. Until then
   everyone in the room counts as you, and approvals are never taken by voice (D-P6-7).
6. **Downloads.** About 1.3 GB once, on the PC (whisper `large-v3-turbo` ~550 MB, whisper
   `base` 148 MB, Kokoro ~330 MB, Piper Czech ~60 MB, wake word, VAD and speaker models ~50 MB),
   about 1.5 GB of video memory while resident. Default: downloaded when the plugin is enabled.
7. **In calls** (VO-11). Install VB-CABLE on the PC (free, vb-audio.com) if you want her in your
   calls. Default: in-call mode off and nothing installed.
8. **Out loud, unprompted.** Default off: notices are never spoken unless asked (D-P6-10). Quiet
   hours volume 35 %. Change either?
9. **Expression** (VO-14). Free local voices are not expressive. Expressive speech needs the
   `voice` plugin set to "fish.audio, with expression" and a fish.audio key (a paid account
   beyond its free credit). Default: local voice, no key.
10. **Act silently** (D214). Proposed: listening, transcribing and speaking are local and silent;
    speaking into a call is outward-facing, so it happens only when you ask in that call.

## INTERFACES.md additions this phase makes

Written by P6-20, after P6-03, P6-11..P6-14 and P6-17 merge. Until then each task's *Interfaces*
section and this file are the contract.

1. §1.1: `alexia-voice` (lib, deps `alexia-store`; external `cpal`); `alexia-hub` and
   `alexia-limb` may depend on it. `alexia-phone` does not (Swift owns the phone's audio).
2. New §2.11 `alexia-voice`: `pcm`, `engine`, `policy`, `device`, `speak`, `turns`.
3. §2.9: `VOICE_PATH`, `VoiceUp`/`VoiceDown`, `Node::dial_voice`, `Node::accept_voice`.
4. §2.4: the `speech` channel (named by the hub), `voice_transcripts` kv.
5. §2.6: `alexia-hub speech on|off|status|devices|call on|off|captions on|off`; `listen.rs`,
   `speech.rs`, `call.rs`; GPU step-aside tells the engine.
6. §2.7: the limb's voice (`alexia-limb speech on|off|devices`).
7. §2.8: `GET /api/captions`, `GET /captions`, `Api::captions`.
8. §2.10: the phone's `voice.*` ops.
9. §3.6: `voice.session` and the engine wire (P6-01).

## Risky or unclear

- **sherpa-onnx in Node on Windows.** `sherpa-onnx-node` ships prebuilt addons for win-x64 and
  darwin-arm64; whether they load in the Node the hub runs plugins with is unproven here. P6-07
  pins the version and its test loads it; if it does not load, the fallback is spawning
  sherpa-onnx's prebuilt command-line programs from its GitHub release (`proc.spawn`) inside the
  same `hear.js`/`speak.js`/`speaker.js` seams, which costs some latency and no design change.
- **whisper.cpp's cuBLAS build** needs the CUDA runtime DLLs next to it (the release zip carries
  them). If `whisper-server` will not start on the GPU, the engine uses the CPU build with
  `base` (slower: ~1–2 s an utterance instead of ~0.3 s). Both are pinned to the voice plugin's
  whisper.cpp release (`b4938`) or newer, chosen in P6-07.
- **No echo cancellation on the PC and Mac speakers** (cpal has none). Barge-in on speakers is
  therefore the wake word or "stop" only (D-P6-6), everywhere, the iPhone call included. Barging
  on any speech (a headset, or the iPhone's echo cancellation) is a later setting, not built here.
- **Microphone access from a background process.** The hub is started hidden through WMI and the
  limb by launchd. Windows may need "desktop apps" mic access on; macOS attributes the mic to the
  unbundled `alexia-limb` binary and may never show the prompt. P6-11 and P6-15 log one sentence
  when a mic gives only silence for 60 s; P6-22 checks both. If macOS refuses, the fallback is
  running the limb's voice from the Alexia Mac app's process (a V3-7 task, not here).
- **8 GB of video memory** (D213): whisper turbo ~1.5 GB resident, plus embeddings, plus vision on
  demand. Games make it step aside to CPU (D-P6-12), so voice slows rather than stops.
- **Always-on audio from the Mac** is ~43 kB/s over the mesh while the Mac is in use (D-P6-11).
  On the home Wi-Fi that is nothing; over Tailscale on a phone hotspot it is about 150 MB an hour.
  P6-15 stops streaming when the hub link is relayed (`Reach::Relayed`).
- **Kokoro has no Czech.** Czech speech is Piper's single male voice, flat; a cloned Czech voice
  is possible through `speaker: chosen` with Qwen or fish.audio (owner need 9).
- **Wake words from the TV.** Open-vocabulary spotting is less precise than a trained model. The
  threshold is a setting (`wake_threshold`); enrolment (VO-08) plus `only_owner_wakes` (off by
  default) shuts out other voices. A trained openWakeWord model is the upgrade if it misfires.
- **Speaking in calls** routes the owner's real microphone through the PC (VB-CABLE): ~40 ms more
  latency, and if the hub stops mid-call the owner's mic in the call goes silent. P6-14 keeps
  the passthrough in its own task so a hub stop ends it cleanly; the owner can switch the call
  app back to the real mic.
- **The hub off** (D211): the Mac's fallback brain does Telegram only; voice needs the PC.
- **Scope.** 16 features, 22 tasks. If it runs long, ship P6-01..P6-12, P6-15, P6-16 (talk to her
  on the PC and the Mac) and move P6-13, P6-14 and P6-17..P6-19 (captions, calls, the iPhone) to
  a P6b without changing the rest.

## CEO note (CEO #31): no plugin name in core
`"voice"` quoted in v3 core source names the v2 `voice` plugin (invariant 1). So the hub and limb
CLI subcommand is `speech` (`alexia-hub speech on|off|status|devices|call|captions`,
`alexia-limb speech on|off|devices`), the limb kv key is `_limb`/`speech`, the core settings key is
`_core`/`voice_settings`, the mesh operation and the hub channel are `speech`. Identifiers such as
`voice_open` or `KV_VOICE` are fine; only the quoted word `"voice"` is not.
