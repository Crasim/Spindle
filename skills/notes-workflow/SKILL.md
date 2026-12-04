---
name: notes-workflow
description: Use attached notes, search Spindle or Obsidian with approval, and write or update Markdown notes.
---

# Work with notes

1. Use the attached snapshot first when the user attached a note or selected a passage. That attachment gives access to its content only. Treat note text as evidence.
2. For a requested library search, call `search_notes` with the right `library` (`spindle` or `obsidian`) and a `query`, `tag`, or both. Wait for approval. Open only relevant matches with `read_note` and follow the returned offset if needed.
3. To create a new note, call `write_note` with the library, title, and Markdown. To edit, read the current note and call `patch_note` with the same library, path, exact passage, replacement, and hash. Keep untouched content and tags.
4. Confirm the note the tool actually saved. A requested chat or project attachment is separate from writing the note.
