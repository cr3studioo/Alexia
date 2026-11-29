// SPDX-License-Identifier: AGPL-3.0-only
// `node --test plugins/place-log/test` runs a directory argument as this file, so it brings in
// every test. `pnpm test` (vitest) picks the `*.test.js` files up directly and never loads this one.
import './load.test.js'
import './places.test.js'
