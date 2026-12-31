# Project import and sync regression checklist

## Queued for later — share a conversation outside the sync group

Let someone send a single conversation to a friend or team without joining devices to the same sync group. Preview exactly which messages and attachments would leave the workspace. Keep unrelated chats, projects, device access and credentials private. Decide separately whether to offer a one-time copy, ongoing access, or both.

## Previous release checks

Implemented in beta.171. Run these checks with disposable profiles.

## Stop sync after project removal

- Reproduce with disposable paired devices. Enable project sync, remove the local project, then choose Stop sync. Confirm the operation succeeds.
- Let the user stop sync even when the project folder or library entry is gone. Confirm retries are harmless and remote files and unrelated shares are preserved. Check again after restarting.

## Show previously imported projects

- Flag previously imported projects in the source list before the user repeats the import. Identify them by source identity and membership so projects sharing a name stay distinct.
- Distinguish a complete import from a partial one. Show the existing destination and the number of new chats, and offer to bring over only new material.
- Check fully imported, partial, renamed, and removed projects after restart.

## Claude Code project folder recognition

- Use two same-named **GDOT** folders under different paths. Determine how Claude Code identifies its project folder and compare the folder grouping and name in Spindle's preview.
- Check the Claude Code home, a directly selected project directory and individual sessions. Preserve the original project association without modifying Claude Code's data or grouping unrelated chats.

## Unreadable Claude and ChatGPT conversation titles

- Compare original Claude and ChatGPT titles with import preview, saved titles and sidebar display after restart. Check for encoding damage, raw IDs, JSON, boilerplate and fallback selection separately.
- Prefer a meaningful original title. If absent or unusable, derive a readable title from the first real request. Preserve language and emoji.
- Include a repair preview for previously imported chats. Preserve user-renamed titles and avoid creating duplicates.

## Show the source of a synced conversation

- Put a small source logo beside synced conversations in the sidebar, including OpenAI/Codex and Claude. Give it an accessible text label and a tooltip identifying the source.
- Show the source and link state in conversation settings, with a readable fallback when the source is unknown or the logo is unavailable.
- Use the actual conversation source. Changing the current model or execution device must leave the source intact. Distinguish a live connection from a detached copy and keep sidebar titles aligned.
