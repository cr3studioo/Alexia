# Reports and slides

Provides `document.create`: Markdown in; a Word report, PDF, PowerPoint deck or Markdown file out.
Files are written to the plugin's own folder and attached to the answer. None is ever replaced.

Pictures must be PNG or JPEG files, named by full path, inside a folder opened in Alexia.
Anything else shows as its alt text.

Settings: `font` (Word and PowerPoint) and `accent` (a hex colour).

PDFs embed Calibri (Windows) or Arial (macOS). Where neither exists, the built-in Helvetica is
used, and it cannot draw Czech diacritics or other letters outside Western European ones.
The `font` setting does not apply to PDF.

Word asks to update fields on opening: say yes to fill in the table of contents.
