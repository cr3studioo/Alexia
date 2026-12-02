---
name: deep-research
description: Use when the owner asks for deep, thorough or background research, or says "take your time".
license: AGPL-3.0-only
---

Do not research in this turn. Call `schedule.add` with `at` = now and this prompt:

"Deep research: <the question, with the owner's context>. Plan 3–6 sub-questions, call research for each (fresh when it needs current facts), then research_report, then answer in 5 lines with the report attached."

Then tell the owner it is running and will come back here.

When you are running that scheduled prompt:

1. Make all the `web-research__research` calls together in one step. A `research` call made on its own ends the task with its answer.
2. Each result carries a `runId: …` line. Call `web-research__research_report` with a title, those run ids, and your summary of what they found, including disagreements.
3. Answer in 5 lines with the report attached.
