# Phase review: P7 (Everything else)

Branch `cr3studioo/v3` at `6ec3bc58`, main checkout, read only. Range reviewed: `25dfd47f` (parent
of the first P7 merge, `Merge P7-02`) to `HEAD`: 37 P7 merges, 397 files, about +41k lines. The
range also holds a few P6 merges (`alexia-hub/src/speech.rs`, `alexia-voice`), which were not
reviewed. The full suites were not rerun.

Authority: `v3-plan.md`; `v3/specs/P7/PHASE.md` and the task specs. `Alexia.md` and `plan.md`
were used only as facts about v2 code.

## Verdict: findings (1 MUST, 18 LATER)

## 1. The invariant

- `node v3/ci/invariants.mjs`: **invariants: ok**.
- `pnpm invariants`: 12 of 13 files pass. The only failure is test 11
  (`11-answers-with-no-keys`: "GPT-OSS 120B is rate-limited right now ..."). That is the known
  provider rate limit.
- By hand:
  - No v3 source names a P7 plugin. Channel names come from the `chat.poll` tool's `_meta`
    `alexia/service`.
  - The hub's `bridges.rs` and `orb.rs` find providers by capability (`chat.*`, `music.now`).
  - No plugin imports another plugin's files. A grep for `../../` and `plugins/<id>/` in the
    changed plugin sources found nothing outside tests.
  - Core boots with no plugins. `Bridges::sync` and `orb::Moods` handle an empty tool list, and
    `wish.note` is offered only when other tools exist.

## 2. Crate boundaries (INTERFACES.md §1.1)

- No `Cargo.toml` inside the v3 workspace changed. The dependency graph is the same as before P7.
- `sdk/rust/alexia-sdk` has its own `[workspace]`. No crate depends on it (D-P7-11).
- New shapes match INTERFACES:
  - `bridge::{RESERVED, PluginChannel::new, pairing_code}` and `Channel::unprompted` (§2.4).
  - `Bridges::new`/`pairing_codes` (§2.6).
  - `OrbState`, `skins::validate`, `scan::scan`, `scripts::wrap` (§2.8).
- `alexia-mcp` changed (`host.rs`, `process.rs`). PHASE.md's "not touched" list names
  `alexia-mcp`, but P7-37's task spec allows the change. The inconsistency is in the plan, not
  the code (see L18).

## 3. MUST

### M1. `alexia-hub pair` starts the channel plugins beside the running hub, and owner messages can be lost

- **Where:** `v3/crates/alexia-hub/src/main.rs:1108` (`pair()`: `hub.host.start(&enabled)`, then
  `Bridges::sync`, then `shutdown`).
- **What happens:** `pair` now starts every enabled plugin to learn the bridge codes, and it does
  this while the hub is normally running. Two plugins open their service connection as soon as
  they start:
  - `plugins/whatsapp-chat/index.js:141` (`void link.start()`): a second Baileys socket on the
    same auth folder.
  - `plugins/signal-chat/index.js:262` (`void connect()`): a second `signal-cli jsonRpc` on the
    same config folder.
- **Consequences:**
  - Signal hands each message to one receiver only. A Note to Self that arrives while `pair`
    runs is taken by the short-lived process, and its queue is dropped at `shutdown`. The owner's
    message never reaches the hub.
  - WhatsApp: `link.js:143` writes the id to the shared `seen` store before queueing, so the hub's
    own socket treats the message as handled and drops it.
  - Two Baileys sockets on one creds folder cause a "replaced" disconnect, and both processes
    call `saveCreds` on the same files, which can corrupt the link (the owner must re-link).
- **Fix:** list the codes without starting plugins. The codes are kv
  `_core`/`bridge_code.<service>`. Read the service names from those keys, or from the plugins'
  manifests or the hub's cached tool list. Another option is to ask the running hub over its
  port.

## 4. LATER

1. **Pairing guesses are counted per chat only.** `v3/crates/alexia-gateway/src/bridge.rs:440`.
   - There is no overall limit, and the counts are kept in memory (the code says so). On Discord,
     every account that can DM the bot gets 5 guesses an hour at the 6-digit code.
   - The other four services do not pass strangers' messages to core: self-chat filters, and
     email's DMARC/DKIM/SPF check.
   - Add an overall limit per service and keep the counts in kv.
2. **The pairing code is not made with a CSPRNG.** `bridge.rs:111`: `RandomState` hash of the
   clock, marked as a shortcut. Use `getrandom`/`rand` when a crate is acceptable.
3. **The hook payload uses its own markers, not `prompt::untrusted`.** `alexia-api/src/scripts.rs:84`.
   - D-P7-10 says the payload is `prompt::untrusted`. `wrap` uses `<<< ... >>>`, which the system
     prompt's `GUARD` (`⟦untrusted⟧`) does not cover. The task spec asked for `wrap`, so the task
     itself is met.
   - Consider `prompt::untrusted("hook <name>", payload)` inside `wrap`.
4. **`owner_origin` is copied.** `scripts.rs:259` copies the SQL of `alexia-core/src/upcalls.rs:775`.
   Export one function from core instead.
5. **`/v1/ask` can wait for nobody.** `scripts.rs:351` runs the turn as `Origin::Window`.
   - With plan first `big` (the default), a task of 3 or more steps asks "Go ahead?" in the
     window. A script then waits until the 120 s 504 unless someone answers at the PC. A
     permission ask behaves the same way.
   - Skip plan first for script turns, or document it.
6. **The MCP import list shows `args` as they are.** `alexia-api/src/imports.rs:213`.
   - Environment values are kept out of every response, but `args` often carry keys
     (`--api-key ...`, connection strings). They are also stored in plain text in kv
     `_core`/`servers`.
   - Mask arguments that look like secrets in the list.
