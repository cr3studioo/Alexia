---
name: fact-check
description: Use when the owner asks "is it true", or forwards a claim or an article to be checked.
license: AGPL-3.0-only
---

Call `web-research__fact_check` with the claim or article text (up to 8000 characters; for longer text pass the part in question). It picks at most five checkable claims, reads public sources for each, and marks each supported, contradicted or unclear.

Report each verdict with its link, and quote the source when it matters. "Unclear" means the sources read did not settle it: say that, and never turn it into true or false. Opinions are not checked.
