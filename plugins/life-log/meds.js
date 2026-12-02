// SPDX-License-Identifier: AGPL-3.0-only
// Stub: P7-29 fills this. `tools()` entries are { name, config, handler } as `alexia.tool` takes
// them; `notices` returns notice items, `brief` a string or null. An optional `done(key)` returns
// { closed }. index.js passes the UTC offset in minutes as a last argument.

export function createMeds() {
  return { tools: () => [], notices: () => [], brief: () => null }
}
