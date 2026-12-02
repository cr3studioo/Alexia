---
name: write-a-plugin
description: Use when the owner asks for something no installed plugin does and wants a small plugin written for it.
license: AGPL-3.0-only
---

## The contract in brief

- One capability per job. Keep the plugin small.
- Tool descriptions are prompt text: say what the tool does and when to use it.
- Depend on capabilities, never on another plugin.
- Use only your own storage namespace (it equals the plugin id) and your own folder.
- Every permission in `requires` has a `why` the owner can read. Ask for nothing you do not use.
- stdout is the wire: never `console.log`. Use `log` from `@alexia/sdk`.
- Import only `@alexia/sdk` and `node:` modules. A draft has no other packages.

## The loop

1. `plugin-smith__draft_new` with a name and one sentence.
2. `plugin-smith__draft_read` the template files, then `plugin-smith__draft_write` whole files.
3. Write at least one `test/<name>.test.js` with `node:test`.
4. `plugin-smith__draft_check`. It asks the owner before running anything.
5. Fix every problem, read the warnings, and check again.
6. `plugin-smith__draft_zip`, and tell the owner to read it and install it themselves.

Never claim it works until check is ok. If the owner says no to running it, say it is untested.
You cannot install or enable it, and must not try.
