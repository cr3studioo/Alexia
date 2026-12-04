# P7: Everything else (V3-7)

> Planned 2026-12-02 from `v3-plan.md` (the authority: *Shape*, D209–D217, *V3-7*), `Alexia.md`
> (*The load-bearing invariant*, *Architecture*, *The plugin contract*, *The agent loop*),
> `v3/specs/INTERFACES.md` (§0, §1.1, §2.2–§2.8, §3, §7, §8), `v3/specs/P6/PHASE.md`,
> `docs/spec/capabilities.md` and the code under `v3/crates/`, `plugins/`, `packages/`,
> `src-tauri/` and `apps/ios` as on `cr3studioo/v3` at `1a6e2d03` (2026-12-02: P0–P5 done, P6 20
> of 22 merged, P6-21 running, P6-22 the owner's). Feature titles are from `v3/picks.md`.

## Goal

Everything the owner picked that is not speed, devices, the phone or voice, built **as plugins
wherever the contract can carry it**. She researches in the background and checks facts with
sources (RS); she reads YouTube videos and papers, writes reports and slides, analyses data,
tutors maths and translates documents. She works on the owner's code: Codex, OpenCode and Orca
beside Claude Code, approvals for coding agents answered from Telegram, repos, CI, issues,
release notes and her own new plugins (DV). She edits video and audio (MD-09). She keeps a life
log (sleep, fitness, medication, habits, journal), plans meals, compares prices, tracks orders
and suggests things by the weather (LF). She fills and submits web forms and buys things, asking
every time (AC). She can be reached on WhatsApp, iMessage, Discord, Signal and email, and never
writes to anyone but the owner there (CH, D217). A small orb on the PC desktop shows her mood,
reacts to the PC and to music, and gets out of the way (CO). She reads the room, says what she
can't do yet, celebrates wins, adapts her style and grows a bond (PE, CO-05, CO-14). Owners and
plugin authors get SDKs in Rust and Python, skins, scanned submissions, a visual automation
builder, n8n-style bridges, one-click MCP import, incoming webhooks and an API for scripts (EX).

## Feature IDs (the owner's picks)

| ID | Title | Task, or already done |
|---|---|---|
| RS-01 | Background deep research | P7-12 |
| RS-02 | Fact-check | P7-12 |
| RS-03 | Read anything | **Done**: `plugins/documents` (`document.extract`: PDF, Office, EPUB, web pages, code), `plugins/ocr` (`image.ocr`), `plugins/page-watch` (`page.text`), photos on Telegram (CH-06, `alexia-gateway`) |
| RS-04 | YouTube Q&A | P7-13 |
| RS-05 | Buying research | P7-18 |
| RS-06 | Papers explained | P7-13 |
| RS-07 | Deep-thinking switch | P7-03 |
| RS-08 | Shows her plan first | P7-04 |
| RS-09 | Reports and slides | P7-14 |
| RS-10 | Data analysis | P7-15 |
| RS-11 | Maths and physics tutor | P7-16 |
| RS-12 | Translates documents | P7-17 |
| RS-13 | Private web search on the hub | P7-12 (`web.search` from the hub's own `plugins/web-research`, no account, no key) |
| RS-14 | Local OCR and vision | **Done**: `plugins/ocr` (Windows/macOS built-in OCR) and `vision.describe` answered by the host with the local vision model (`v3/crates/alexia-core/src/upcalls.rs`, `local.rs` `LocalJobs::describe`, P2-34) |
| DV-01 | Claude Code as a worker | **Done**: `plugins/claude-code` (`code.task`); approvals for it are DV-03 (P7-22) |
| DV-02 | Codex and OpenCode workers | P7-21 |
| DV-03 | Approve agent prompts from Telegram | P7-22 |
| DV-04 | Knows your repos | P7-23 |
| DV-05 | CI watcher | P7-24 |
| DV-06 | Issue and PR triage | P7-24 |
| DV-07 | Orca from chat | P7-21 |
| DV-08 | Writes her own plugins | P7-25 |
| DV-09 | Local code model | P7-03 (on the CPU, D-P7-5) |
| DV-10 | Preview links on the phone | P7-24 |
| DV-11 | Explains logs and errors | P7-23 |
| DV-12 | Release notes | P7-23 |
| MD-07 | Image generation on the 4060 Ti | **Done**: `plugins/media` (`image.generate` through ComfyUI on this PC; `render.js`, `launch.js`), held during games by the hub's `gpu::Watch` (`alexia-hub/src/main.rs` step 11, P2-62) |
| MD-08 | Image editing | **Done**: `plugins/media` (`image.edit`, `plugins/media/edit/`) |
| MD-09 | Video and audio tools | P7-26 |
| LF-04 | Sleep data | P7-27 (from the iPhone), P7-28 |
| LF-05 | Fitness log | P7-27, P7-28 |
| LF-06 | Meals and groceries | P7-30 |
| LF-07 | Medication reminders | P7-29 |
| LF-08 | Habit tracker | P7-29 |
| LF-12 | Price comparison | P7-18 |
| LF-13 | Weather-aware suggestions | P7-31 |
| LF-14 | Journal and mood | P7-29 |
| LF-16 | Order tracking | P7-20 |
| AC-04 | Complaint and refund emails | P7-20 |
| AC-05 | Fills and submits web forms | P7-19 |
| AC-06 | Purchases → Ask every time | P7-19 |
| CH-10 | WhatsApp channel | P7-05, P7-06, P7-07 |
| CH-11 | iMessage channel | P7-05, P7-06, P7-08 |
| CH-12 | Discord bot | P7-05, P7-06, P7-09 |
| CH-13 | Signal channel | P7-05, P7-06, P7-10 |
| CH-14 | Email channel | P7-05, P7-06, P7-11 |
| CO-04 | Reacts to your PC | P7-32 |
| CO-05 | Bond that grows | P7-34 |
| CO-06 | Moods and expressions | P7-32, P7-33 |
| CO-07 | Quiet mode and click-through | P7-33 |
| CO-08 | Reacts to music | P7-32, P7-33 |
| CO-14 | Conversation styles | P7-34 |
| EX-02 | Plugin library | **Done**: `v3/crates/alexia-api/src/library.rs` (registry, checksum-verified install, P2D); P7-37 adds the scan |
| EX-03 | Skills library | **Done**: `v3/crates/alexia-api/src/library.rs` (skills from the shelf) and `alexia_core::prompt::Skills` (`v3/crates/alexia-core/src/prompt.rs`) |
| EX-04 | SDKs in Rust, TypeScript and Python | TypeScript **done** (`packages/sdk`, `packages/create-plugin`); Rust and Python P7-35 |
| EX-05 | Skins and mods | P7-36 |
| EX-06 | Scanned submissions | P7-37 |
| EX-07 | Visual automation builder | P7-39 |
| EX-08 | n8n / Zapier / IFTTT bridges | P7-38 (in), P7-39 (out) |
| EX-09 | One-click MCP import | P7-37 |
| EX-10 | Incoming webhooks | P7-38 |
| EX-11 | API for your scripts | P7-38 |
| PE-01 | Personas | **Done**: `plugins/persona` (saved personalities, switch, per-channel `use_on`; `persona.personality` read by core, `alexia-core/src/prompt.rs` `About.personality`) |
| PE-02 | Editable personality file | **Done**: `plugins/persona` (`edit_doc` + Edit on a row: the owner writes the personality text, same checks as Adapt) |
| PE-03 | A name she calls you | **Done**: `plugins/memory/profile.js` (a pinned "wants to be called …" note goes first in `memory.profile`, which core puts in every system prompt) |
| PE-04 | Reads the room | P7-04 |
| PE-06 | Says what she can't do yet | P7-04 |
| PE-08 | Celebrates wins | P7-04 (`turn.finished`), P7-34 |

Every task also rests on P7-01 (the contracts) and P7-02 (the new plugins' packages); P7-40 is
the owner's proof.

## Done when

`v3-plan.md` gives V3-7 no done-when. Proposed (the owner may change it), one sentence per area:

1. **Research:** "Research X in the background" answers later in the same chat with a sourced
   report, "is it true that …" comes back with each claim marked and linked, and a YouTube link
   or an arXiv id can be asked about.
2. **Dev:** from Telegram the owner asks what changed in a repo, is told when CI fails, approves a
   Claude Code permission prompt with a button, starts a Codex or Orca job, and gets release notes.
3. **Media:** "cut the first 10 seconds and make it an mp3" on a video file works on the PC.
4. **Life:** last night's sleep from the iPhone is in the morning brief; a medication reminder
   asks "taken?"; a habit streak and a journal entry with a mood are kept; a grocery list is made
   from a meal plan; rain at the time she says to leave adds "take an umbrella".
5. **Acting:** a web form is filled and submitted after one yes; a purchase always asks with the
   total, in every permission mode; a complaint email is drafted from the order mail and sent only
   after a yes; an order's status is known from mail.
6. **Channels:** the owner can talk to her from WhatsApp, iMessage, Discord, Signal and email,
   and nothing is ever sent to anyone else from those accounts.
7. **Companion:** the orb on the PC desktop changes with her mood, reacts to a game starting and to
   music playing, can be made click-through and quiet from the tray; she celebrates a win the
   owner mentions and answers in the style chosen with `/style`.
8. **Extending:** a Rust and a Python plugin built from the SDKs run unchanged; a skin changes the
   window; a library install shows its scan; a Claude Desktop MCP server is imported in one click;
   a script calls the API with its token; a webhook from n8n on the PC runs an automation built
   on the automations page.

**Proven by:** each task's tests; `node v3/ci/invariants.mjs`; `pnpm check`; per touched crate
`cargo fmt --all --check`, `cargo clippy -p <crate> --all-targets -- -D warnings`,
`cargo test -p <crate>` with `CARGO_BUILD_JOBS=1` (16 GB machine; the CEO runs the full workspace
after merges, as in P6); and P7-40 on the owner's devices (`v3/ops/reports/P7-e2e.md`).

## Decisions (planner; the owner may overrule)

- **D-P7-1: new channels are plugins.** WhatsApp, iMessage, Discord, Signal and email are plugins
  that provide the service capabilities `chat.poll`, `chat.send` (and optionally `chat.edit`,
  `chat.react`, `chat.typing`). Core gets **one** generic adapter, `alexia_gateway::bridge`
  (P7-05), which turns any provider into a gateway `Channel`, and the hub (P7-06) finds the
  providers through `McpHost::tools()`. The channel's name is data the plugin declares in the
  `chat.poll` tool's `_meta` key `alexia/service` (`"whatsapp"`); no v3 source names one. Delete
  the plugin folder: the channel disappears from the `ChannelSet`, nothing else changes. Telegram
  stays compiled in (INTERFACES §8 item 1); the exception is not widened.
- **D-P7-2: she never writes to anyone but the owner (D217), enforced twice.** (a) Core: a bridge
  channel answers only chats paired by the six-digit code (kv `_core`/`bridge_owners.<service>`)
  and refuses `send`/`notify`/`ask` to any other chat id. (b) Plugins that speak through the
  owner's **own** account (WhatsApp linked device, iMessage, Signal linked device) read and write
  only the owner's self-chat ("Message yourself", "Note to Self", the owner's own handle) and
  refuse any other recipient in code. Discord is a bot (its own account); email is a mailbox the
  owner creates for her. Guests on bridge channels are not in P7.
- **D-P7-3: few core changes, each in its own task.** Core changes only where the contract cannot
  carry the feature: the router (RS-07, DV-09, P7-03), the agent loop and prompt (RS-08, PE-04,
  PE-06 and the `turn.finished` fan-out for PE-08/CO-05, P7-04), the bridge (P7-05, P7-06), the
  orb's moods (P7-32), skins (P7-36), scanning and MCP import (P7-37), the script API and webhooks
  (P7-38) and the automations page (P7-39). Everything else is a plugin.
- **D-P7-4: purchases and submits ask every time (AC-06, D214)**, in every permission mode, and are
  never on the silent list. `browser-pilot` gains `browser.submit` (`openWorldHint: true`), which
  always puts an `elicitation/create` to the owner first (P3-35: the gateway asks in the chat the
  turn came from) naming the page, the form and, for a purchase, the total. `browser.click` on a
  button whose text or role reads as submit/buy/pay/order (English and Czech word list) is routed
  through the same question. No card number is ever typed by Alexia: a payment form is left for
  the owner ("Finish the payment yourself on this page").
- **D-P7-5: the local code model runs on the CPU (DV-09).** D213 keeps the GPU for speech, vision,
  embeddings and images. `LocalJobs` serves `Job::Code` with `gpu_layers = 0`, only when the owner
  pinned a local model for code (`alexia-hub models use code local:<id>`) or local-only mode is on
  (TR-10). Free cloud stays first otherwise (D212). Default suggestion: Qwen2.5-Coder 7B Q4_K_M
  (~4.7 GB RAM).
- **D-P7-6: deep thinking (RS-07)** is `/think` (on|off for the conversation, or `/think <task>`
  for one turn): the router asks reasoning-capable free models first (`catalog::reasons(id)`), the
  turn always takes the task lane, and the step ceiling is doubled. Never a paid model (D212).
- **D-P7-7: plan first (RS-08)** is kv `_core`/`plan_first` = `off` | `big` (default) | `always`,
  and `/plan <task>`. With `big`, a task-lane owner turn first asks a `Job::Plan` model for a
  numbered plan without tools; three or more steps are shown and asked ("Go ahead?"), fewer go
  straight on with the plan kept as context. Proactive and scheduled runs never ask; the plan goes
  to the trace.
- **D-P7-8: health comes from the iPhone app** (HealthKit: sleep, workouts, steps, resting heart
  rate) as `sense` batches with cap `health.record` (hub-only, camelCase, like P5's
  `location.record`), provided by the new `life-log` plugin. v2's `apple-context` (Hozz export via
  iCloud) is left as it is; the two never share storage.
- **D-P7-9: the orb is a page the hub serves** (`GET /orb`, `GET /api/orb` SSE, like P6's
  captions) shown by the Windows app in a transparent, always-on-top, optionally click-through
  window (P7-33). The hub computes the mood from bus events (P7-32); music is the capability
  `music.now` (plugin `now-playing`), polled only while someone watches the orb. No character, no
  face (D217): a coloured orb with a few expressions (calm, thinking, listening, speaking, happy,
  concerned, sleepy, playful). The Mac is not given an orb in P7.
- **D-P7-10: scripts and webhooks use the one port the hub has** (127.0.0.1, D-P2D-2), never
  exposed. Scripts send `Authorization: Bearer <script token>` (32 random bytes, kept in the
  keychain as `_core.script_token`, printed once by `alexia-hub api token`). A webhook is
  `POST /hook/<name>` with its own secret; it becomes a one-shot scheduler job
  (`Trigger::At { now }`), so the proactive rules apply (D214: silent only for reads and the
  owner's `_core`/`silent` list, open-world always asks, quiet hours hold it). The payload is
  untrusted data (`prompt::untrusted`). Zapier and IFTTT can reach it only through a tunnel the
  owner sets up themselves (documented, not built: both need paid plans for webhooks, D212); n8n runs
  locally for free.
- **D-P7-11: SDKs are Apache-2.0 and outside the v3 workspace** (`sdk/rust/alexia-sdk`,
  `sdk/python/alexia_sdk`), like `packages/sdk`. Neither is a workspace member; core depends on
  neither.
- **D-P7-12: one task adds every new npm dependency** (P7-02: each new plugin's `package.json` and
  `pnpm-lock.yaml`), so the plugin tasks that follow never touch the lockfile and can run in
  parallel. A plugin task that finds it needs another dependency asks the coordinator; it does
  not edit the lockfile.
- **D-P7-13: new plugin ids are hyphenated** (`whatsapp-chat`, `weather-desk`, `life-log`, …).
  Invariant check 1 greps v3 source for every plugin id; a bare word like `signal` or `weather`
  already appears in core (`tokio::signal`) and would fail CI.

## Crates, plugins and files this phase creates or changes

| Where | P7 content |
|---|---|
| `docs/spec/capabilities.md`, `v3/specs/INTERFACES.md` | the P7 capabilities and every new Rust shape (P7-01) |
| `pnpm-lock.yaml`, `plugins/*/package.json` | every new plugin's package and npm deps (P7-02) |
| `alexia-core` | `router.rs`, `catalog.rs`, `local.rs`, `commands.rs` (P7-03); `agent.rs`, `prompt.rs`, `lane.rs`, `commands.rs` (P7-04) |
| `alexia-gateway` | `src/bridge.rs` (new), `src/ask.rs` (`ChannelSet` add/remove/changed), `src/gateway.rs` (pollers follow the set), `src/lib.rs` (P7-05) |
| `alexia-hub` | `src/bridges.rs` (new, P7-06); `src/orb.rs` (new, P7-32); `src/phone_feed.rs` `SENSE_CAPS` (P7-27); `src/main.rs` a few lines each (P7-06 → P7-32 → P7-38) |
| `alexia-api` | `src/orb.rs` (P7-32, with stubs `skins.rs`, `imports.rs`, `scripts.rs`, `automations.rs`); `skins.rs` (P7-36); `imports.rs`, `scan.rs`, `library.rs`, `plugins.rs` (P7-37); `scripts.rs`, `gate.rs` (P7-38); `automations.rs` (P7-39) |
| `src-tauri` | `src/orb.rs` (new), `src/main.rs` tray items, `capabilities/orb.json` (P7-33) |
| `packages/ui` | `src/theme.ts` skins (P7-36) |
| `apps/ios` | `Alexia/Sense/Health.swift`, `HealthSync.swift`, entitlements, Info.plist; `AlexiaKit` `HealthRow.swift` (P7-27) |
| existing plugins | `web-research` (P7-12), `study-desk` (P7-16), `documents` (P7-17), `browser-pilot` (P7-19), `mail-desk` (P7-20), `claude-code` (P7-22), `persona` (P7-34) |
| new plugins | `whatsapp-chat`, `imessage-chat`, `discord-chat`, `signal-chat`, `email-chat`, `source-reader`, `report-maker`, `data-desk`, `shopping`, `code-workers`, `dev-desk`, `plugin-smith`, `av-tools`, `life-log`, `kitchen`, `weather-desk`, `now-playing`, `hook-bridge` |
| `sdk/` (new) | `sdk/rust/alexia-sdk`, `sdk/python` (P7-35) |
| reports | `v3/ops/reports/P7-e2e.md` (P7-40) |

`connect/`, `alexia-store`, `alexia-mcp`, `alexia-scheduler`, `alexia-mesh`, `alexia-phone`,
`alexia-voice`, `alexia-limb`, `packages/core`, `packages/sdk`, `.github/workflows/` and
`tauri.conf.json`/`tauri.macos.conf.json` are not touched. Alexia Dev (`scripts/dev-app.mjs`) is
used by no task.

## Order of work, and what can start now

Open work on 2026-12-02: P6-21 (`alexia-hub/tests/voice_day.rs`) and P6-22 (owner) touch no file
a P7 task touches. Nothing in P7 waits for P6.

```
START NOW:
P7-01 contracts ─┬─ P7-03 core: think + code model ── P7-04 core: plan, room, can't, turn.finished
                 ├─ P7-05 gateway: bridge ── P7-06 hub: bridges ── P7-32 orb feed (+api stubs) ─┬─ P7-33 orb window
                 │                                                                              ├─ P7-36 skins
                 │                                                                              ├─ P7-37 scan + MCP import
                 │                                                                              └─ P7-38 scripts + hooks ── P7-39 automations
                 ├─ P7-12 web-research   P7-17 documents   P7-19 browser-pilot   P7-20 mail-desk
                 ├─ P7-27 iPhone health  P7-34 persona     P7-35 SDKs
P7-02 packages ──┴─(with P7-01) P7-07..P7-11 channels, P7-13..P7-15, P7-18, P7-21, P7-23, P7-25,
                   P7-26, P7-28, P7-30, P7-31 plugins;  P7-16 study-desk (P7-02 only)
P7-22 claude-code approvals (no deps)
THEN: P7-23 ── P7-24 dev-desk GitHub;  P7-28 ── P7-29 life-log part 2
OWNER'S HANDS (last): everything ── P7-40
```

**Can start now: P7-01, P7-02, P7-22.** After P7-01 and P7-02 merge, about 25 plugin tasks can
run side by side (the CEO's limit of 4 workers at a time still applies).

Shared files and the order they force: `alexia-core/src/commands.rs` and `router.rs`: P7-03 →
P7-04. `alexia-hub/src/main.rs`: P7-06 → P7-32 → P7-38. `alexia-api/src/lib.rs`: P7-32 only (it
adds every P7 module as a stub with its route merge); P7-36..P7-39 each replace one stub.
`alexia-api/src/gate.rs`: P7-38 only. `plugins/dev-desk/{index.js, plugin.json}`: P7-23 → P7-24.
`plugins/life-log/{index.js, plugin.json}`: P7-28 → P7-29. `pnpm-lock.yaml` and every new
`package.json`: P7-02 only. `docs/spec/capabilities.md`, `INTERFACES.md`: P7-01 only.

## Tasks

Crate paths are under `v3/crates/`.

| ID | Title | Model | Depends on | Touches |
|---|---|---|---|---|
| P7-01 | Contracts for P7: capabilities and interfaces | opus | none | `docs/spec/capabilities.md`, `v3/specs/INTERFACES.md` |
| P7-02 | New plugins' packages and the lockfile | sonnet | none | 18 new `plugins/<id>/package.json`, `plugins/study-desk/package.json`, `pnpm-lock.yaml` |
| P7-03 | Core: deep-thinking switch and the local code model | opus | P7-01 | `alexia-core/{src/router.rs, src/catalog.rs, src/local.rs, src/commands.rs, src/lane.rs, src/chat.rs, tests/think.rs, tests/code_model.rs}` |
| P7-04 | Core: plan first, reads the room, says what she can't do, turn.finished | opus | P7-03 | `alexia-core/{src/agent.rs, src/prompt.rs, src/commands.rs, src/plan.rs (new), src/room.rs (new), src/lib.rs, src/lane.rs, src/chat.rs, tests/plan_first.rs, tests/room.rs, tests/turn_finished.rs}` |
| P7-05 | Gateway: channels that plugins provide | opus | P7-01 | `alexia-gateway/{src/bridge.rs (new), src/ask.rs, src/gateway.rs, src/lib.rs, tests/bridge.rs}` |
| P7-06 | Hub: plugin channels found, wired and paired | opus | P7-05 | `alexia-hub/{src/bridges.rs (new), src/main.rs, tests/bridges.rs}` |
| P7-07 | whatsapp-chat: WhatsApp, self-chat only | sonnet | P7-01, P7-02 | `plugins/whatsapp-chat/**` (not package.json) |
| P7-08 | imessage-chat: iMessage on the Mac, own handle only | sonnet | P7-01, P7-02 | `plugins/imessage-chat/**` (not package.json) |
| P7-09 | discord-chat: a Discord bot for the owner | sonnet | P7-01, P7-02 | `plugins/discord-chat/**` (not package.json) |
| P7-10 | signal-chat: Signal Note to Self | sonnet | P7-01, P7-02 | `plugins/signal-chat/**` (not package.json) |
| P7-11 | email-chat: a mailbox she reads and answers | sonnet | P7-01, P7-02 | `plugins/email-chat/**` (not package.json) |
| P7-12 | web-research: quick search, fact-check, deep research in the background | sonnet | P7-01 | `plugins/web-research/{plugin.json, index.js, worker.py, deep.js (new), factcheck.js (new), skills/fact-check/SKILL.md (new), skills/deep-research/SKILL.md (new), test/deep.test.js, test/factcheck.test.js, test/test_worker.py}` |
| P7-13 | source-reader: YouTube and papers | sonnet | P7-01, P7-02 | `plugins/source-reader/**` (not package.json) |
| P7-14 | report-maker: reports and slides | sonnet | P7-01, P7-02 | `plugins/report-maker/**` (not package.json) |
| P7-15 | data-desk: data analysis and charts | sonnet | P7-01, P7-02 | `plugins/data-desk/**` (not package.json) |
| P7-16 | study-desk: maths and physics tutor | sonnet | P7-02 | `plugins/study-desk/{plugin.json, index.js, tools.js, maths.js (new), skills/tutor/SKILL.md (new), test/maths.test.js (new)}` |
| P7-17 | documents: translate a document | sonnet | P7-01 | `plugins/documents/{plugin.json, index.js, translate.js (new), test/translate.test.js (new)}` |
| P7-18 | shopping: buying research and price comparison | sonnet | P7-01, P7-02 | `plugins/shopping/**` (not package.json) |
| P7-19 | browser-pilot: submit forms, buy only with a yes | sonnet | P7-01 | `plugins/browser-pilot/{plugin.json, index.js, pilot.js, submit.js (new), extension/content.js, test/submit.test.js (new)}` |
| P7-20 | mail-desk: orders and complaint emails | sonnet | P7-01 | `plugins/mail-desk/{plugin.json, index.js, orders.js (new), complaint.js (new), test/orders.test.js, test/complaint.test.js}` |
| P7-21 | code-workers: Codex, OpenCode and Orca | sonnet | P7-01, P7-02 | `plugins/code-workers/**` (not package.json) |
| P7-22 | claude-code: approve its prompts from Telegram | opus | none | `plugins/claude-code/{index.js, plugin.json, approve.js (new), approve-server.js (new), test/approve.test.js (new)}` |
| P7-23 | dev-desk: repos, logs and release notes | sonnet | P7-01, P7-02 | `plugins/dev-desk/**` (not package.json) |
| P7-24 | dev-desk: CI, issues and PRs, previews on the phone | sonnet | P7-23 | `plugins/dev-desk/{plugin.json, index.js, github.js (new), ci.js (new), triage.js (new), test/github.test.js, test/ci.test.js}` |
| P7-25 | plugin-smith: she writes her own plugins | sonnet | P7-01, P7-02 | `plugins/plugin-smith/**` (not package.json) |
| P7-26 | av-tools: video and audio | sonnet | P7-01, P7-02 | `plugins/av-tools/**` (not package.json) |
| P7-27 | iPhone: health to the hub | sonnet | P7-01 | `apps/ios/Alexia/{Sense/Health.swift, Sense/HealthSync.swift, Background/Refresh.swift, Alexia.entitlements, Info.plist}`, `apps/ios/AlexiaKit/{Sources/AlexiaKit/HealthRow.swift, Tests/AlexiaKitTests/HealthRowTests.swift}`, `apps/ios/project.yml`, `alexia-hub/src/phone_feed.rs` |
| P7-28 | life-log: sleep and fitness | sonnet | P7-01, P7-02 | `plugins/life-log/**` (not package.json) |
| P7-29 | life-log: medication, habits, journal and mood | sonnet | P7-28 | `plugins/life-log/{plugin.json, index.js, meds.js, habits.js, journal.js, test/meds.test.js, test/habits.test.js, test/journal.test.js}` |
| P7-30 | kitchen: meals and groceries | sonnet | P7-01, P7-02 | `plugins/kitchen/**` (not package.json) |
| P7-31 | weather-desk: weather-aware suggestions | sonnet | P7-01, P7-02 | `plugins/weather-desk/**` (not package.json) |
| P7-32 | Window and hub: the orb's feed, page and moods | sonnet | P7-01, P7-06 | `alexia-api/{src/orb.rs (new), src/skins.rs, src/imports.rs, src/scripts.rs, src/automations.rs (stubs), src/lib.rs, tests/orb.rs}`, `alexia-hub/{src/orb.rs (new), src/main.rs}` |
| P7-33 | App: the orb window; now-playing | sonnet | P7-02, P7-32 | `src-tauri/{src/orb.rs (new), src/main.rs, capabilities/orb.json (new)}`, `plugins/now-playing/**` (not package.json) |
| P7-34 | persona: conversation styles, a bond that grows, celebrating wins | sonnet | P7-01 | `plugins/persona/{plugin.json, index.js, styles.js (new), bond.js (new), test/styles.test.js (new), test/bond.test.js (new)}` |
| P7-35 | SDKs for Rust and Python | sonnet | P7-01 | `sdk/rust/alexia-sdk/**`, `sdk/python/**`, `sdk/README.md` (all new) |
| P7-36 | Skins | sonnet | P7-32 | `alexia-api/{src/skins.rs, tests/skins.rs}`, `packages/ui/src/theme.ts`, `packages/ui/test/theme.test.ts` |
| P7-37 | Scanned submissions and one-click MCP import | opus | P7-32 | `alexia-api/{src/scan.rs (new), src/imports.rs, src/library.rs, src/plugins.rs, tests/scan.rs, tests/imports.rs}`, `alexia-mcp/{src/host.rs, src/process.rs, tests/servers_env.rs (new)}` |
| P7-38 | Scripts API and incoming webhooks | opus | P7-32 | `alexia-api/{src/scripts.rs, src/gate.rs, tests/scripts.rs}`, `alexia-hub/{src/main.rs, tests/cli_p7.rs (new)}` |
| P7-39 | Automations page and outgoing bridges | sonnet | P7-02, P7-38 | `alexia-api/{src/automations.rs, tests/automations.rs}`, `packages/ui/{src/automations.ts (new), src/pages.ts, test/automations.test.ts (new)}`, `plugins/hook-bridge/**` (not package.json) |
| P7-40 | Owner: everything else, on the real devices | sonnet | P7-01..P7-39 | `v3/ops/reports/P7-e2e.md` |
| P7-41 | `alexia-hub pair` without starting plugins | opus | P7-06, P7-39 | `alexia-hub/{src/main.rs, src/bridges.rs, tests/cli_p7.rs}`, `alexia-store/src/db.rs` |
| P7-42 | Long plugin jobs outlive the 120 s call limit | opus | P7-21, P7-22, P7-26 | `alexia-mcp/{src/conn.rs, src/host.rs, src/bin/mcp-fixture.rs, tests/conn.rs, tests/host.rs}`, `plugins/{claude-code,code-workers}/{index.js, heartbeat.js (new), test/heartbeat.test.js (new)}`, `plugins/av-tools/index.js` (if needed) |
| P7-43 | Pairing codes: one guess limit per service, codes from the OS | opus | P7-05 | `alexia-gateway/{src/bridge.rs, src/channels/telegram/mod.rs, Cargo.toml, tests/bridge.rs}`, `v3/Cargo.lock` |
| P7-44 | A revoked device’s voice link closes at once | opus | none | `alexia-hub/src/listen.rs` |
| P7-45 | Hook payloads go in behind the untrusted-text guard | opus | P7-38 | `alexia-api/{src/scripts.rs, tests/scripts.rs}` |
| P7-46 | The orb takes the active skin’s colours | sonnet | P7-36 | `alexia-api/{src/orb.rs, tests/orb.rs}` |
| P7-47 | Window: link QR codes that scan, an automations page that keeps up | sonnet | P7-10, P7-39 | `packages/ui/{src/widgets.ts, app.css, src/automations.ts, test/widgets.test.ts, test/automations.test.ts}` |
| P7-48 | Purchase buttons always ask; OpenCode says it has no sandbox | opus | P7-19, P7-42 | `plugins/browser-pilot/{submit.js, test/submit.test.js}`, `plugins/code-workers/{index.js, test/start.test.js}` |
| P7-49 | study-desk maths with a time limit; life-log keeps late step counts | sonnet | P7-16, P7-28 | `plugins/study-desk/{maths.js, maths-worker.js (new), tools.js, test/maths.test.js}`, `plugins/life-log/{store.js, test/record.test.js}` |
| P7-50 | A plugin's file link is sent only from its own folder or the owner's folders | opus | none | `alexia-core/{src/tools.rs, tests/tools.rs}`, `alexia-mcp/src/host.rs`, `v3/specs/INTERFACES.md` |
| P7-51 | `alexia-hub tools`, `plugins` and `silent allow` never start a plugin beside the hub | opus | P7-41, P7-50 | `alexia-hub/{src/main.rs, src/bridges.rs, tests/cli_p7.rs, tests/bridges.rs}`, `v3/specs/INTERFACES.md` |
| P7-52 | The desktop app brings a v2 user's data into the Rust hub on its first start | opus | P7-51 | `alexia-hub/{src/first_run.rs (new), src/main.rs, tests/first_run.rs (new)}`, `src-tauri/src/main.rs`, `v3/specs/INTERFACES.md` |
| P7-53 | Alexia Dev gets its own hub folder, its own window.json and its own keychain entries | opus | P7-52 | `src-tauri/src/{main.rs, hub.rs, vault.rs}`, `alexia-store/{src/secrets.rs, tests/keychain_service.rs (new)}`, `v3/specs/INTERFACES.md` |

40 tasks: 7 opus (the contracts, the router, the agent loop, the bridge and its wiring, the
Claude Code permission bridge, scanning and MCP import's secrets, the scripts API and webhooks),
33 sonnet.

Follow-ups after the phase review (P7-41..P7-49): real bugs only, from the review's MUST and LATER
lists and the LOG's LATER notes. `plugins/code-workers/index.js`: P7-42 → P7-48.

Fixes for the final review's four MUST findings (P7-50..P7-53), which block the pull request
into main. P7-50 supersedes the deferred P2-78. They run in a chain: each shares
`v3/specs/INTERFACES.md` with the next, P7-51 and P7-52 share `alexia-hub/src/main.rs`, P7-52 and
P7-53 share `src-tauri/src/main.rs`.

## Owner needs (real accounts and keys)

Asked now so nothing waits. None blocks a task before P7-40: every plugin is built and tested
against fakes, and each default lets the build go on.

| # | What the owner provides | For | Free? |
|---|---|---|---|
| 1 | A phone with WhatsApp to link Alexia as a linked device (pairing code on the phone). Risk: unofficial WhatsApp Web protocol (Baileys); WhatsApp may block linked automation. | P7-07 | yes |
| 2 | On the Mac: Full Disk Access for the node that runs the limb's plugins (to read `~/Library/Messages/chat.db`) and Automation permission for Messages | P7-08 | yes |
| 3 | A Discord application with a bot token (discord.com/developers), the bot invited to a private server or DMed | P7-09 | yes |
| 4 | Signal on the phone to link Alexia as a linked device (QR); the plugin downloads signal-cli and a Java runtime (~150 MB) | P7-10 | yes |
| 5 | A mailbox for Alexia (e.g. a new Gmail account with 2-step verification and an app password; IMAP on) and the owner's own addresses she may answer | P7-11 | yes |
| 6 | GitHub: `gh` installed and `gh auth login` done on the PC (her CI, issues and previews use the owner's own login; no token is stored by Alexia) | P7-24 | yes |
| 7 | Codex CLI and/or OpenCode installed and signed in by the owner; Orca's CLI on the PATH | P7-21 | owner's own subscriptions; OpenCode can use free models |
| 8 | Claude Code installed and `claude setup-token` done (already the case for `claude-code`) | P7-22 | owner's own |
| 9 | iPhone: allow Health access when the app asks (sleep, workouts, steps, resting heart rate) | P7-27 | yes |
| 10 | Nothing for weather (Open-Meteo, no key), YouTube (yt-dlp), papers (arXiv, OpenAlex), prices (public shop pages), video tools (ffmpeg download) | P7-13, P7-18, P7-26, P7-31 | yes |
| 11 | n8n on the PC if the owner wants bridges (free, self-hosted); Zapier/IFTTT only through their own tunnel | P7-38, P7-39 | n8n yes |

Choices (defaults go ahead): plan first `big` (D-P7-7); deep thinking off until `/think`; the code
model Qwen2.5-Coder 7B on the CPU, downloaded only when the owner pins it (D-P7-5); orb on, bottom-right,
not click-through; medication reminders ask "taken?" and repeat once after 30 minutes; journal
prompts off by default.

## INTERFACES.md additions this phase makes

Written by P7-01, **first** (the rule for this phase): every new Rust shape below is copied from
the task specs' *Interfaces* sections into INTERFACES.md before any task that uses it starts.

1. §2.3: `StepAsk.think`, `catalog::reasons`, `Job::Code` on the CPU (P7-03); `plan::{PlanFirst,
   plan_first, Plan}`, `room::{Room, room}`, `About.room`, `TURN_FINISHED`, the `/think`, `/plan`,
   `/wishes` commands and the `wish.note` builtin (P7-04).
2. §2.4: `bridge::{ChatPlugin, BridgeIn, BridgeOut, PluginChannel, RESERVED}`, `ChannelSet::{remove,
   changed}`, the gateway following the set (P7-05).
3. §2.6: `bridges.rs` (`McpChat`, `Bridges::sync`), `alexia-hub pair` listing bridge codes (P7-06);
   `orb.rs` (P7-32); `alexia-hub api token|hooks` (P7-38); `SENSE_CAPS` gains `health.record`
   (P7-27).
4. §2.8: `orb.rs` (`OrbState`, `OrbFeed`, `/api/orb`, `/orb`), `skins.rs`, `scan.rs`, `imports.rs`,
   `scripts.rs` (`/v1/ask`, `/v1/notify`, `/hook/<name>`), `automations.rs`.
5. §3.5: `_meta` keys `alexia/service` (read, P7-05/06) and `alexia/hub-only` on `health.record`.
6. §3.9 (new): the P7 capabilities, pointing at `capabilities.md` *P7*.
7. §7: check 1's note on hyphenated plugin ids (D-P7-13).
8. §8: item 15, plugin channels (D-P7-1, D-P7-2); item 16, the scripts port and webhooks (D-P7-10).

## Risky or unclear

- **WhatsApp and Signal are unofficial for bots.** Baileys (WhatsApp Web) and signal-cli as a
  linked device work today but can break with a protocol change, and WhatsApp may ban numbers that
  automate. Self-chat only (D-P7-2) keeps the footprint tiny. The official WhatsApp Cloud API needs
  a Meta business account and a second number; not chosen (owner may overrule).
- **iMessage needs Full Disk Access** for a Node process the limb starts; macOS attributes it to
  `node` (or `alexia-limb`), and may never prompt. P7-08 says so in one sentence when `chat.db` is
  unreadable; P7-40 checks it.
- **Signal needs Java.** signal-cli has no native Windows build; P7-10 runs it on the hub with a
  pinned Temurin JRE download. If the owner prefers, the same plugin runs on the Mac.
- **D217 is the line that matters most here.** A bug that lets a bridge plugin write to a contact
  would send as the owner. Hence two independent checks (D-P7-2) and P7-05's tests that a send to
  an unpaired chat is refused; each plugin has a test that a non-self recipient is refused.
- **DV-09 on the CPU is slow** (~5–10 tokens/s for a 7B model on this PC). It is for offline or
  local-only coding help, not the default. If the owner wants it on the GPU, that reopens D213.
- **RS-08 `big` costs one extra free model call per task turn** (latency ~1–3 s). If the owner
  finds it slow, `off` is one command.
- **Zapier and IFTTT webhooks are paid features** on their side today (D212). Only n8n (local, free)
  and the owner's own scripts are built for; EX-08's Zapier/IFTTT half is documentation.
- **Data analysis runs DuckDB** with external access off after loading the owner's file; a model-
  written SQL query cannot read other files. No Python is run on model-written code.
- **HealthKit with a free signing account** (D215): HealthKit is allowed for personal teams today,
  but SideStore re-signing must keep the entitlement. P7-27 checks the built IPA's entitlements;
  if it is stripped, sleep and fitness come only from manual logging until fixed.
- **Codex and OpenCode approvals.** Only Claude Code exposes a permission-prompt hook
  (`--permission-prompt-tool`). Codex and OpenCode run in their own sandboxed, non-interactive
  modes inside the scoped folder, and the start of each job asks the owner (P7-21).
- **`alexia-api/src/lib.rs` stubs** (P7-32) give four later tasks a file each; if P7-32 is late,
  P7-36..P7-39 wait. P7-32 is small on purpose.
- **Scope.** 64 feature IDs, 40 tasks. If it runs long, ship P7-01..P7-12, P7-19..P7-24 and P7-34
  first (research, acting, dev, channels, personality) and move media, life, the orb and extending
  (P7-26..P7-33, P7-35..P7-39) to a P7b without changing the rest.