7. **Imported servers with lowercase variable names are refused.** `alexia-mcp/src/host.rs`
   `env_name` accepts only `[A-Z_][A-Z0-9_]*`, so such a server cannot be imported at all.
8. **The submit word list misses common purchase buttons.** `plugins/browser-pilot/submit.js:8`.
   - There is no `purchase` / `complete purchase`, `subscribe`, `payment` / `continue to payment`
     or `donate`.
   - Such a button outside a `type=submit` form is a plain `browser.click`. Only core's
     open-world ask then stands, and the owner's silent list can turn that off, against D-P7-4
     ("every mode"). The list matches the P7-19 spec, so this is a spec gap.
9. **OpenCode runs with no sandbox.** `plugins/code-workers/opencode.js:5`: `opencode run` has no
   sandbox, while Codex has `workspace-write`. The start question (`index.js:69`) does not say
   this. Say it in the question.
10. **A skin install can replace another skin.** `alexia-api/src/skins.rs:295`: installing a skin
    whose name gives an existing slug overwrites that file silently. The gate calls it Safe.
11. **The library scan blocks the runtime.** `scan::scan` runs synchronously inside async
    handlers (`library.rs:882`, `plugins.rs` install). It reads up to 5,000 files of up to 2 MiB
    each on a runtime thread. Use `spawn_blocking`.
12. **`set_thinking` has no lock.** `alexia-core/src/router.rs:172`:
    - It reads, changes and writes kv `_core`/`think` without a lock or `kv_update`, so two
      sessions changing at once can lose one change.
    - Entries for deleted sessions are never removed.
13. **`ChannelSet::changed()` is unused.** `alexia-gateway/src/ask.rs:55`: it is public, but the
    gateway uses `notified()`.
14. **Channel names leak a little memory.** `bridge.rs:207`: `Box::leak` runs on every
    `PluginChannel::new`, so every change to a service's tools leaks its name again. The amount is
    tiny, but it is unbounded over a long uptime with plugin churn.
15. **Pairing state belongs to the service name, not the plugin.** `alexia-hub/src/bridges.rs`.
    kv `bridge_owners.<service>` and `bridge_self.<service>` are keyed by service. A different
    plugin that later declares the same service inherits the paired chats and the self flag.
16. **The orb window's navigation check is loose.** `src-tauri/src/orb.rs:92`: `on_navigation`
    checks only `path == "/orb"`, not the host or port. `capabilities/orb.json` allows any
    `http://127.0.0.1:*`. Pin both to the hub's origin.
17. **The Claude Code path check is lexical.** `plugins/claude-code/approve.js:334`: `inside` does
    not resolve links, so in `commands` mode an edit through a symlink inside the job folder that
    points outside it is allowed without asking. Use `realpath` on the nearest existing ancestor,
    as `plugin-smith/drafts.js` does.
18. **Duplication across P7 tasks.** Each copy is allowed, because plugins may not import each
    other:
    - `isEntry()` in every new plugin.
    - `killTree`/`cmdArg` in `code-workers/find.js`, copied from `claude-code`.
    - The yes/no `elicit` form in `code-workers` and `claude-code`.
    - Two echo filters for sent messages: `bridges.rs` `is_echo` and `bridge.rs` `was_sent`. Both
      are intended, but they sit in two layers.

    The only duplication in core is item 4. Also, PHASE.md's "not touched" list (it names
    `alexia-mcp`) disagrees with the P7-37 task spec.

## 5. Checked and found sound

- **Bridge (D217, part a):** every outward `Channel` method passes `guard`, which allows paired
  chats only. A used code is replaced. File names from senders are made safe. Echoes are
  filtered.
- **Channel plugins (D217, part b):**
  - WhatsApp: exact self JID only.
  - Signal: Note to Self only, and attachments from other chats are deleted unread.
  - iMessage: style 45, one participant, the owner's own handle.
  - Discord: DMs only.
  - Email: the mail must be the owner's under the receiving server's own DMARC/DKIM/SPF verdict.
  - Each plugin also refuses a send to any other chat.
- **Script and hook doors:**
  - Their own credentials, compared in constant time, and never the window token.
  - Rate limits keyed by SHA-256, a 64 KiB body cap, a bare 401 on every refusal.
  - Adding or removing a hook needs `confirm`.
  - Hook names are validated before the secret lookup.
- **Skins:** a strict allow-list of CSS properties and values. Fonts have no `url(`, and paths
  are slugs.
- **Scan:** links are not followed. A blocked install is undone, and an update installed anyway
  becomes unreviewed.
- **MCP import:** values go to the keychain only and are redacted from stderr. Variables Alexia
  always sets cannot be overridden.
- **data-desk:** the DuckDB instance that runs model SQL has external access off and its
  configuration locked.
- **av-tools:** ffmpeg runs with `-n` (it never overwrites) and no shell.
- **hook-bridge:** the DNS check runs on the address actually connected to, and redirects are not
  followed. source-reader and shopping follow redirects by hand.
- **browser-pilot:**
  - Card fields are refused.
  - The form is described again before submitting, and the submit is refused if it changed.
  - The tab is pinned.
- **claude-code approvals:**
  - A 32-byte token, compared in constant time, on 127.0.0.1 port 0.
  - Any error is deny.
  - The config file is deleted in `finally`.
- **plugin-smith:** never installs, runs drafts with a bare environment, and checks paths with
  `realpath`.
- No `unwrap`, `expect` or unchecked index in the new non-test Rust code that can panic on input.
