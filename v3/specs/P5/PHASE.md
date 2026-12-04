# P5: iPhone (V3-5)

> Planned 2026-11-28 from `v3-plan.md` (the authority: *Shape*, D211, D212, D215, D216, *V3-5*),
> `Alexia.md` (*The load-bearing invariant*, *Architecture*, *The plugin contract*, *The agent
> loop*), `v3/specs/INTERFACES.md`, `v3/specs/P4/PHASE.md` (D-P4-1..D-P4-14), `v3/ops/BOARD.md`
> and the code under `v3/crates/` and `plugins/` as merged on `cr3studioo/v3` at `fe156d41`
> (2026-11-28: P4-06, P4-11, P4-12, P4-13 merged; P4-35..P4-42 not yet). Feature titles are from
> `v3/picks.md`. `apps/ios` does not exist yet; this phase creates it.
> Re-checked 2026-11-29 against `cr3studioo/v3` at `ee523e22`: P4-35 merged (INTERFACES.md has
> P4); P4-37, P4-42 not yet. P5-07 gained the notices-follow-the-phone rule and `notify` fails
> when the phone is away; `PhoneUp::Sense` gained an `id` acknowledged by `Took` (P5-02, P5-08).

## Goal

Alexia gets a native iPhone app, installed with SideStore (D215). The app pairs with the hub by
scanning the hub's QR (D-P4-3) and joins the mesh as one more of the owner's devices. It shows the
**same conversation** the owner has on Telegram and in the window (CH-17), with replies drawn
properly: formatting, pictures, buttons (CH-18, which also fixes raw `**stars**` on Telegram).
Around it: Siri and Shortcuts can ask her things (PH-02, "Hey Siri, Alexia" per D216), the share
sheet sends her anything (PH-05), a home-screen widget shows what is going on (PH-06), a running
task sits on the lock screen (PH-07), the Watch answers her notifications (PH-12), and a digest
gathers what she said while the owner was away (PH-04). The phone tells the hub where the owner
has been (PH-03) and indexes the photo library on the phone so "find the photo of the whiteboard
from last week" works (PH-10), and all of that syncs only when the battery can afford it (PH-11).

A free signing account allows no remote push (D215). So the phone is never woken by the hub:
it connects when the owner opens it, when iOS gives it a background refresh, when a location
change wakes it, and when a notification action or a Shortcut runs it. Real-time alerts keep
arriving through Telegram. PH-09 (call screening) is out (D215).

## Feature IDs (the owner's picks)

| ID | Title | Task(s) |
|---|---|---|
| PH-02 | iOS Shortcuts bridge | P5-17 |
| PH-03 | Location awareness → Full location history | P5-01, P5-05, P5-08, P5-15 |
| PH-04 | Notification digest | P5-07, P5-14 |
| PH-05 | Share sheet | P5-18 |
| PH-06 | Home-screen widget | P5-08, P5-19 |
| PH-07 | Live task on the lock screen | P5-08, P5-19 |
| PH-10 | Photo search | P5-01, P5-05, P5-08, P5-16 |
| PH-11 | Battery-aware sync | P5-13 |
| PH-12 | Watch quick replies | P5-14 |
| CH-17 | One conversation on every channel | P5-03, P5-07, P5-12 |
| CH-18 | Rich replies | P5-04, P5-12 |

Every phone feature also rests on the plumbing: P5-02 (the phone link), P5-06 (the phone's Rust
core), P5-09..P5-11 (the app, its build, its core), P5-20 (INTERFACES), P5-21, P5-22 (proof).

## Done when

`v3-plan.md` gives V3-5 no done-when. Proposed here (the owner may change it):

**Proven by tasks:**

1. **A phone day, simulated** (P5-21): `cargo test -p alexia-hub --test phone_day` runs the real
   hub binary with a fake Telegram and a scripted model, and the real phone core
   (`alexia_phone::Phone`, ephemeral identity) in the test process, and asserts:
   - the phone pairs from the text of the hub's QR and is **not** added as an MCP server;
   - the owner writes on Telegram, then on the phone 2 hours later: the phone's turn continues the
     **same session** (CH-17) and the phone's `History` holds the Telegram turn;
   - a reply with `**bold**` and an image reaches the fake Telegram as `parse_mode: HTML` with
     `<b>` and a `sendPhoto` (CH-18);
   - a task run started from the phone sends `Run started`, at least one `step`, then `done`;
   - a `Say` while the app is in front (Presence idle 0) reaches the phone as `Notice`, not Telegram;
   - with the phone disconnected, two notices are said; the next `Hello` returns both in `Notices`;
   - `Sense location.record` with 3 points reaches the provider of `location.record` (the
     `mcp-fixture` plugin standing in for `place-log`: the workspace job runs with no Node plugins)
     and the phone gets `Took`; a `Sense` for any other capability is refused and nothing is called.
     The real `place-log`/`photo-finder` are proven by their own tests (P5-05) and on the phone (P5-22).
