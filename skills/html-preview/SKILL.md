---
name: html-preview
description: Save an HTML page, test its interactions and browser errors, and open it in Spindle’s Browser panel.
---

# Deliver a working web page

1. Write HTML and its relative assets into the project folder with file tools. If iterating, search for the relevant elements and patch the existing files.
2. When `browser` is available, run it on the saved page. Check the actual interactions the user requested and inspect console errors and failed network requests. If browser testing is unavailable, verify the saved files and explain which checks are pending.
3. Call `preview_html` with the saved relative path. Spindle opens the interactive page in its Browser panel. Include the resulting path or link so the user can reopen it.

```spindle-tool
{"name":"preview_html","args":{"path":"index.html"}}
```

Use separate calls for creating files, testing, and previewing. Wait for each result.
