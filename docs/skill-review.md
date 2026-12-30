# Reviewing and using a skill

A skill is a reusable guide. Spindle can supply it with a message even if the model struggles to call tools.

See the [skill loading trials](skill-loading-trials.md) for model results and test limitations.

## Start with a local copy

1. Put the skill in a dedicated folder in your workspace. Open **Settings → Skills → Review workspace skill…** and select its `SKILL.md`. You can also review a draft or a synced entry from the same screen.
2. Read the warnings, expand **SKILL.md** and check each included example or reference. Consider what the instructions ask the model to read, change or send. **Dismiss** leaves the skill disabled or keeps the previous version.
3. Choose **Enable reviewed text on this device** to save that exact copy. Click **Disable on this device** to withdraw access. Disabling cannot retract text already sent or remove it from previous conversations.
4. Type `/skills find changelog` to find an enabled guide. Try `/release-summary Draft notes for the changes above` or `Use $release-summary to draft notes`. The first recognized mention supplies the guide directly. Spindle can include a small matching example automatically.

For an answer based only on supplied information, end the request with **Answer without tools.** In ordinary chat this hides the tool menu and blocks tool calls for the request. The reviewed text still goes to the selected model, including a cloud model if you chose one. A model with all tool permissions denied also gets a shorter prompt when you select a reviewed skill.

For a long guide, Spindle looks for a section that clearly matches your request. For a narrow task such as a single bullet, it can pick out relevant paragraphs and list items. Words in code blocks don't influence the section choice. Your request follows the reference material. If the section match is ambiguous, the model gets the first page. Excerpts can omit context, so ask for the full guide when you need to follow a complete procedure.

For a bullet or one-line answer, Spindle can suggest a blank pattern based on a literal field in the guide. For instance, a guide that shows `Owner @...` and a request that mentions a ticket number and an account can produce `- <description> (#number). Owner @...`. The model fills in the values. Conflicting field patterns suppress the hint. Spindle never inserts names or numbers into the hint.

Built-in guides are available immediately. Previously installed third-party guides need one review on this device. Changes to the source folder do not change the saved copy. Review the folder again to update it. When skill sync is on, devices share the main definition. References and approvals stay local. A changed definition pauses access on the receiving device. To include its references, review the full folder on that device.

## What is imported

Spindle supports a text-only subset of the [Agent Skills format](https://agentskills.io/specification). A minimal file looks like this.

```markdown
---
name: release-summary
description: Write short user-facing release notes from a verified list of changes.
---
Group changes by user impact. Cite only supplied issue numbers.
```

Use a unique lowercase name beginning with a letter, up to 48 characters with digits or hyphens. Use a one-line description. In a dedicated folder Spindle reviews Markdown under `examples/` and `references/`. A standalone Markdown file and a file at the workspace root are reviewed on their own. Spindle never starts a bundled plugin, registers an MCP server, grants a tool permission or installs dependencies through this import.

Checks limit each document to 64 KiB, the combined text to 192 KiB and the reference list to 32. Scanning stops past 96 entries or five levels of subfolders. Avoid links, executables, archives and plugin settings. If a package fails review, inspect the source and choose a smaller text-only folder you trust.

## What a warning means

The scan looks for commands, network transfers, credential and personal data references, file changes, paths outside the folder and encoded instructions. Some patterns block activation, including known attempts to override instructions, hidden control characters and certain destructive commands. A match can flag a harmless example. A clean result can miss a hazard. Review the exact text even when there are no warnings.

The saved text may go to the selected model provider. The loader treats it as reference material. Existing permissions still govern actions. The normal file reader and content search route standard skill documents away from raw reads. These checks do not sandbox a model with separate shell, browser or other broad access. Keep those permissions scoped to the task.

## Commands and model access

| Action | Command |
| --- | --- |
| Review a local folder or draft | `/skills review path/to/skill` |
| Review a synced copy | `/skills review-installed release-summary` |
| Confirm the open review | `/skills approve <review-id>` |
| Cancel a review | `/skills dismiss` |
| Turn off access locally | `/skills disable release-summary` |
| Remove the installed definition | `/skills remove release-summary` |

The older `install` and `validate` commands open a review. They cannot enable a guide by themselves. The approval ID expires on dismissal, a new review or a restart.

Models can use `read_skill` without arguments to list enabled guides, or with `query` for up to five ranked matches. Supplying `name` reads the first page. Combining `name` and `query` asks for relevant passages within that skill. An explicit `page` always reads the original text. Use `reference` for an exact listed name, as in `{"name":"release-summary","reference":"examples/weekly.md","page":1}`. Reference reads never open a live path. Models have no approval tool.