2. **The pieces hold on their own**: each task's tests; `swift test` in `apps/ios/AlexiaKit`;
   the `ios` CI job builds the app for the simulator (P5-10); `node v3/ci/invariants.mjs`;
   `pnpm check`.
3. **On the owner's iPhone** (P5-22): the app installed with SideStore, paired by QR; the
   conversation shows Telegram's last turns; a reply renders bold and a picture; "Hey Siri,
   ask Alexia what's on today" answers; a link shared from Safari arrives; the widget shows the
   last reply; a long task shows on the lock screen; a notification answered from the Watch
   reaches her; after a day, "where was I at noon yesterday?" and "find the photo of the
   whiteboard" answer from the phone's data. Recorded in `v3/ops/reports/P5-e2e.md`.
4. `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace` pass in `v3/`; `pnpm check` passes at the repo root (apart from known
   LATER failures).

## Decisions (planner; the owner may overrule)

- **D-P5-1: the phone is a paired limb that dials and is never dialled.** It pairs with the hub's
  ordinary pairing (`Node::pair_join`, D-P4-3, by scanning the QR) with
  `Hello { role: Limb, platform: "ios", .. }`, so the `devices` table (whose `role` CHECK allows
  only `hub`/`limb`) needs no migration. A device whose `platform` is `PLATFORM_IOS` is a phone:
  the hub never adds it as an MCP server (P5-07 changes P4-37's `devices.rs`), and it serves no
  tools. iOS suspends apps, so the phone opens the link itself.
- **D-P5-2: the phone link.** One long `POST /alexia/phone/1` (`PHONE_PATH`) from the phone to the
  hub through connect's bridge, newline-delimited JSON both ways, the same framing, keepalive and
  limits as the limb link (D-P4-5, `alexia_mesh::link::Link`). Lines are `PhoneUp` (phone → hub) and
  `PhoneDown` (hub → phone), defined once in `alexia_mesh::phone` (P5-02) and mirrored in Swift
  (`AlexiaKit/Wire.swift`, P5-09). The hub accepts it only from a paired, non-revoked limb whose
  platform is `ios`. The phone may also use the existing hub operations (`kill`: TR-07 from the phone).
- **D-P5-3: the phone runs Rust.** A new lib crate **`alexia-phone`** (deps `alexia-store`,
  `alexia-mesh`) holds the phone's node, store and link, with a small C ABI that passes JSON
  strings (`alexia_phone.h`). It is built as a static library for `aarch64-apple-ios` and
  `aarch64-apple-ios-sim` into `AlexiaCore.xcframework` (P5-10), and as an ordinary rlib on
  Windows so `cargo test --workspace` tests it there. Its `ffi.rs` is the second module-level
  `#![allow(unsafe_code)]` in the workspace (after `alexia-mcp`'s Job Objects); nothing else in
  the crate is unsafe. Identity key: keychain service `dev.alexia.phone.mesh`; the store file is in
  the app's own Application Support folder.
- **D-P5-4: only the app's process runs the core.** App Intents (Shortcuts, Siri) and
  notification actions run in the app's process and use it. The widget and the share extension
  never start a node (two processes holding one identity would fight, and the keychain item is
  the app's): the share extension writes to an **outbox** in the app group, which the app sends at
  its next connection; the widget reads a **snapshot** file the app writes.
- **D-P5-5: the phone's data goes to capabilities, not to core.** The hub routes a `Sense` line to
  `McpHost::call_capability(cap, {"items": [...]})` for an allowlist of exactly `location.record`
  and `photos.index` (P5-08). Two new plugins own the data and the model's tools: **`place-log`**
  (`location.record`, `location.history`) and **`photo-finder`** (`photos.index`, `photos.search`)
  (P5-05). Delete either folder and the phone's batches are dropped with one log line; nothing
  breaks. No v3 source names either plugin.
- **D-P5-6: photo search is indexed on the phone.** Vision's image classification (labels) and
  text recognition run on the phone; only text rows (labels, recognised text, date, rounded place,
  the asset's local id) go to the hub. No photo leaves the phone. A result carries
  `alexia://photo/<local id>`, which the app draws as the photo (CH-18 on the phone); Telegram
  shows the description only.
- **D-P5-7: no Watch app.** Watch quick replies (PH-12) are the iPhone's actionable local
  notifications, which iOS mirrors to the Watch: a text-input action (dictation, Scribble, canned
  replies) and the notice's buttons. SideStore does not install watchOS apps, so there is no
  watchOS target.
- **D-P5-8: the digest is the phone's catch-up** (PH-04). On every sync the hub sends the notices
  touched since the phone last synced; the app shows **one** local notification gathering those
  the owner has not seen ("3 things from Alexia: …"), with the buttons of the newest. Urgent ones
  still go to Telegram the moment they happen, as today. iOS gives an app no access to other apps'
  notifications, so a digest of *those* is impossible.
- **D-P5-9: Live Activity without push** (PH-07). The app starts it only while in front (an iOS
  rule), when a run starts in the owner's conversation; it updates while the app is connected,
  sets `staleDate` 15 minutes ahead on each update, and ends on `done`/`stopped`/`failed` or at
  the next sync after the run is gone.
- **D-P5-10: one conversation** (CH-17). kv `_core`/`one_conversation` (bool, default **true**)
  makes every owner face (Telegram, the window, devices, the phone) answer in one session, kept in
  kv `_core`/`conversation`, with no 30-minute limit; `/new` on any face starts a new one for all
  of them. Guests keep their own sessions. With the flag off, P4's handoff (D-P4-8) applies.
- **D-P5-11: rich replies** (CH-18) are Markdown. Telegram gets it converted to Telegram's HTML
  subset (bold, italic, code, pre, links, headings as bold, lists as text), with a plain-text retry
  if Telegram refuses the HTML; image files go as photos. The phone renders Markdown natively; the
  window already does. Drafts stay plain text.
- **D-P5-12: the app.** iOS 17 or later, SwiftUI, an XcodeGen `project.yml` (no hand-written
  `.pbxproj`), three bundles (the app, `AlexiaWidgets` with the widget and the Live Activity,
  `AlexiaShare`), which is 3 of the free account's 10 app IDs per week. `scripts/ipa.sh` makes an
  unsigned `Alexia.ipa`; SideStore signs it with the owner's Apple ID and refreshes it every 7 days.
  Bundle ids are `dev.alexia.phone`, `.widgets`, `.share`; app group `group.dev.alexia.phone`.
  SideStore rewrites ids, so the app group is found at runtime (P5-09, `AppGroup.url`).
- **D-P5-13: the battery rule** (PH-11), one pure function (`SyncPolicy.decide`, P5-13): chat,
  approvals and the outbox always go; location batches go on Wi-Fi, or with ≥ 50 points, or after
  6 h; photo indexing only on power (a `BGProcessingTask` with `requiresExternalPower`) and Wi-Fi;
  in Low Power Mode or under 20 % and not charging, nothing but chat; background refresh asks for
  every 15 min, or 60 min in Low Power Mode.
- **D-P5-14: reach is the mesh's** (D-P4-2): the phone reaches the hub on the home Wi-Fi, or
  anywhere with Tailscale on the phone. Without either, the app says "Can't reach your PC" and keeps
  the outbox; Telegram still works.

## Crates and files this phase creates or changes

| Where | P5 content |
|---|---|
| `docs/spec/capabilities.md` | the P5 capabilities (P5-01) |
| `v3/specs/INTERFACES.md` | §1.1 `alexia-phone`, §2.9 the phone link, §2.10 `alexia-phone`, §3.6 P5 capabilities, §2.4 one conversation (P5-20, after P4-35) |
| `alexia-mesh` | `PHONE_PATH`, `PLATFORM_IOS`, `KEYCHAIN_PHONE`; `src/phone.rs` (the wire); `link.rs`: `dial_hub`, `accept_phones` (P5-02) |
| `alexia-gateway` | one conversation, `owner_session`, `notice_buttons` public (P5-03); Telegram HTML, photos (P5-04) |
| `alexia-api` | the window follows the one conversation (P5-03, one function) |
| `alexia-phone` (new lib + staticlib) | the phone core and its C ABI (P5-06) |
| `alexia-hub` | `src/phone.rs` the phone channel (P5-07); `src/phone_feed.rs` runs, status, sense (P5-08); `src/devices.rs` skips phones (P5-07); `tests/phone_day.rs` (P5-21) |
| `v3/Cargo.lock`, `v3/ci/invariants.mjs` | the new crate and its edges (P5-06) |
| `plugins/` | new `place-log`, `photo-finder`; `pnpm-lock.yaml` (P5-05 only) |
| `apps/ios/` (new) | the app: project (P5-09), scripts (P5-10), core (P5-11), then one folder per feature (P5-12..P5-19) |
| `.github/workflows/ios.yml` (new) | `swift test` and a simulator build on `macos-latest` (P5-10). Nothing in it signs, uploads or releases; it never references Alexia Dev |
| reports | `v3/ops/reports/P5-e2e.md` (P5-22) |

`connect/`, `packages/`, `src-tauri/`, `v3.yml` and the other workflows are not touched. Alexia Dev
(`scripts/dev-app.mjs`) is not used by any task.

## Order of work, and what can start now

Open P4 work on 2026-11-28 and the files it holds: P4-08 (`alexia-mesh/tests/security.rs`),
P4-09/P4-10/P4-14/P4-36 (`alexia-limb/**`), P4-34 (`alexia-core/src/agent.rs`), P4-35
(`INTERFACES.md`), P4-37..P4-40 (`alexia-hub/**`, `alexia-core/src/commands.rs`, `v3/Cargo.lock`),
P4-41 merged, P4-42 (`alexia-hub/tests/mesh_day.rs`). No P5 task touches any of these until the
named P4 task has merged.

```
START NOW (only merged code):
P5-01 capabilities.md ── P5-05 place-log + photo-finder + pnpm-lock
P5-02 mesh: phone link + wire ─┬─ P5-06 alexia-phone crate + C ABI + lockfile ─┐
                               └─ P5-09 iOS skeleton + AlexiaKit wire ─────────┴─ P5-10 scripts + ios CI
P5-03 gateway: one conversation (+ api)          P5-04 Telegram: rich replies
P5-06 + P5-09 ── P5-11 iOS core, pairing, lifecycle ─┬─ P5-12 conversation screen
                                                      ├─ P5-17 Shortcuts / Siri
                                                      ├─ P5-18 share sheet
                                                      └─ P5-13 battery-aware sync ─┬─ P5-14 digest + Watch
                                                                                    ├─ P5-15 location
                                                                                    ├─ P5-16 photo index
                                                                                    └─ P5-19 widget + Live Activity
WAIT FOR P4:
P4-37 + P5-02 + P5-03 ── P5-07 hub: the phone channel ── P5-08 hub: runs, status, sense (+P5-01)
P4-35 + P5-02 + P5-03 + P5-06 + P5-07 ── P5-20 INTERFACES.md
P4-42 + P5-04 + P5-08 ── P5-21 a phone day, simulated
OWNER'S HANDS (last): P5-21 + P5-10..P5-19 ── P5-22 the iPhone
```

**Can start now: P5-01, P5-02, P5-03, P5-04** (no deps), then P5-05, P5-06, P5-09, and the whole
iOS chain P5-10..P5-19 as its deps merge. That is 18 of 22 tasks before any P4 work finishes.

**Must wait:** P5-07, P5-08 (P4-37); P5-20 (P5-07; P4-35 has merged); P5-21 (P4-42); P5-22 (everything, and the owner).

Shared files and the order they force: `alexia-mesh/src/link.rs`: P5-02 only (the FIXUP items on
it stay for the fix-up round). `alexia-gateway/src/gateway.rs`: P5-03 only;
`channels/telegram/*`: P5-04 only. `v3/Cargo.lock`: (P4-37) and P5-06 add different entries;
whichever merges second rebases with `cargo update -w`. `alexia-hub/src/main.rs`: (P4-37..P4-40)
→ P5-07 (a few lines). `alexia-hub/src/phone.rs`: P5-07 → P5-08 (one match arm).
`apps/ios/project.yml` and every `Info.plist`/entitlements file: P5-09 only, so later iOS tasks
add files and never edit the project. `apps/ios/Alexia/App/AlexiaApp.swift`: P5-09 → P5-11. The
stub files P5-11 and P5-13 create are each replaced by exactly one later task (listed in their
specs).

**Builds.** Builders do not compile (fast mode). Rust tasks are checked by CI on Windows as
before. **Swift is checked only by the `ios` job on `macos-latest` (P5-10)**, so until P5-10 merges,
iOS tasks P5-11.. cannot be verified; the CEO should merge P5-09 and P5-10 first and run each iOS
task's PR through that job. The owner's Mac builds the real IPA (P5-22).

## Tasks

Crate paths are under `v3/crates/`; app paths under `apps/ios/`.

| ID | Title | Model | Depends on | Touches |
|---|---|---|---|---|
| P5-01 | Capabilities for P5 | opus | none | `docs/spec/capabilities.md` |
| P5-02 | Mesh: the phone link and its wire | opus | none | `alexia-mesh/{src/types.rs, src/lib.rs, src/phone.rs (new), src/link.rs, tests/phone.rs}` |
| P5-03 | Gateway: one conversation on every channel | opus | none | `alexia-gateway/{src/gateway.rs, src/lib.rs, tests/one_conversation.rs}`, `alexia-api/src/chat.rs` |
| P5-04 | Telegram: rich replies | opus | none | `alexia-gateway/{src/channels/telegram/html.rs (new), src/channels/telegram/api.rs, src/channels/telegram/mod.rs, tests/rich.rs}` |
| P5-05 | place-log and photo-finder plugins | sonnet | P5-01 | `plugins/{place-log, photo-finder}/**`, `pnpm-lock.yaml` |
| P5-06 | `alexia-phone`: the phone's core and its C ABI | opus | P5-02 | `alexia-phone/{Cargo.toml, src/lib.rs, src/phone.rs, src/ffi.rs, include/alexia_phone.h, include/module.modulemap, tests/phone.rs}`, `v3/Cargo.lock`, `v3/ci/invariants.mjs` |
| P5-07 | Hub: the phone channel | opus | P4-37, P5-02, P5-03 | `alexia-hub/{src/phone.rs (new), src/main.rs, src/devices.rs}` |
| P5-08 | Hub: runs, status and sense for the phone | opus | P5-07, P5-01 | `alexia-hub/{src/phone_feed.rs (new), src/phone.rs, src/main.rs}` |
| P5-09 | iOS: the project, its targets, the wire in Swift | sonnet | P5-02 | `apps/ios/{project.yml, .gitignore, README.md, Alexia/{Info.plist, Alexia.entitlements, App/AlexiaApp.swift}, AlexiaWidgets/{Info.plist, AlexiaWidgets.entitlements, Widgets.swift}, AlexiaShare/{Info.plist, AlexiaShare.entitlements, ShareViewController.swift}, Shared/AppGroup.swift, AlexiaKit/{Package.swift, Sources/AlexiaKit/Wire.swift, Tests/AlexiaKitTests/WireTests.swift}}` |
| P5-10 | iOS: build scripts and the ios CI job | sonnet | P5-06, P5-09 | `apps/ios/scripts/{build-core.sh, ipa.sh}`, `.github/workflows/ios.yml` |
| P5-11 | iOS: the core in Swift, pairing, the app's life | opus | P5-06, P5-09 | `apps/ios/Alexia/{Core/Core.swift, App/AlexiaApp.swift, App/RootView.swift, Views/PairView.swift, Views/ChatView.swift, Background/Refresh.swift, Live/LiveTasks.swift, Notify/NotificationDelegate.swift, Sense/Places.swift}`, `apps/ios/AlexiaKit/{Sources/AlexiaKit/Outbox.swift, Tests/AlexiaKitTests/OutboxTests.swift}` |
| P5-12 | iOS: the conversation, drawn richly | sonnet | P5-11 | `apps/ios/Alexia/{Views/ChatView.swift, Views/MessageView.swift, Views/AskSheet.swift, Model/Conversation.swift}`, `apps/ios/AlexiaKit/{Sources/AlexiaKit/Transcript.swift, Tests/AlexiaKitTests/TranscriptTests.swift}` |
| P5-13 | iOS: battery-aware sync and background refresh | sonnet | P5-11 | `apps/ios/Alexia/{Background/Refresh.swift, Sense/PlacesSync.swift, Sense/PhotosSync.swift, Notify/DigestSync.swift, Live/StatusSync.swift}`, `apps/ios/AlexiaKit/{Sources/AlexiaKit/SyncPolicy.swift, Tests/AlexiaKitTests/SyncPolicyTests.swift}` |
| P5-14 | iOS: notification digest and Watch quick replies | sonnet | P5-13 | `apps/ios/Alexia/Notify/{Notifier.swift (new), NotificationDelegate.swift, DigestSync.swift}`, `apps/ios/AlexiaKit/{Sources/AlexiaKit/Digest.swift, Tests/AlexiaKitTests/DigestTests.swift}` |
| P5-15 | iOS: where the owner has been | sonnet | P5-13, P5-01 | `apps/ios/Alexia/Sense/{Places.swift, PlacesSync.swift}`, `apps/ios/AlexiaKit/{Sources/AlexiaKit/PlaceBuffer.swift, Tests/AlexiaKitTests/PlaceBufferTests.swift}` |
| P5-16 | iOS: the photo index | sonnet | P5-13, P5-01 | `apps/ios/Alexia/Sense/{PhotoIndexer.swift (new), PhotosSync.swift}`, `apps/ios/AlexiaKit/{Sources/AlexiaKit/PhotoRow.swift, Tests/AlexiaKitTests/PhotoRowTests.swift}` |
| P5-17 | iOS: Shortcuts and "Hey Siri, Alexia" | sonnet | P5-11 | `apps/ios/Alexia/Intents/{AskAlexiaIntent.swift, TellAlexiaIntent.swift, AlexiaShortcuts.swift}`, `apps/ios/AlexiaKit/{Sources/AlexiaKit/Speakable.swift, Tests/AlexiaKitTests/SpeakableTests.swift}` |
| P5-18 | iOS: the share sheet | sonnet | P5-11 | `apps/ios/AlexiaShare/ShareViewController.swift`, `apps/ios/AlexiaKit/{Sources/AlexiaKit/SharedItem.swift, Tests/AlexiaKitTests/SharedItemTests.swift}` |
| P5-19 | iOS: the widget and the live task | sonnet | P5-13 | `apps/ios/AlexiaWidgets/{Widgets.swift, StatusWidget.swift (new), TaskActivity.swift (new)}`, `apps/ios/Alexia/Live/{LiveTasks.swift, StatusSync.swift}`, `apps/ios/Shared/TaskAttributes.swift (new)`, `apps/ios/AlexiaKit/{Sources/AlexiaKit/Snapshot.swift, Tests/AlexiaKitTests/SnapshotTests.swift}` |
| P5-20 | INTERFACES.md for P5 | opus | P4-35, P5-02, P5-03, P5-06, P5-07 | `v3/specs/INTERFACES.md` |
| P5-21 | A phone day, simulated | sonnet | P4-42, P5-04, P5-08 | `alexia-hub/{tests/phone_day.rs (new), Cargo.toml (dev-dependency)}`, `v3/Cargo.lock` |
| P5-22 | Owner: the iPhone, installed and used for a day | sonnet | P5-21, P5-10..P5-19 | `v3/ops/reports/P5-e2e.md` |

22 tasks.

## Owner needs

Asked now so nothing waits. None blocks a task before P5-22.

1. **The iPhone's iOS version.** The app needs iOS 17 or later (interactive widgets, App Intents,
   Live Activities as specified). Which version is on the phone?
2. **SideStore.** Is SideStore already installed and refreshing on the phone, with the Apple ID
   it signs with? The app uses 3 of that account's 10 app IDs per week (app, widget, share).
3. **Building the IPA on the Mac.** P5-22 needs Xcode 16 (or later) and `brew install xcodegen`
   on the Mac, plus `rustup target add aarch64-apple-ios aarch64-apple-ios-sim`. About 20 minutes
   the first time.
4. **Away from home.** Without Tailscale on the phone (free), the app reaches the PC only on the
   home Wi-Fi (D-P5-14, D-P4-2). Install Tailscale on the iPhone?
5. **Permissions.** Location **Always** (for the history), Photos **full access** (for the index),
   Notifications, Local Network. Each is asked by the app when first needed; any can be refused and
   only that feature stops.
6. **Location history keeping.** Proposed: kept on the PC for 365 days, then deleted
   (`place-log` setting). Longer, shorter, or forever?
7. **Act silently, new things** (D214). Proposed: recording a location point and indexing photo
   text are local and silent (they never leave the owner's devices). Nothing new asks.
8. **One conversation by default.** CH-17 turns P4's 30-minute handoff into one conversation
   everywhere, always (`/new` from any face starts a fresh one). On by default — agree?

## INTERFACES.md additions this phase makes

Written by P5-20, after P4-35 merges, recording what P5-02, P5-03, P5-06 and P5-07 landed. Until
then each task's *Interfaces* section and this file are the contract.

1. §1.1: `alexia-phone` (lib + staticlib, deps `alexia-store`, `alexia-mesh`); `alexia-hub` may
   use it as a dev-dependency (P5-21). `apps/ios` stays outside the workspace.
2. §2.4: `one_conversation`, `conversation` kv keys, `owner_session`, `notice_buttons` (P5-03);
   Telegram sends HTML (P5-04).
3. §2.9: `PHONE_PATH`, `PLATFORM_IOS`, `KEYCHAIN_PHONE`, `PhoneUp`/`PhoneDown`, `Node::dial_hub`,
   `Node::accept_phones` (P5-02).
4. New §2.10: `alexia-phone` and its C ABI (P5-06).
5. §2.6: the hub's phone channel and feed (P5-07, P5-08).
6. §3.6: the P5 capabilities (P5-01).
7. §0 rule on `unsafe`: the second allowed module (`alexia-phone/src/ffi.rs`, D-P5-3).

## Risky or unclear

- **Rust on iOS is unproven here.** `alexia-phone` pulls in connect (iroh 1.3.0, magic-wormhole
  with `native-tls`) and `alexia-store` (rusqlite with **vendored OpenSSL + SQLCipher**) for
  `aarch64-apple-ios`. All are known to build for iOS, but nobody has built this tree for it.
  P5-10's CI job is the first build; if OpenSSL's vendored build fails for iOS, the fallback is a
  plain in-memory `Store` on the phone with the devices rows kept in a JSON file (one change in
  `alexia-phone/src/phone.rs`), since the phone's store holds only the hub's row.
- **SideStore rewrites bundle ids and app groups.** The app finds its group at runtime
  (`AppGroup.url`, P5-09), but whether SideStore's rewrite keeps the widget and the share extension
  in one group is only provable on the phone (P5-22). If it does not, the widget and share sheet
  stop working and the app itself still works.
- **Background time is iOS's to give.** A background refresh may come every 15 minutes or once a
  day; the outbox (share sheet) and the digest wait for it. Opening the app always syncs at once.
- **Live Activities without push** only move while the app is connected (D-P5-9); a long task run
  while the phone is in a pocket shows its start, then "last updated …" until the next sync.
- **"Hey Siri, Alexia"** is an App Shortcut phrase, which must contain the app's name ("Ask Alexia
  …"). Siri may answer from the Shortcut's spoken result; answers longer than about 25 seconds to
  produce time out (`AskAlexiaIntent` gives up at 25 s and says it will answer in the app).
- **Notification digest** (PH-04) is interpreted as her own notices gathered on the phone
  (D-P5-8). If the owner meant a digest of other apps' notifications: iOS forbids it.
- **Photo search** sees only what Vision labels and reads on the phone; it cannot answer "the
  photo where Tom is smiling" (no faces, D-P5-6). Indexing a large library takes several nights on
  the charger.
- **Location history is sensitive.** It stays in `place-log`'s namespace on the PC (TR-09
  encryption at rest applies), is never in a log line, and local-only mode (TR-10) still records
  it, since nothing leaves the owner's devices.
- **CH-17 changes P4's behaviour** (the 30-minute handoff becomes "always") by default. P4-41's
  window handoff and P4-42's `mesh_day` assert the 30-minute rule; P5-03 sets
  `one_conversation: false` in those tests' data only if they fail with it on (listed in P5-03).
- **The phone's turns run on the hub,** so with the PC off (HB-11 fallback on the Mac) the app is
  cut off; the fallback serves Telegram only (D-P4-6).
- **Scope.** 11 features, 22 tasks, 11 of them Swift checked only by macOS CI. If it runs long,
  ship P5-01..P5-13 + P5-17 + P5-18 (the app, the conversation, Siri, share) and move P5-14..P5-16
  and P5-19 to a P5b without changing the rest.
