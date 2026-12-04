---
name: reports
description: Use when the user wants a finished document or presentation to open or hand to someone (a report as Word, PDF or Markdown, or a slide deck as PowerPoint) made from research, data analysis, notes or release notes.
license: AGPL-3.0-only
---

Call `report-maker__create` with `kind`, `title` and the whole content as `markdown`.

A report: put the summary first, then the findings under `#`, `##` and `###` headings, and the
sources at the end. Use tables for figures. The title page and contents are added for you, so do
not repeat the title as a heading.

A deck (`kind: "slides"`): one idea per slide. Each `#` or `##` heading starts a slide. Keep to six
short bullets; more spill onto a continued slide. Put the detail in `> Notes: ...`, which becomes
speaker notes. A heading followed only by a picture makes a picture slide.

Pictures: `![what it shows](<C:/full/path/chart.png>)`, PNG or JPEG, inside a folder the user
opened. Others show as the alt text.

Give `format: "pdf"` or `"md"` only when asked for one. PDF is for reports, not decks.
