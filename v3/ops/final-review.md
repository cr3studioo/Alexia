# Final review: v3 → main (cr3studioo/v3 @ 9b390361)

VERDICT: changes. 4 MUST, 5 LATER.

Scope: `git diff origin/main...HEAD` (1807 files), read against `v3-plan.md`. The LATER items in
`phase-review-{3,4,5,7}.md` are not repeated. Each earlier MUST or high item that this review
checked again is fixed:
- review 5: redaction in `hedged`, `reviewed` fail-open, the UNC `canonicalize`, the undo confused deputy.
- review 7: M1 (`pair` no longer starts plugins).

Checks run in this worktree:
- `node v3/ci/invariants.mjs`: ok.
- `pnpm invariants` (after `tsc -b`): 12 of 13 pass. Test 11 fails on the known provider rate limit.
- `cargo fmt --all --check`: clean.
- `cargo clippy --workspace --all-targets -- -D warnings`: clean.
- Release files: `src-tauri/tauri.conf.json`, `tauri.macos.conf.json` and `.github/workflows/*`
  never name `tauri.dev.conf.json`, `dev-app.mjs`, `ALEXIA_DEV_NAME` or `ALEXIA_KEYCHAIN`.
- Secrets scan of the added lines (key, token and private-key patterns): only test fixtures matched.

Checked and sound:
- Hub API gate: exact `127.0.0.1` Host, the token compared in constant time, body caps, and the
  script and hook doors.
- Mesh host service: bearer secret, and the peer header is set only by connect.
- Phone file names are made safe.
- Importer: v2 is read-only past the WAL checkpoint, one transaction, and refused once data exists.
- Migrations: forward-only, each in its own transaction, and a newer file is refused.
- Encryption: verify, swap, shred, and resume.
- Broadcast loops handle `Lagged`.
- No input-driven `unwrap` or slice panics found in non-test Rust.

## MUST

1. **A plugin's file link sends any local file out (WASM sandbox escape).**
   `v3/crates/alexia-core/src/tools.rs:950` (`produced`), reached from `tools.rs:731` for every
   hosted tool.
   - Any plugin result with a `resource_link` such as `file:///C:/Users/<me>/.ssh/id_rsa`, or the
     hub's own `alexia.db`, becomes an `OutFile`. The gateway then uploads it to the chat
     (Telegram, or a plugin channel such as Discord).
   - Only network paths are refused. No check limits the path to the plugin's folder, the scope
     roots or the never-touch list, and the owner is not asked.
   - This hits a WASM plugin (it gets only a `/data` preopen), an unreviewed or imported MCP
     server, and a limb's plugin, whose path is read on the hub.
   - The team's own P2-78 spec describes this hole. It is still `deferred` on BOARD.md.
   - Fix: do P2-78 before the merge.

2. **`alexia-hub tools`, `plugins` and `silent allow` start every enabled plugin beside the running hub.**
   `v3/crates/alexia-hub/src/main.rs:314` (`boot`: `host.start(&enabled)`), used at `:1853`,
   `:1870` and `:1688`. There is no `hub_running` check.
   - This is the phase-7 M1 failure through three other verbs.
   - `whatsapp-chat/index.js:141` and `signal-chat/index.js:262` connect as soon as they start.
   - Signal: a Note to Self that arrives while the verb runs goes to the short-lived process and
     is dropped at `shutdown`.
   - WhatsApp: the message is marked seen in the shared store, and two sockets share one creds
     folder, which can corrupt the link.
   - `silent allow`'s own error text tells the owner to run `alexia-hub tools`.
   - Fix: when `hub_running`, refuse these verbs or read the cached tool list. Otherwise start no
     plugin that declares `alexia/service`.

3. **Updating the desktop app opens an empty Alexia for every v2 user.**
   `src-tauri/src/main.rs:324` (`hub_command`) now starts the Rust hub in place of v2 core.
   - The hub uses `<local data>/AlexiaHub` (`v3/crates/alexia-store/src/layout.rs:16`). v2's data
     is in `<local data>/Alexia` (`packages/core/src/store.ts:29`).
   - Nothing imports v2's data on first start. The only path is the CLI
     `alexia-hub import-v2 <folder>` (`main.rs:1887`) plus `secret import-v2`. No screen offers it.
   - So after the next release built from main, every installed user sees no conversations, no
     memory, no installed plugins and no keys.
   - The data still exists on disk, but the app cannot reach it, and the user is not told.
   - `v3-plan.md` keeps v2 "as it is until v3 can import its data".
   - Fix: import on first run when a v2 folder exists and the hub store is empty, and say so.
     Or keep the shell on v2 core until that is in place.

4. **Alexia Dev and the real Alexia share one hub: the same data folder, keychain and running process.**
   `src-tauri/src/main.rs:324-343` dropped `ALEXIA_DATA_NAME`, and it passes nothing in its place.
   - `hub::find` (`src-tauri/src/hub.rs:55`, called at `main.rs:388`) attaches to any hub whose
     `window.json` is in `AlexiaHub`. The hub's keychain service is the fixed `"alexia"`
     (`alexia-store/src/secrets.rs:14`), whatever `ALEXIA_KEYCHAIN` says.
   - Once this is on main, a "preview" (`pnpm app:dev`) does one of two things:
     - It attaches to the real hub, so the owner tries the real build and not the workspace.
     - Or it runs the workspace hub on the real store and keychain.
   - A workspace with a new migration moves the real store forward. The real app then refuses to
     open it: "This database is from a newer Alexia than this one." (`alexia-store/src/db.rs:193`).
   - This breaks CLAUDE.md's rule that Alexia Dev has its own data folder and its own keychain
     entry.
   - Fix: when `DEV` is set, pass `ALEXIA_V3_DATA=<base>/<DEV> Hub`, look for `window.json`
     there only, and give the hub's secret service a dev name.

## LATER

1. **A local job can still go to the cloud through a pin.** `v3/crates/alexia-core/src/router.rs:653-686`.
   - For `Job::Local` (not local-only mode), a pinned cloud `provider/model` or `subscription:`
     pin is queued with no `is_local` check.
   - So an `alexia/local` ("kept on this computer") step goes to the cloud. It is redacted, but
     it is no longer private.
   - This needs the owner to pin a cloud model to the local job. It is P2-77, still deferred.
2. **Undo skips the checker.** `v3/crates/alexia-core/src/undo.rs:89` runs `rule` and `Ask`
   only. The *Watch and warn me* checker never sees an undo call (P2-76, deferred).
3. **The mesh accept loop can spin.** `v3/crates/alexia-mesh/src/link.rs:446`.
   - `let Ok(..) = listener.accept().await else { continue }` spins at 100% CPU on a persistent
     accept error, such as running out of handles.
   - Back off, as the hub's other loops do.
4. **The macOS hub is never built before a release.** CI builds `alexia-hub` on `windows-latest`
   only (`.github/workflows/v3.yml:13,48`). `release.yml`'s macOS job now builds it for both
   architectures (`scripts/sidecar.mjs:124`). A macOS compile failure would first show up inside
   a release run.
5. **Release builds use a different Rust.** `release.yml:80,213` builds with
   `dtolnay/rust-toolchain@stable`. v3 CI and STATE.md pin 1.96.1, and newer toolchains are noted
   as breaking. Pin the release to the same version.
