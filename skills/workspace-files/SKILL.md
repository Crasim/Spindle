---
name: workspace-files
description: Find and edit project files with targeted reads, reversible patches, tests, and final sandbox merge.
---

# Change workspace files

1. List the working folder or search for the symbol or phrase. Read the relevant lines. The next cursor is for a different range, and the file hash identifies the revision.
2. Reuse current-revision lines already in context. If needed, read a targeted window with `start` and `lines`. Set `context: "keep"` for a range needed across several edits and `context: "release"` when finished with it.
3. Use `patch` with exact old text, the replacement, and the hash from that file's current revision. Use `create` for new files. If the hash or text is stale after a change, search for the edited symbol and read the smallest new range before retrying.
4. Test and inspect files through the same project workspace tools. Those tools see staged edits together. Avoid reopening the host copy to check staged code. Finish the batch and let the chat apply it or offer final review according to the project's settings.

Report confirmed file paths, the checks that ran, and any specific failed check. Use `file_history` for previous revisions when offered. If a permission prompt is pending, wait for it.
