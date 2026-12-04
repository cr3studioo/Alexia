---
name: buying
description: Use when the owner is deciding what to buy, or asks what something costs or where to get it.
license: AGPL-3.0-only
---

1. If the need or the budget is missing, ask for it before searching.
2. For "which one", call `shopping__compare` with the need, budget and must-haves. Show 3 to 5 candidates.
3. For "how much" or "where", call `shopping__prices` with the exact product name and model.
4. Say what each candidate is bad at, not only what it is good at.
5. Give every price with the date it was seen, and say when shipping is unknown.
6. Never call one "best" without saying why it is best for this need.
7. Check that an offer is for the same model before comparing it.
8. These tools never buy. Buying happens only through the browser, and only after the owner says yes to that purchase.
9. Price watching is not available: do not promise to say when a price drops.
