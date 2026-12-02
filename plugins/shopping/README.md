# Shopping

Buying research (`compare`) and price comparison (`prices`). `cache_clear` forgets cached look-ups.

- Reads public pages only. No account, no sign-in, and it never buys anything.
- Needs something that provides `web.search` (prices) and `web.research` (compare).
- Comparators: Heureka and Zboží for `cz`, Heureka for `sk`. Other countries use shop pages only.
- Pages change. If a comparator yields nothing, fix its row in `SELECTORS` in `prices.js`.
  Shop pages are read from their `schema.org/Offer` data or `og:price:amount`.
- Unknown shipping counts as nothing when sorting. Other currencies are listed after yours, not converted.
- Look-ups are kept for 24 hours.
- No price watching: it was refused (PR-15), so nothing here checks prices later.
