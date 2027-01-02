# Using Spindle

[Spindle](../README.md)

## Working in the desktop app

- Use **Projects → +** to choose [Classic or Dynamic](projects-and-sync.md#projects). Dynamic keeps a main thread and shows delegated tasks underneath it.
- Above the conversation, **Run on** picks a computer and [**Run in**](connected-chats.md#choose-where-to-run-a-message) opens the app and session for your next message.
- Start a conversation, select a model, and type a message. Enter sends it and Shift+Enter inserts a line break. Responses appear as Ollama generates them. Recent chats reopen from the sidebar.
- The default tabs are **Chats**, **Projects**, **Bobbins** and **Misc**. Chats lists standalone conversations, Projects groups conversations by folder and Bobbins shows your roster. Switching lists keeps your draft and scroll position. Search stays above the tabs and Settings stays at the bottom.
- Choose a conversation or another destination in the sidebar to leave an open settings panel. Selecting the current chat returns to its messages. While Spindle is open, you can return to unfinished conversation settings or a new project draft. On a phone, closing the drawer without choosing a destination keeps your current panel open.
- Open **Misc** and tap the pin beside a view to add it to the tab bar. Tap again to remove the shortcut. You can also pin Connected chats, Work queue, Notes, Automations and Usage. Misc always stays available. Each device remembers its own layout.
- In **Misc**, select **Reorder** to show handles on the tabs and shortcuts. Drag an item to its new position, or tap it and then tap its destination in the same list. Moves save immediately on this device. Select **Done** to hide the handles. On desktop you can also drag directly without entering Reorder.
- The tab bar and Misc list have independent orders. You can move **Misc** anywhere in the bar. **Reset layout** restores both defaults and keeps pinned conversations and notes.
- On desktop, Spindle remembers whether you quit maximized or windowed for each workspace on this device. Windowed mode opens at the default size.
- **Pinned**, **Recent** and **Unread** bring standalone chats, project conversations and notes together. Recent sorts by the last recorded conversation activity or file modification. Archived chats stay in Archive. In these lists, select the title to open an item, the icon on the left to change its read status or the pin on the right to keep it in Pinned.
- Use **Pin** in a chat's menu or the pin beside a saved note's title. You can also right-click a note card to pin it or mark it unread. Spindle checks local notes and a connected Obsidian vault for changes while these views are in use. Existing notes start as read. Opening an updated note marks that version read. Note pins and read status stay on this device, separate from the Markdown files.
- Open the shield in chat to choose [normal access, supervise a task or pop out the activity monitor](supervised-mode.md). Tool availability depends on the model and workspace permissions.
- Choose **Draft a plan** or enter `/plan <task>`. Use `/plan revise <change>` and `/plan accept <revision>` to work from a specific draft. `/goal <objective>` sets a continuing objective for the chat.
- While a chat is working, **Enter** sends a follow-up and **Ctrl+Enter** queues it for later. Swap these shortcuts in **Settings → Conversations**. With enhancement workflows off, sending a follow-up by keyboard steers the next model step. You can always type `/steer <correction>` or `/queue add <task>` to choose when Spindle should act. **Stop** cancels inference and holds remaining work. The Work queue lets you remove or promote a waiting message.
- Open **Response settings** beside the model picker or under **+** in narrow chats. Turn on **Enhancements** by clicking anywhere on the row. You can also use **Settings → Conversations**, or **Settings → Models → Advanced** followed by **Save**. The switch applies to all models in this workspace on this device. You can change a model’s **Thinking** level independently, including setting it to **Off**.
- On eligible requests, Spindle prepares a brief using recent messages, the current plan and attached text. The planner can assign two or three read-only helpers to the selected model for independent parts of a task. The lead checks their findings and runs workspace actions with the chat’s usual permissions. Extra calls use more tokens.
- Smaller models and models with up to 8,192 tokens of context get shorter planning instructions. For parallel help, describe the independent tasks and include the facts each helper needs. Helpers cannot open files or inspect images. Spindle keeps the request, files and recent evidence ahead of optional notes when space is tight. It can use a brief with just the findings that fit.
- For a machine-readable reply, specify the fields, how to handle missing values and the required format. With Enhancements on, Spindle can remove a Markdown fence around a complete JSON object or array when you ask for JSON only. Verify the values before using them.
- To see what happened, check **Panel → Context** for the latest request or **Automations → Runs → Timeline** for saved steps. A one-call limit leaves room for in-prompt guidance only. A brief, two helper calls and the answer take at least four calls. Spindle also estimates the tokens needed for the final answer. A tight run budget can skip planning or helpers even with calls left.
- With enhancements on, send a plain-text follow-up in a working chat to let Spindle choose when to handle it. A correction such as “use Celsius” goes to the next model step, even if a tool is still finishing. A separate question that can be answered from the available text can go to a read-only helper while the original work continues. Work that needs to wait goes in the queue. If Spindle cannot identify the active task, or a helper cannot finish, the follow-up stays queued. Its status appears beside the message in the chat and in **Work queue**. Messages with attachments and chats with linked notes use the normal queue so their files and notes reach the answering model. Use the queue button or shortcut to put a task aside yourself.
- The expansion fits the task. For a coding fix it can identify an existing pattern and a test. For a story it can choose a setting, motive or turning point. For a scientific or medical explanation it can identify the concepts the reader needs first and facts that need checking. It makes reasonable assumptions without pausing for questions. Your original message and constraints still guide the answer. See the applied brief in **Panel → Context**. The extra call uses the same thinking setting, generation budget rules and provider timeouts as the answer. It uses more tokens and can take longer. If it fails or the quota allows only one call, Spindle gives the answering model a short version of the guidance when space permits.
- Select a helper by name in **Summary** or **Helper activity** to open its conversation in the resizable right panel. Each helper gets a name such as *Cedar Finch*. The **Subagents** tab shows its model, assignment, public replies, tool exchanges and status. You can follow a running helper as its provider streams text. **Needs lead** means the main model has work to resolve. Saved conversations stay with their chat. Older runs show the excerpt saved by that version of Spindle.
- Ask for a named helper in chat. Helpers start with inherited permissions. A Medium caller can use a High-rated helper at Medium immediately. This also applies to tool actions in a user-started `/subagent MODEL assignment`. If a specific assignment needs higher trust, the spawning model can request it in chat. The approval shows the helper, assignment and level. Project limits still apply. Helpers invoked by `call_model` return findings or source to the lead.
- If the calling model needs delegation permission, choose **Allow once**, **Set model trust to Medium**, or **Deny** in chat. A saved change applies that level’s permissions to the calling model on this device. Models can also use `request_permission` to request a specific tool action.
- Answer a model's question on its card. Pick a numbered choice, type your own answer or skip. When one question is open, you can also send just the choice number from the composer. Use the card for free text so it reaches the question instead of becoming a follow-up.
- Open **Overview** above the messages to see branches and helper activity. A dot marks running helpers. **Overview → Summary** shows the plan, models and running helpers, resources used, and expandable file diffs. The summary also appears beside a chat when there is room. Use **Overview → Details** for session information. Each chat has its own work sessions. An hour of inactivity starts a new session when work resumes. Switching between chats keeps each session intact.
- Use **…** on a message to copy it, edit your own prompt or read a reply aloud. **Retry in new version** resends the original prompt and can repeat tool actions. The previous version stays available. **Verify and repair** asks Spindle to check an eligible reply. **Branch full chat** copies the entire conversation, including messages after the one you selected.
- Expand **Working** or **Worked** to see the tool calls, searches, results and progress updates in order. The latest update stays visible while the model finishes. A search result inside a folded group opens the group automatically.
- A model switch appears on one line as **previous model → new model**. Tap it to see both full names. **Fallback** marks an automatic switch.
- For a quieter view, select the four corners beside **Overview** or press **Ctrl+Shift+Space**. Focus mode keeps the conversation and composer visible. Use the corners beside **+**, the shortcut, **Esc** or Android Back to leave.
- Adjust the per-request tool budget in **Settings → Run limits → Tool step limits**. Conversations default to 30 steps and Bobbins to 12.
- In **Settings → Run limits**, cap model calls, total input and output tokens, or elapsed minutes per request or Bobbin run. Zero leaves that limit off. Calls include retries and helpers. Time starts at the first model call and includes waits. Spindle estimates missing token counts, so the last call can exceed the budget.
- Spindle automatically renews the token allowance for the same run by default. Account budgets, household reserves, provider limits, model call counts and time limits still apply. To require approval each time, turn off **Settings → Run limits → Automatically continue at the token limit**. With approval enabled, choose **Continue** or **Cancel** beside the message box. An older failed reply can start a fresh run with **Continue interrupted request**.
- Choose a **Model** alongside the first prompt on a project's page. Expand the arrow beside a chat in the sidebar or project, then select a subagent to read its conversation in the main area. **Parent chat** takes you back. Select a subagent in **Summary** to inspect it in the side panel alongside the conversation.
- In a long subagent conversation, use the tick marks or **Sections** to jump to an assignment, reply, heading or named code block. Turn numbers distinguish revisions of the same file. Long sections have additional jump points.
- Choose **Reply in parent** under a finished answer to return to the parent composer with your draft intact. Select the quote to preview it, or use **×** to remove it. Spindle quotes up to 700 characters of the answer with the subagent name, turn and task number. It leaves out the work log and tool calls. Write your follow-up and choose **Send** to ask the parent.
- **Projects** and **Conversation settings** show token usage by model. Bar length compares each model with the busiest model in that chart. The percentage is its share of total tokens. The legend gives exact counts. **Other input** excludes reported cache hits. A dash means no count was reported. Imported usage stays separate. **Runs** also shows recent calls that didn't produce saved replies.
- **Ask a swarm** lets you assign up to eight roles. Pick the same model for several roles or mix connected models. Tap a glyph beside a role in the swarm editor or at the top of its conversation to choose from 24 shapes and 12 colors. The glyph also appears in the chat Summary. Use `/helpers` for a text history of helper calls.
- Workers run one at a time and receive the shared brief independently. The chat model synthesizes the reports, explains which evidence supports a conclusion, and calls out unresolved disagreements or missing findings. A model can also start a swarm from a normal chat and receive the findings there. Use `/swarm Check boundary conditions --workers 3` for three workers on the chat model, or repeat `--worker role=model` to choose each model. Use `/steer --worker reviewer <correction>` for one role.
- Choose **Run on** just above the messages to switch between this device and paired devices. In a narrow chat, look for the screen icon and device name across from **Overview**. You can also use `/run-on`. Wait for a running task to finish before switching devices.
- As the chat narrows, Spindle groups message tools under **+**. The model picker, microphone and Send stay on the toolbar. Tap **+** to choose **Run on**, change response settings, check available usage meters, choose swarm workers or recover earlier work. Scroll the menu if the keyboard is open.
- To keep this layout on a wider screen, enable **Settings → Conversations → Always use compact toolbar**. Each device remembers its own choice.
- Use **+** or the paperclip to attach **Files**, **Notes** or **Another conversation**. A screenshot and a log can go in one message. Check the action and destination under the composer before sending. If Spindle rejects the submission, it restores the draft and attachments to the original chat.
- **Settings → Skills** includes guides for image generation and editing, ComfyUI workflows, workspace files, HTML previews, web research, notes, project recall, Browser Link, and Android builds. Spindle includes one relevant built-in guide automatically for matching requests. You can also invoke any guide with `/<name> <task>`.
- To add your own, open **Settings → Skills**. Choose **Review workspace skill…** or review a draft. Check the warnings, read the text and references, then choose **Enable reviewed text on this device**. You can disable it later without removing it from other devices.
- Type `/skills find release notes` to look up a guide. Mention `$release-summary` in a message or start with `/release-summary` to supply the instructions directly. This works even when the model struggles with tool calls. See [reviewing skills](skill-review.md) for supported files, safety checks and limits.

## Keyboard shortcuts

Press **Ctrl+/** or open **Misc → Shortcuts** for the live guide. Search by action or key. **This view** highlights the current chat, project, note, Bobbin or file review. **All shortcuts** includes other views. Select an action to edit its shortcut.

Press **Ctrl+Shift+P** or open **Misc → Commands** to find and run a command. Type a few words, use the arrow keys to select a result and press **Enter**. **Esc** closes the palette and still stops active computer control.

Open **Settings → Keyboard shortcuts** to select a binding or **Assign**. Press a combination with Ctrl or Alt, or a function key from F1 to F12. If another action uses it, choose **Move shortcut** to unbind the old action or **Cancel** to keep both unchanged. **Clear** removes a binding, **Reset** restores one action and **Restore defaults** resets the whole keyboard layout on this device. The guide and menu hints follow your changes. Common editing keys are reserved. Set the behavior of Enter and Ctrl+Enter in **Settings → Conversations**.

## Archive and cleanup

Open a chat’s menu and choose **Archive**, or choose **Archive project** from the project menu. Archiving a project hides its folder and chats on this device. Its files, sync settings, schedules and individual chat archive choices stay in place. Archiving an individual chat follows its usual sync settings.

Go to **Misc → Archive** to search by name, open items and restore them. Pin Archive in Misc for quicker access. Restore a project to bring back its active chats. A chat that was archived separately stays archived until you restore it too.

For cleanup, filter the archive, select individual archived chats or **Select idle chats**, and choose **Restore selected** or **Delete selected…**. Chats with active work or schedules are excluded. Chats hidden only by archiving a project are also excluded. **Delete project…** has a separate confirmation that includes the project’s active and archived chats. Review the sync and file options before confirming.

### Where a chat is deleted

**This device only** is the default. Spindle removes the chat here and remembers to skip it when syncing. Other devices keep their copies. Choose Archive instead if you might want to restore the chat here later.

On the device that first synced the chat, you can select **All devices** and confirm **Delete on all devices**. Other devices apply the deletion when they next sync the conversation. Offline devices and busy chats may take longer. Changing **Run on** does not change which device can delete everywhere.

For a batch, the all-device option appears only if this device is the verified original for every selected chat. Copies, ambiguous branches and older shares with unknown origin only offer local removal. Deleting a chat leaves saved files and earlier encrypted revisions on disk. Spindle does not delete the original conversations in other apps.

## Inline visuals

Ask for a diagram, chart, illustrated guide, or status panel in chat. For example, “Show the production chain as a flowchart and plot output by shift.” Tap a chart to inspect its values, a picture to open its preview, or **</>** to copy the visual source. See [inline visuals and examples](inline-visuals.md) for chart formats, diagrams, and galleries.

## Device status

In a regular chat, ask “Before building, check free space on this project’s drive and tell me how busy this machine is.” The model can call `device_status` to take one read-only snapshot. It runs on the device executing the chat. A model hosted elsewhere may be using different resources.

- **Disk** shows capacity and space available to Spindle on the volume containing the original project folder. A chat without a project uses its own working folder. The tool does not scan the folder or calculate its size.
- **CPU and GPU** show recent utilization. Windows reports the busiest GPU engine. Linux uses the highest reported GPU busy percentage exposed by the graphics drivers.
- **RAM** shows total and available physical memory and the percentage in use.
- **Power** shows whether external power is connected, battery level and charging status when available.

A missing reading appears as `null`. Mobile restrictions and driver support can limit the readings. The tool uses the chat's read permissions and accepts no arguments. It cannot select another device, path or process. The snapshot goes to the selected model as a normal tool result and can appear in synced chat history. It contains no filenames, process names or device identifiers. Sampling ends after each request.

## Worklists

Use **Overview → Worklist** or **+ → Worklist** for work that needs the same care on every item. Select this device under **Run on**. Describe the job, set the number of items if it matters, and choose **Draft worklist**. The first request only drafts the list or asks a question.

For example, enter `/worklist --count 8 Design eight distinct creatures for a fictional field guide`. A draft with seven names cannot start. Edit the names, shared requirements, assignments and checks. Split any step that asks for several different deliverables. Here is one way to divide a field guide entry.

| Assignment | Done when |
| --- | --- |
| Sketch the silhouette in words | A reader could distinguish it from the other entries by its outline. |
| Choose its palette | Each color has a specific placement on the silhouette. |
| Describe its habitat | The location explains two features already described. |
| Write an observation of its behavior | A concrete scene shows how it uses that habitat. |
| Compose a portrait brief | The brief preserves the outline, colors and setting. |

Choose **Start worklist** once. Spindle runs all five assignments for the first creature before starting the second. Each request gets the current item, its assignment and check, shared requirements and earlier results for that item. Long results can be shortened to their handoff notes. Other items and future steps stay out of the worker prompt. Put anything that must apply across items in **Shared requirements**. Full results stay in the chat.

Eight items with five steps take at least 40 worker requests after planning. **Review each result** adds a fresh check by the selected model for each step. A reviewer can ask for one revision and check it again. A second rejection pauses the work. Reviews are model judgments. Verify consequential findings yourself.

### File audits

In a project chat, choose **Read-only audit of project files** or enter `/worklist files Audit each file for missing error handling. Cite the lines and explain the consequence.` Spindle takes a local inventory before planning. Inspect **Included files** and uncheck any sensitive files before starting. Spindle follows project export exclusions and skips links, hidden paths and common credential files. **Outside audit scope** lists common binary formats, files over 2 MB and files you manually excluded when starting. These files earn no credit. The inventory stays fixed for the run. A new file requires a fresh inventory.

The planner receives the brief. The worker can request reads of its assigned file through normal permissions. Each audit step needs recorded reads covering the whole file at one revision. An unreadable file, unsupported binary, file over the 2 MB text limit or gap in the reads can stop the audit. The count measures coverage of the listed files. It cannot guarantee that the reviewer spotted every defect.

### Progress and interruptions

Open the worklist status above the chat to inspect a step or jump to its answer. **Pause after step** saves the next position. Stop interrupts the current request. Check for tool effects before retrying an interrupted step. **Resume here** continues from the first unchecked step. The cursor is local to the chat on this device. Chat messages can still sync. Closing the worklist removes its checklist and keeps the results.

You can also use `/worklist show`, `/worklist answer <clarification>`, `/worklist start`, `/worklist start review`, `/worklist pause`, `/worklist resume [correction]` and `/worklist clear`. The automatic steps in a run share its call, token and time limits. Explicitly resuming starts a new run budget. Account and household limits still apply.

## Bobbin conversations and notebooks

The branching folder marks a **Dynamic project**. Expand its main conversation to find delegated work. Classic projects use a plain folder.

Select a Bobbin to see **Main conversation**, **Notebook** and its **Task threads** in the sidebar. Choose **Talk it through…** to start an interview. Type a reply over multiple lines with Shift+Enter on desktop, or tap a suggested choice. **Draft brief now** includes your current reply and ends the questions. Review the brief before saving it as an assignment. Scheduling remains a separate choice.

With **Remember recent work** and notebook access enabled, a Bobbin can create and update its own pages without asking for approval. Suggestions left over from an earlier version remain available for review while the Bobbin keeps working. **Copy to Notes** creates a separate Markdown file that belongs to you. Each notebook holds up to 32 pages of 8,192 bytes each. **Memory** still holds your preferences and recent context. Changing the model or access disables notebook access until you enable it again.

To share one of your own notes, save it, open **Notes → Share with a Bobbin…** and select the recipient. The Bobbin receives a snapshot. It can suggest changes, but only you can merge them. On the home device, open **Suggested edits** in the note or review the page in the Bobbin’s **Notebook**. Removed text is struck through and additions are underlined. Select changes to merge. Unchecked changes stay pending, and **Dismiss** keeps your text.

Save any open draft first. Spindle preserves unrelated edits made since sharing. If you changed the same passage, compare it in **Notes**. **Replace my edit** is off by default. For an overlap that cannot be separated safely, edit the note yourself and dismiss the suggestion. Merging does not share your other edits back with the Bobbin. Removing a notebook page leaves the original Markdown file intact.

### Reach a Bobbin from another device

1. Pair your devices in **Settings → Sync** and enable conversation sync. On the home device, open the Bobbin and turn on **Sync this Bobbin**. Existing Bobbins start with this switch off.
2. To send work or answer questions from a paired device, on the home device open **Settings → Sync → Devices → Manage** for that sender. Enable **Allow this device to run conversations here** only for trusted devices.
3. Open **Bobbins** on the other device. The home computer appears under **Run on**. Check **Needs attention** for questions. Work and schedules still run at home. One message at a time can wait per host for up to 24 hours. Both devices need a sync pass for delivery and another for the receipt. Use **Sync now** if background sync is off. Bobbin sync uses regular device sync. A relay-only website does not store these records.

Paired devices see recent tasks, questions and the Bobbin's own notebook pages. With background sync enabled, new work, answers and receipts can go directly to an available paired device. Hosted check-ins still use the configured schedule. An offline device will need to reconnect.

Interviews and messages can sync, so leave private text out of your instructions. A notebook task's transcript waits until the task finishes. If the Bobbin reads a note you lent it or proposes an edit, the transcript stays on the home device. Other devices show its status and where to review it. After working with a shared note, start a separate task to create or update the Bobbin’s own pages. Turning off Bobbin sync withdraws the listing on the next sync. Earlier copies of chats are retained.

## Notes

Open **Misc → Notes** in the sidebar and select **New note** to open the editor immediately. Give the note a title before saving it. The toolbar inserts headings, emphasis, lists, links, tables, images, and tags. **Preview** renders Markdown and local PNG or JPEG links. On Windows, **Add image file** copies an image beside the note. External image URLs open when clicked. Use **Save** or Ctrl+S, then **All notes** to see your sticky-note cards.

Choose **Obsidian vault** or **Settings → Connectors → Obsidian** to connect an accessible vault folder. Spindle opens the vault's Markdown files directly. Use **Refresh** to reload a saved note and discover new files. If the note changed on disk while you were editing, Spindle keeps your draft and reports the conflict. Android requires a folder the app can read and write.

Open a chat, then select **Attach to chat** on a saved note. A snapshot of that note goes with your next message. Repeat from another chat to attach the same note there. The Notes library and vault connection live on the current device.

Use **Tag** or type a tag such as `#release/checklist`. Spindle also recognizes `tags` in Obsidian front matter. Ask the model to search Spindle notes or your Obsidian vault by text or by tag. Each search separately asks permission to share matching names and short excerpts with that model. Attaching a note only shares that note's snapshot.

### Manage several notes

In **Notes**, filter by name, choose **Select**, and tap cards or **Select all**. On desktop, Ctrl-click toggles a card and Shift-click selects a range. Changing the filter clears the selection so hidden notes cannot be removed by mistake.

- **Attach to…** lets you choose the current chat or find another conversation. You can also use **Attach → Notes → Select multiple** while composing. Saved copies appear in the draft for review. The message limit is eight files and 16 MiB total. If there are fewer free slots than notes, Spindle combines them into one Markdown file with headings. A failed batch leaves your existing draft intact.
- **Manage** lets you pin, unpin, mark read or mark unread in one step.
- **Remove…** shows the selection before moving files. To undo it, open **Trash**, select the notes and choose **Restore**. A newer file at the original path is never overwritten. The hidden `.spindle-trash` folder is inside the selected library. Moving Obsidian files can affect other devices through vault sync. Earlier copies in chats and projects stay in place.

### Unicode text

Spindle reads UTF-8 and byte-order-marked UTF-16 Markdown, plain text attachments and JSON chat exports. Editing an existing Markdown note preserves its original encoding. Extra fonts for symbols, math, music and emoji are included offline. East Asian and other scripts also use available system fonts. Emoji render in monochrome. Some joined emoji and scripts that require complex shaping may show separate glyphs.

## Recognize and update imported conversations

Open **Search** and choose a source such as **Open WebUI** in **All sources**. Leave the search field empty to browse that source, or enter text to narrow the results. The **WebUI** tag in chat and project lists identifies imported Open WebUI conversations. The source comes from the import record and stays with the chat after a rename or model change. Older chats without a recorded source cannot be identified from the model alone.

In **Connected chats**, Claude's **Conversation** view groups messages by request. Expand **Work** for updates and **Subagents** for saved worker replies on the source computer. Choose **Transcript** to review the original visible sequence. See [Connected chats](connected-chats.md) to sync an OpenCode library with your paired devices.

On desktop, go to **Settings → Imports**. For Claude Code, select the home folder, its **projects** directory, one session directory inside it or a session JSONL file. The first recorded working directory determines the project. Check the full path when projects have the same name. A session in a subfolder can appear under the subfolder name. The source folder names can be encoded.

**Preview projects** shows previous destinations and counts new chats by source ID. Reimporting a group skips known chats, including ones you renamed. Check the suggested destination before accepting. The local Codex and Claude Code scanner also lets you search **Projects** by folder path or chat title. It uses the original workspace. See the [import guide](harness-import.md) to copy into a different folder.

For an existing import, use **Review imported titles**. Compare the old and suggested titles, select the changes you want, and choose **Apply**. Suggestions come from the first readable request when the original name looks like an ID, placeholder or message wrapper. A chat renamed since the preview is skipped. The original messages stay intact.

Hover over a source badge or open **Conversation settings** to see where a copy came from. **Connected chats** identifies the source and whether it is read-only, synced or enabled for experimental connected send. An imported copy or detached branch keeps its source label when you change models or execution devices. A source badge by itself does not enable sending.

If you removed a project before stopping sync, **Stop sync** can use the saved project association. Repeating it leaves the folder removed and preserves files on other devices.

## Import Open WebUI chats and notes

In Open WebUI, use a folder’s **⋯ → Export** or **Settings → Data Controls → Export Chats**. For standalone chats, choose the JSON under **Spindle → Settings → Imports → Import a file**.

For a project, choose **Settings → Imports → Open WebUI**, add the JSON and choose **Preview projects**. On Android tap **Preview Open WebUI project…**. Spindle groups chats by folder ID within each export. If a folder name is missing, review the chat titles and edit the suggested project name. Chats without IDs for their folders stay individually selectable. You can split folders into individual chats or select multiple groups for one project. For separate projects, import one group at a time. Choose a new folder or explicitly merge with an existing project. These transfers work offline without Python.

To send project chats back, choose **Export project → Open WebUI JSON**, then import the JSON from Open WebUI’s Data Controls. Spindle writes the [Open WebUI message tree format](https://docs.openwebui.com/features/chat/chat-export-format/) and includes the project name for Spindle previews. The file is limited to 64 MiB. [Open WebUI’s chat importer](https://docs.openwebui.com/features/chat/files-import-export/) does not create folders. Move the chats into the destination folder there. Folder instructions, knowledge files and attachments need separate handling. Use the desktop Spindle ZIP to move a native project with optional files.

Open WebUI exports chats and notes separately. In **Notes**, open a note and choose **⋯ → Download → Plain text (.md)**. In Spindle, choose **Import a file** and select the Markdown file. Repeat for each note. Spindle also reads a notes JSON file containing single or multi-page Markdown notes. Notes go into Spindle's own notebook, even if you have an Obsidian vault open. Matching notes are skipped. If a title conflicts with different text, the importer gives the incoming note a suffix.

Chats keep visible text, archive and pin flags, and available reply model and time information. Spindle condenses long or multiline titles into one line of up to 96 characters. The message text stays intact. Alternate generations, hidden instructions, executable calls and attached files are excluded. If the active branch is ambiguous or broken, check the skipped count. Re-importing a chat with the same source ID keeps the existing Spindle copy. Normal sync rules apply to imported chats.

## Export and reset this device

You can export at any time without starting a reset. Save your drafts first. Open **Settings → Data and devices → Export and reset**, choose what to include and select **Export**.

| Option | What you get |
| --- | --- |
| Chats and notes | JSON with conversation text from every local workspace and all saved Spindle notes |
| Chats only | JSON with conversation text from every local workspace |
| Notes only | JSON with saved Spindle notes, excluding external vaults |
| Markdown ZIP | One Markdown file per saved Spindle note under `notes/`, usable in other editors |

For one note, use **Export Markdown** in the editor. For a single thread, use **Export conversation** from its menu. On desktop, **Projects → Export project** can include files with the project's chats. A Bobbin's **Export** tab saves a shareable template.

On Windows choose a new filename outside the app data folder. Linux and Android use Downloads. Keep the **unencrypted** files private. Credentials, settings, work queues, tool logs, attached files and project files are excluded from the bulk exports. Private text in a conversation or note stays in the copy.

To restore text, use **Settings → Imports → Import a file** for each file. Restored chats appear in the current workspace. Notes are imported by title into the notebook root. Large JSON exports split into numbered files up to 64 MiB each. A single conversation over that size needs a separate export. For more than 10,000 notes or 64 MiB of Markdown, use **Notes only**.

**Reset is separate and optional.** Check the counts and open your saved copy before continuing. Close other Spindle instances and finish active work. Choose **Review factory reset…** only if you intend to clear **every Spindle workspace on this device**. Type **RESET** and confirm. Desktop Spindle restarts. Reopen the Android app after it closes.

This removes local sessions, preferences, project listings, saved connections, pairings, notes, Bobbins, internal work copies and history. Unsaved drafts and queued work are lost. It leaves project folders, external vaults, separately installed tools, other devices and the shared sync pool alone. Rejoining sync can bring data back. Separately authenticated applications and operating system permissions are managed outside Spindle.

## Threads and generated files

### Local conversation storage and backups

When a conversation grows beyond 64 rows, the next successful save upgrades that workspace to paged storage. This includes tool calls and their results. The newest page opens first. Scrolling, using a jump marker or asking for older context can load more pages. Full-text search, export and sync can read a whole conversation.

**Back up the whole workspace state directory with Spindle closed.** Keep the encrypted `session.json` and its matching `history-*.pages` journal together. Restoring only one file, mixing backups or using an older build cannot reopen the upgraded workspace. Keep a pre-upgrade backup if you need to return to an older build. The same local account or session passphrase is still required.

An interrupted save leaves the last committed index in use. Obsolete records can remain encrypted in the journal until cleanup. If Spindle reports a damaged page, close it and restore a complete matching backup. The [storage report](paged-storage-performance.md) describes how this works and what was measured.

One message can carry up to eight text attachments totaling 16 MiB, including pasted text and extracted document text, plus up to four images of 6 MiB each. Long files may be excerpted to fit the model's context. For an image edit with `/image`, attach only the image to edit.

For image questions, choose a vision model marked with the eye icon. Image requests can fall back only to another vision model on the same provider. Spindle omits earlier images from model context when the model lacks vision or the provider changes or is unknown. Reattach the images in a new message to share them with a different provider.

Image attachments show thumbnails in the composer, while a reply is running, and in the saved chat. Spindle previews PNG, JPEG, GIF, and WebP attachments. Animated images use their first frame for the preview.

Successful local Windows and Linux builds in project chats save a tested copy to `artifacts/builds` in the selected project. To copy an earlier build, expand **Build outputs** and choose **Save to project**. The sandbox refreshes clean project files before new work and native builds, leaving unapplied sandbox edits in place.

Use **Search chats** in the sidebar or press Ctrl+Shift+F to find a title, message or original import ID across native, imported and archived chats. The first search builds an index in memory on this device. It skips tool output. Choose a project or source to narrow the results. **Run on** appears when chats have different execution destinations. A **Since** date (YYYY-MM-DD) includes only messages with recorded dates. Select a message to jump to it in the conversation. Choose **Rebuild index** to start a fresh scan.

Spindle shortens repeated or oversized older tool results in the context it sends to a model. Your transcript retains the originals. Open the **Context** side tab and expand **shorter tool results** to see why an entry was shortened, the estimated tokens omitted and the full output. **Automations → Runs** shows the billing route and any cached input tokens the provider reported.

When you edit and resend a message, the new version keeps the files from earlier messages. In a chat without a project, each version can edit its own copy of those files.

**Settings → Troubleshooting** shows the latest model and tool failures on this device, with a jump back to the chat. For eligible public-page failures, the chat offers **Use regular browser** through Browser Link and asks for normal tab access. **Copy troubleshooting report** groups failures by category and tool. The report omits conversation content, URLs, local paths, and model names by default. You can opt in to including model names.

Start a **2-day capture** or **3-day capture** in Troubleshooting and use Spindle normally. It records failures, Browser Link outcomes, and sync decisions while Spindle is running. A capture survives an app restart and stops at the end of its window. It keeps up to 5,000 events and reports any older events omitted at that limit. The report stays available until you replace the capture. Sync entries distinguish branches inside a chat from conflicts preserved as separate chats. A same-title entry counts chats in the same project and notes how many share a history prefix or import identity.

From the workspace folder on desktop, `spindle --troubleshooting-report` reads the saved report while the app is open. For local investigation, add `--local` to include model names and chat numbers. Each device keeps its own capture. On Android, use **Copy troubleshooting report** to bring it to another device.

Sending the first message adds **New chat** to the sidebar immediately. The first completed reply supplies its title. A name you choose while the model is working takes precedence.

New conversations use the last **Chat** or **Cowork** mode you selected. Click a work card to expand its steps and check their results.

Use the pencil beside one of your prompts to edit it. **Send** creates another version with the earlier context. Both versions share one sidebar entry. Use the arrows beside the prompt to switch between them.

Open **Settings → Imports**, or type `/import-chat`. On desktop, **Bring projects into Spindle** previews groups of chats from Codex, Claude Code, Claude, OpenAI, OpenClaw, Hermes and OpenCode. Combine the groups for one project and optionally collect related files into a standard folder. See [Moving development projects into Spindle](harness-import.md) for portable transfers, KeePass provisioning, the household usage guard and project analytics.

For the original local workflow, expand **Scan this computer for Codex and Claude Code chats**. Choose **Conversations** for individual chats or **Projects** to use an existing workspace in place. The latter adds Spindle metadata to that original folder.

### Group the same project across coding apps

For imported Claude Code dynamic projects, open **Projects** and expand **Main conversation** with the arrow beside its title. Select a sub-thread there, use **Threads** above the conversation, or follow a **↳** link beneath the message that started the work. **← Main** returns to the discussion. Open the project on the source computer and sync conversations on both devices to bring the thread grouping and links to Android. Use **Summary** to compare counts. Some message text may only be available on the source computer. **Saved sessions** reveals the individual imports. Pinned chats and chats with new Spindle replies stay visible. [Reading a dynamic project](connected-chats.md#read-a-claude-dynamic-project) explains which messages and links are available.

Connect your local libraries in **Misc → Connected chats**. Open a Spindle project and choose **Link folders…** under **Connected chats**. A single folder link covers every connected app using that directory. You can link multiple checkouts. Select a chat to read it in Connected chats. Links only organize this device. [Linking and branching](connected-chats.md#link-a-project-across-apps) explains what stays separate.

### Rebuild context with the selected model

After changing models, type `/summary` in a Spindle chat or use **Conversation settings → Context compaction → Rebuild with model**. For a read-only connected chat, branch into Spindle first. This sends the full saved text, including earlier messages and text from tool results, to the selected model. It uses model quota and can take multiple calls. It excludes separate files, images and hidden reasoning. Choose a model you trust with the entire transcript.

Spindle starts at the first message, carries a working summary through successive parts, then replaces the compaction summary. **View summary** shows what the next turn can use. No extra turn is inserted. Cancellation, errors or a changed conversation leave the previous summary in place. If interrupted by a restart, run the command again. For local compaction without model usage, use `/compact`.

### Hand off work to another app

On desktop, choose **Hand off…** in the active conversation's **Context compaction** settings or open a local chat in **Connected chats** and choose **Hand off…**. Pick an existing destination with **Connected send** enabled. Check the outgoing text, enter the next task and send it. After a verified handoff Spindle remembers what each side has received on this device. See [Hand off work to another app](connected-chats.md#hand-off-work-to-another-app) for limits and privacy.

### Keep working in the original session

1. In **Connected chats → Local libraries**, enable **Claude Code** or **Codex** on the source computer. Choose a project and a conversation. Finish the current turn and close other writers to the same session before resuming.
2. Expand **Resume in terminal**. For a fresh conversation use **Start a native session** from the project list. Leave **Allow delegation** empty to just follow the session, or choose the Ollama models you want the parent to consult. Select **Open Claude Code** or **Open Codex CLI**. The terminal uses its own permissions and sign-in. Check its account and billing source before submitting.
3. Write the prompt in the terminal. Ask the parent to use `spindle_delegate` for one independent assignment per selected model. Each receives only its task. An Ollama Cloud model receives the task off device. Workers cannot read your files, run commands or approve actions. The parent retains its usual tools.
4. In Spindle use **View activity** for delegated assignments and replies. Claude also streams its public text and reports native subagents. Use **View history** for saved messages, including **Delegated work** on supported local transcripts. Use **Copy quote for parent** to prepare a follow-up. This is a plain-text clipboard copy. Paste and send it in the native session.

To send directly from Spindle into an existing local Codex thread, enable **Connected send · Experimental → Codex** under **Local libraries**. This uses a separate, restricted native continuation. It does not attach to a running terminal or inherit its worker grants. **Branch in Spindle** creates an independent chat. Remote copies stay read-only. These controls work with sessions saved by the native coding tools. They do not import personal ChatGPT web conversations.

Choose **Open in Codex desktop** to [return to the same local chat](https://learn.chatgpt.com/docs/app/commands) without submitting a message. This shortcut opens the registered desktop app. It does not transfer the terminal's session-specific MCP grants.

When a Codex branch references an earlier local thread, **View history** shows the original messages up to the fork point. **Delegated work** groups saved worker replies by original thread and branch. Sharing the branch sends only the branch's own messages. The original messages and worker details stay local. If Spindle cannot read the original thread, it marks the gap and still shows the branch's available messages.

See [session commands and limits](cli-and-mcp.md#native-sessions-and-scoped-delegation) and the [Claude integration review](claude-integration-review.md).

**Import a file** accepts session JSONL files and the ZIP or `conversations.json` from a Claude account export. Spindle copies the visible prompts and replies, recognizes sessions it has already imported, and leaves Imports open for your next selection. Use **Improve existing imported titles** to update older generic titles from their prompts.

In long chats, **Scroll to latest** returns to the newest message. When an expanded tool run’s heading scrolls out of view, use **Collapse steps** to close the run from where you are.

Choose **Export conversation…** in the chat's **…** menu or Conversation settings to save a plaintext JSON archive. It includes the selected chat and its saved branches, recorded tool calls and results, approvals, successful and failed steps, model changes, compaction notes, and available timestamps. Request, reply, and action times are UTC Unix seconds. Sync record times are Unix milliseconds. Older records without a saved time leave that field out. Review the export before sharing because it contains the saved conversation and tool data.

Permission summaries appear in the chat even when work steps are folded. Expand a summary to see decisions, timestamps, request numbers, and approval scopes. Sandbox setup entries show which tool triggered setup and the prerequisite it needed. The archive includes these entries with their replies, so they follow synced conversations and remain available after older workspace action-log entries roll off.

Generated PNG and JPEG files preview in the conversation. For several images, select a thumbnail to change the main preview. Paste a URL or write a Markdown link to add a clickable link to a message.

In **Settings → Models → Image generation**, refresh ComfyUI to discover checkpoints and separate diffusion models. The built-in workflows cover SDXL and supported FLUX models. Use **Add workflow** to register a ComfyUI API graph for other nodes. Give it a name and optionally set defaults for named inputs such as `{{steps}}`. The model can use `image_models` to list available choices, then select the model, workflow, and options when it calls `image`.

For direct requests, use `/image --aspect 16:9 --count 2 your prompt`. Set `--size 1280x720` for pixel dimensions, `--transparent` for an alpha PNG, or `--workflow "Workflow name"` to use a registered graph. Built-in alpha output uses a background-removal model installed on ComfyUI. Custom workflows can produce their own alpha output.

Hover over a thread for **…**, right-click the title, or long-press it on touchscreens. You can rename, pin, mark unread, move to a project, branch, read, copy, archive, or delete a conversation. **Conversation settings** opens a panel for its title, next model, section, project, and compaction. **Back** or **Close** returns you to what you were viewing. **Branch** starts an independent conversation with the same history. Archived threads are available through **Archive** in the sidebar. Moving a chat changes where its new files are saved. Files already generated stay where they are.

The source badge and remote computer icon stay visible after the title when applicable. The badge shows the source logo or a single initial on a colored background. Hover over it for the full source name. A single marker on the left shows a pulsing brain for a response, a spinner for work in progress, a shield for an approval, or a dot for unread messages.

Open a conversation or choose **Mark as read** to clear its unread dot on your other Spindle devices at the next sync. This works with device sync and passphrase-paired project folders. Each device needs a version that supports synced read status and must sync that conversation. If you read offline, any newer reply you haven't seen stays unread. **Mark as unread** sets a reminder on this device only. Sharing an individual conversation or project with someone outside your sync group keeps read status separate.

**Settings → Imports → Mark imported conversations as read** is on by default for this device. Turn it off to flag new imports as unread. Use **Mark … previous imports as read** to clear earlier imports, including their synced copies. New replies still appear as unread until you read them.

**Delete conversation** asks for confirmation and removes the thread and its queued work and schedules. Removal defaults to this device. See [Where a chat is deleted](#where-a-chat-is-deleted) to remove synced copies too. Earlier encrypted revision files, independent branches, generated files and backups have their own retention. Re-export the phone companion from Projects to use the updated thread list.

The composer shows the latest reported context usage, the active model’s context window when available, and generation speed. Streaming speed uses a visible-text estimate. Final speed uses provider timing when available or reported output tokens divided by elapsed request time. The model answering a new chat supplies its title in the same response. For models that omit a title, Spindle uses the first line of the prompt. Each thread remembers the selected model, and individual responses retain their actual answering model.

Spindle checks the selected model's published output and context limits when available. Ollama and Claude requests start with up to 16,384 output tokens, with room reserved for the prompt in a known shared context. Ollama Cloud uses the hosted context window. Other providers can manage their own output budget. When a model reaches its output limit, Spindle saves the partial reply in the encrypted local queue and requests the missing text. Every continuation passes the same usage and fallback checks. Generated files are saved after the reply finishes. Repeated cutoffs can still pause a long task, and **Resume** continues from the saved text.

Your prompts appear on the right and model replies on the left. For file deliverables, ask for a file such as “Create a Snake game in snake.html”, or name a format (“as a .csv”). Spindle saves the output in the project's **artifacts** folder or the thread's scratch folder in Windows Temp. Each file appears as a card where the reply placed it, with its name, type and size, a primary **Open** (or **Preview** for HTML), and **More** for View source, Edit, Download, Show in folder, Copy path and Save a copy. A file name mentioned in the reply is a link that opens it. Markdown, spreadsheets, Word, RTF and PDF open in the Viewer. HTML opens in the built-in **Browser** tab and uses the isolated preview renderer. Code blocks that stay in the message have Copy and Save file. **/preview <file>** opens a workspace file in the same panel.

On Windows, Spindle sends a system notification when a reply finishes and its window is out of focus, or when another conversation needs a permission decision. **Needs attention** in the sidebar lists waiting conversations. Select **Review in conversation** to open the chat at its approval prompts. **Settings → Appearance → Windows notifications** has separate switches for replies and approvals. Turn off **Show reply text and chat names in notifications** for private alerts on the lock screen and in Notification Center.

### Revising work in progress

Use the square **Stop** button beside **Send** to stop a reply or model tool running in this chat. Your draft stays in the composer.

Spindle reads text files in pages sized for the model's context window. It can search a file first and read only the relevant lines, or follow the next page cursor for a sequential read. Automatic compaction waits until the next user request while a tool sequence is in progress.

Attached source and file reads from the current task share up to 25% of the selected model’s context window. Small files can fit in full and leave unused space for larger files. A model can use `"context":"keep"` to prioritize an exact range and `"context":"release"` to drop it from subsequent steps. Omitting the starting line releases the whole file for this task. Edits retire older excerpts and the chat export preserves the original tool results.

Spindle suggests a source file size based on the effective context window, including the model’s configured limit. It estimates the size of two files that could share the working file budget. A model set to 16,384 tokens gets a suggestion of about 6 KiB per file. A model set to 500,000 tokens gets about 183 KiB. Models can still create larger files or honor a requested single-file deliverable.

In **Conversation settings → Source file size**, use the project default, choose **Automatic**, follow the active model, or keep the current suggested size. Automatic stays compatible with a smaller model used in the chat. After 12 completed requests in a row on the larger model, Spindle offers to raise the recommendation. Tool steps count as part of their original request. A conversation setting can override its project default.

Open **Panel → Context** while a task runs to inspect the latest request for that chat. Select **File excerpts only** to see included file ranges and revisions. Expand a row to read the text Spindle passed to the provider. Image entries show attachment counts. Spindle displays a warning when a low compaction threshold and the task’s file context leave little room for chat history. The inspector keeps recent requests in memory for the current session.

When a model replaces an existing text file in its working copy, Spindle can generate a diff, save the previous version in file history and apply the edit automatically. If the file changes before the write, the edit stops. Clearing a file or replacing binary content still requires confirmation. To ask for each replacement, choose **Settings → Trust and approvals → Custom** and leave project writes set to manual.

Switch between **Chat** and **Cowork** in the sidebar. The sync indicator sits beside Settings. Open **Panel → Plan** to edit the current conversation's checklist. Choose **Revise plan…** to describe a change while the model is working. Check **Replace the current objective** when the deliverable itself has changed. For example, `/goal replace Build and test a Windows Rust executable` replaces an HTML goal. Use `/plan revise Include an empty-input test` to keep the objective and amend the plan. Steering an active plan also carries your correction into subsequent tool turns.

### Find the right project conversation

In Chat or Cowork, try “Which lighting plan did we agree on?” If two threads fit, the model can ask whether you meant this chat, **Harbor lighting** or **Festival lights**. Your answer stays in the current chat. Looking up a conversation never posts to it or moves your work.

**Settings → Models → Trust → Read other chats in this project** controls both automatic excerpts and the model’s lookup tool. High and Full control start with access. Medium and below have no access. Older customized levels keep this off until enabled. A helper needs permission from both its own level and its caller’s. Project trust limits and the model actually answering, including a fallback, apply at lookup time.

For a single request, start with “Use only this chat.” This disables automatic excerpts and lookup for the task while keeping your usual file permissions. The `@files-only` prefix also blocks conversation lookup.

Spindle uses conversations already on this device in the same project, including synced copies. Automatic recall can include up to three matches. A model can search, list recent chats, or inspect up to five messages around a result. Asking about previous work can include archived chats. Bobbin runs, tool calls, tool results and failed replies are excluded. Quoted text goes to the model provider. Project Memory is separate. Turning off lookup leaves existing replies and any context you attach yourself in the current chat.

For a Bobbin, select a project and enable **Look up chats in this project** in its settings. This is off by default and separate from file access. A Bobbin asks for excerpts only when needed. A task that uses lookup stays on its home device and cannot write to the synced notebook. Other devices can still see its status.

## Providers and settings

Use **Settings → Model providers → Add provider** to test and save a PolyStrata, LM Studio, OpenAI, OpenRouter, Anthropic, or custom Chat Completions connection. Enter the provider's API base URL, including its API version path, and supply a key if required. Spindle fetches the model list. Windows Credential Manager stores keys. Selecting a hosted model sends its request context to that provider. Accounts and billing are managed with the provider.

For **PolyStrata**, start the server, select its provider preset, and choose **Test & connect**. The default is `http://127.0.0.1:8080/v1`. On another device, enter the host computer’s address and the port PolyStrata listens on. Leave the API key blank unless the server requires one. The composer lists the chat models the server advertises. To offer several installed models, enable `switch_on_request` in PolyStrata and refresh the provider in Spindle. [PolyStrata server settings](https://github.com/simplexai-labs/PolyStrata/blob/main/docs/DETAILS.md#using-it)

Model servers accept HTTP and HTTPS addresses. Spindle warns when a remote HTTP connection carries prompts, replies, and any API key in plain text. Use HTTPS when the server supports it.

Add multiple connections of the same type. Each connection has its own address, catalog and optional key. Leave the display name empty to use the suggested name, such as **Ollama-2**, or enter your own.

Click the model control beside the message box or press **Ctrl+K**. Search by model or provider, star favorites, and select a result. Icons beside each model show what it accepts beyond text: an eye for images and sound waves for audio. A brain marks models that can reason. Spindle reads these from Ollama's reported capabilities and provider catalogs, and otherwise from known model families. They describe the model; Spindle does not yet send images or audio.

### Find a setting

On wide screens, the directory stays beside the selected section. On a phone, choose a section and use the back arrow to return to the list. Search by name or topic. For example, try `dictation`, `reserve`, `approval` or `reorder`. Press Enter to open the first result.

- **Preferences** includes Conversations, Appearance, Web region and Updates. Change message size and send shortcuts in Conversations. Theme, accent color, startup and notification controls are in Appearance.
- **AI and models** includes Model providers, Models, Household usage, Memory, Run limits and Review council. Context compaction is in Run limits.
- **Tools and access** includes Trust and approvals, Sandbox, Computer use, Skills, Plugins and Connectors.
- **Data and devices** includes Sync, Imports and Troubleshooting.

Spindle checks GitHub for compatible updates shortly after startup and every six hours. When an update is available, select **Update** just above **Settings** in the sidebar. The compact sidebar shows a download arrow. Spindle downloads and verifies the release only after you click.

On Windows and Linux, Spindle saves the workspace and restarts automatically. If you have drafts, unsaved edits or running work, Spindle keeps the download ready. Finish your work and choose **Restart now**. On Android, confirm the installation in the system installer. Android may ask you to allow installs from Spindle the first time.

Under **Settings → Preferences → Updates**, you can turn off automatic checks on this device, check manually, read release notes or download an update for later.

The sidebar, welcome screen and window icons follow the workspace accent. The Windows executable uses the default blue ribbon. [View all eight icons](../assets/accents/palette.png)

### Portable setup checklist

Open a project's page or a Bobbin's **Settings** and expand **Setup checklist**. Select required tools. Project changes save as you select them. Save the Bobbin after editing its list. Run **Check this computer** on each device. Select **Setup** for an official installation or setup page. If Python is missing on a supported system, Spindle also offers its built-in Python installer.

Local detection covers Python, Git, Rust, KeePassXC and the two CLI helpers. **Review connection** means to check the configured Ollama, LM Studio or ComfyUI service. Detection never signs in or tests the service. A missing item is guidance for the owner. It does not install anything or change permissions automatically.

Project sync and project ZIP files carry the checklist. A Bobbin template also carries its checklist. Copies with the same checklist ID in one sync pool can share later changes to the list. Duplicating a Bobbin gives it an independent list. Each device keeps its own connection details, credentials, setup results, approval grants and execution routes.

### Sending in a shared chat

In a shared chat, look at the bottom right of **Send**. The whole button still sends your message. Hover over it for details.

| Mark | What it means |
| --- | --- |
| Green check | Spindle completed a recent sync with all active connections and knows of no gaps. |
| Hollow circle | Spindle can't confirm the latest history. A device may be offline or a check may still be running. |
| Amber exclamation mark | Messages are missing, a separate branch has messages outside the model's history, or Spindle needs your decision. |

Local chats keep the plain arrow. The check describes the last sync. A device can still have changes it hasn't shared yet.

With **Settings → Sync → Sync defaults → Sync before sending** enabled, Spindle waits up to 750 milliseconds for newer history. If the check takes longer, a device is offline, or some messages haven't arrived, Spindle sends using local history and keeps syncing. If the check finds a conflicting edit before sending, Spindle asks you to review it.

When two devices continue the same chat independently, Spindle shows timestamped exchanges inline with a **Separate branch** label, device name and time. To include those messages in future requests, open **Overview**, expand **Manage branches** if it appears and select **Merge**. Sync never reruns an earlier answer.

Enable **Ask before sending if sync is unavailable** to wait up to three seconds and choose whether to retry or use local history when the check is inconclusive.

### Delegating work across devices

1. On the **executor**, open **Settings → Sync → Devices** and choose **Manage** beside the Bobbin's home device. Enable **Allow host jobs from this device**. Under **Bobbin capabilities**, share a connected Gmail or Outlook account for reading or for drafting and sending. You can also share the configured image service. The connector's own permissions still apply.
2. On the **home device**, open the Bobbin's **Settings → Delegation and failover**. Add an executor for each capability. To include this computer, make it available locally and add it to the list too. Use **Move up** to set the order and save the Bobbin. A connection number identifies the exact grant on that device. Changing it requires selecting the new grant.
3. Start an assignment and check the approval for the home device, executor, connection and input. **All members of the sync pool can read remote requests and results.** Use a pool whose members may see that material. The model receives the result. Credentials stay on the executor.
4. Open **Work queue → Remote jobs** to review results. Remote mail drafts and sends also need approval there on the executor. For images, Spindle sends a text prompt, uses the executor's defaults and offers **Save output** for a returned PNG up to 7 MiB.

The first available approved route wins. Spindle skips paused devices, reports older than five minutes, full remote queues and changed connections. A failed executor temporarily stops offering that capability. If every choice is unavailable, the step fails with an explanation. A request awaiting approval does not silently move to another account.

Run `spindle sync check` to verify that a peer answers. Run `spindle sync image-routes` to see its last advertised image connection, queue and report age. A peer can advertise a configured address even when its render service is down. After a disconnect a fresh report can still appear available for up to five minutes. The [live test guide](bobbin-lan-testing.md) explains how to check the two stages separately.

After submission, the original job ID follows the operation. Stopping a run can prevent a queued job from starting once the cancellation reaches the executor. It cannot undo work already started. For **Check outcome** or an expired request, verify the original operation on the executor first, including Drafts, Sent or the image queue. Mark the outcome checked only after you know what happened. This permits a new request without resending the old one.

### Optional tools and downloads

On desktop, open **Settings → Model providers → Chat models → Optional tools and downloads**. Choose **Check this computer** to look for Python for imports, the KeePassXC CLI, Git, stable Rust, Codex CLI and Claude Code. Check again after installation. Detection means that Spindle found a local program. Sign-in, service health and billing are separate.

* **Project imports** offer to set up Spindle’s Python when the reader is missing on x64 Windows or Linux. A Spindle transfer opens without Python. See [moving projects](harness-import.md).
* **KeePassXC** links to the official download during setup and unlock. Install in the default location. Leave desktop startup off. The broker only needs the CLI.
* **Local and remote servers** have setup links for Ollama, LM Studio and ComfyUI. If you already have a server, configure its address under Chat or Image.
* **Development tools** include links for Git, Rust and the two optional CLI helpers. Check the account each helper uses. Find Python and C/C++ setup under **Settings → Sandbox** and voice downloads under **Model providers → Voice**.

The [latest long-thread measurements](segmented-history-performance.md) compare appending and scrolling across three desktop builds and show how long encrypted saves take. The [review of ten AI harnesses](harness-improvements.md) covers proposed improvements.

### Choosing which models appear

**Settings → Models** lists every connected model with a search box and a provider filter. Clear a model's checkbox to hide it from the picker. **Show all listed** and **Hide all listed** act on the current search and filter, so you can hide a provider's whole catalog and keep a few. Hidden models stay connected, and work already using them continues.

Click the model name or press **Ctrl+K** to search and choose a model above the composer.

### Check usage without leaving a chat

Choose the **Usage** ring beside the composer, **+ → Usage** on a narrow screen, or type `/usage`. The summary shows the current provider’s last seven days on this device, including this chat’s share when available. **Misc → Usage** shows activity across providers in the sidebar. Switch between **Projects** and **Chats** to compare the largest contributors.

Choose **Details** for a searchable list of conversations. Filter by time, device, provider, project or model. Select a row for exact token counts, model breakdowns, a chart over time and **Open chat**. **Cost** distinguishes reported charges from estimates. **Saved chats** includes older and archived conversations and lists imported usage separately.

**Limits** shows account readings and reset times. A chat’s percentage is its share of recorded usage in the selected period. Providers report subscription limits at the account level, so Spindle can’t assign that percentage to individual chats.

### Thinking

For models that can reason, click the brain button beside the model picker to choose a thinking level. Spindle shows the levels the model reports or offers Off, Low, Medium and High. **Auto** uses the model's default. The level applies to that model in every chat.

### Advanced model settings

Each row in **Settings → Models** has an **Advanced…** button. It sets compaction, thinking, temperature and, for local Ollama models, the context window for that one model. These change how the model behaves everywhere and are meant to be sought out deliberately. **Reset to defaults** clears the model settings and leaves the workspace’s Enhancements switch unchanged. A model with custom settings is tagged in the list.

### Model connections

The picker groups **Ollama** and **Ollama Cloud** separately. Both use the local server on port 11434. Cloud tags and remote aliases use the account already signed in to Ollama. **Maya** uses its OpenAI-compatible model catalog. Its preset points to `http://127.0.0.1:18081/v1`. Refresh that provider after switching Maya profiles.

In **Settings › Model providers › Find local AI servers**, leave the host blank to check this computer or enter the name or IP of a LAN host. Spindle checks standard API ports for Ollama, LM Studio, Maya, ComfyUI, Stable Diffusion WebUI, and OpenAI-compatible services such as llama.cpp, LocalAI and vLLM. Choose **Connect** for a model server or **Use for images** for an image server. Use **Add provider** for other ports or API credentials. From a terminal, `spindle --discover [HOST]` lists available servers.

In **Settings → Model providers → Add provider**, choose **OpenAI · Sign in with ChatGPT** on Windows or Android for eligible ChatGPT plan models. The alphabetical provider list and connection form open in Settings, with **Back** to return. Spindle opens the system browser, uses PKCE, validates the signed identity token, and stores renewable credentials using Windows account protection or Android Keystore. **OpenAI API** connects to the Responses API with an API key. [OpenAI sign-in and plan usage](https://developers.openai.com/siwc/token-sharing-open-source)

To follow a Claude subscription conversation, enable **Connected chats → Local libraries → Claude Code** on its original computer. Work in the official Claude Code application and read the saved conversation in Spindle. Keep **Connected send · Experimental** and the Claude Code helper off for this workflow. See [Using Claude subscriptions with Spindle](claude-integration-review.md).

**Claude · Console OAuth** and **Claude · Anthropic API** use separate Console billing. On Windows or Linux, choose **Claude · Console OAuth**, select the official Anthropic `ant` executable, and choose **Continue with Claude Console**. The CLI manages its own local login profile, and API usage is billed to the Console workspace you authorize. **Claude · Anthropic API** accepts a Console API key on Windows and Android. See [Claude Console CLI authentication](https://platform.claude.com/docs/en/cli-sdks-libraries/cli/authentication).

## Schedules, fallback and usage

Open **Automations → Runs** or type `/runs` in the desktop composer to review chats, scheduled tasks and Bobbins. Check the model, device, usage and retry time when available. Expand **Timeline** for saved steps and permission decisions, or **Recent activity** for schedule and usage events. A scheduled run stays open through tool calls, approvals and questions. Choose **Open chat** to review an action or answer a question.

Check **Automations → Health** for queue delays, pending decisions, the next scheduled start, model availability and sync status. It also summarizes recorded slow operations and failures over the last 24 hours. This view uses activity on this device. Refresh a stale model list in **Settings → Model providers**.

Under **Automations → Model fallback**, enable **Also use fallbacks when the provider disconnects or times out** to try the next eligible model on a connection failure. This is off by default. Each queued request uses its approved fallback list and skips models that already disconnected on that request. If a goal stops after planning, choose a model in the composer and select **Continue goal** on the failure message to use the saved plan. The equivalent commands are `/fallback disconnects on` and `/goal continue`.

Use **Automations → Usage limits** to view Ollama Cloud’s seven-day account requests, included and purchased balances when supplied, and quota windows with reset times. Spindle queries the signed-in local Ollama service on startup, every five minutes, and on refresh. The hold percentage applies to cloud windows across devices. OpenAI and Anthropic connections show limits returned in response headers and model-level token counts for work sent through this workspace. [Ollama API specification](https://github.com/ollama/ollama/blob/main/docs/openapi.yaml)

Open the destination chat, then **Automations → Schedules**. Enter the task, model, first local run time and optional repeat interval. Select **Schedule in this chat**. An overdue repeat runs once and advances to its next interval. It waits for the chat to be available and saves its answer there.

Use **Defer current task until this time** or `/defer YYYY-MM-DD HH:MM` to resume later with the prompt and steering intact. Later requests in that chat wait their turn. Eligible schedules in other chats can still run.

For a recurring skill, enter `/skill-name assignment` as the prompt. Spindle captures the skill definition and holds the run for review if the skill changes.

**Run due tasks while Spindle is closed** registers a per-user Windows Task Scheduler entry for this workspace. Windows checks once a minute while the user is signed in and the computer is awake. The desktop handles due work while it holds the workspace session lock. Each collaborator configures their own schedules.

After a restart, Spindle can continue a scheduled run from a saved tool result. It does not automatically repeat an interrupted action. Check the chat and affected files before retrying. For held work, choose **Resume** when offered in **Runs**, or open the chat and use `/resume`.

In **Model fallback**, add models in the order in which they may receive your prompt and chat history. New tasks and schedules capture that order. Explicitly selected reviewers and workers keep their models. Fallbacks for attached files stay with the approved provider.

In **Automations → Usage limits → Budget scope**, choose a signed-in ChatGPT account, provider or model. An account budget counts requests across connections to the same account in this workspace. Enter the five-hour or weekly allowance, current use, threshold percentage and next reset. Choose **Try fallback** or **Pause until reset** for each budget.

### Resuming a chat after a usage limit

**Automations → Usage limits → Auto-resume** is on by default. When no approved fallback can run, the original request stays in its chat with its saved progress. Other chats can continue.

- **Resumes** shows the provider’s reset time or the end of a configured budget window in local time. If both a short window and a weekly window are exhausted on the same model, Spindle waits for both to reset.
- **Next check** means the provider gave no usable reset time. Choose **15, 30, 60 or 180 minutes** or **1 to 7 days**. The default is **30 minutes**. Spindle retries the waiting request, which can use your allowance. If the provider still reports a limit, Spindle waits again and uses any newly reported reset.
- **Resume now** checks the waiting chat early. Known deadlines, request budgets, run limits and household reserves still apply. **Cancel** stops the waiting task. Turn off auto-resume to keep usage-limited chats paused for manual review.

The wait is saved on the device running the conversation. If Spindle is closed or the device is asleep when the timer expires, the chat can resume the next time Spindle runs. On Android, reopen the app if it was suspended.

### Saving ChatGPT usage for the household

Open **Settings → Household usage** in the workspace where you do development. Choose the protection you need.

* **Block ChatGPT sign-in and the Codex CLI in this workspace** keeps development work on other routes. Launching with `--development` enables this block. It takes priority over the reserve.
* **Keep a ChatGPT plan reserve** starts at 20% when enabled. Adjust the percentage as needed. Spindle checks the lowest remaining percentage across reported plan windows before starting a request. It stops at or below the reserve and also stops if it cannot get a fresh usage report. Choose a local model or a separately billed API if that happens. The Codex CLI stays blocked while the reserve is enabled.

These settings apply to this workspace on this device. A request already sent can cross the threshold. Set protection separately on other computers that run work.

Spindle counts dispatches made in this workspace. It displays token counts returned by providers and acts on supported quota headers and HTTP 429 responses. Other apps can consume the same account allowance. Ollama Cloud may return token counts without reporting a remaining account percentage or reset.

## Document reader

Use **Library → 3D models** to browse mixed game assets and 3D prints. You can also ask a model to present a saved file or folder in its reply. Select **View 3D** and use the arrows to step through that set. See [3D viewer](review-files.md#3d-viewer) for supported formats and limitations.

In **Panel → Files** or **Library**, click a file and use the arrow buttons to step through others of its type. Turn on **Subfolders** to include nested folders. Drag the divider to give the preview more space or choose **Expand**. See [Reviewing a folder](review-files.md) for game assets, log highlighting, filters and keyboard controls.

Select an excerpt directly in the conversation by dragging across messages, then press **Ctrl+C**. On a touch screen, hold a word, drag to the end of the passage, and tap **Copy selection**. Hold near the top or bottom edge to keep scrolling.

Press **Ctrl+B** to collapse or expand the sidebar. Open **Reader**, press **Ctrl+O**, or drop a document into the window. Drag the reader's left edge to resize it. The reader supports Markdown (rendered, with tables), Word DOC/DOCX, RTF, CSV/TSV, Excel XLS/XLSX/XLSM/XLSB, PDF, HTML and plain text. Workbooks are organized by sheet and row range. PDFs offer page images and extracted text where available. HTML offers extracted text and an interactive preview. Legacy DOC uses `antiword` and PDF text uses `pdftotext` when installed. Windows renders PDF page images directly.

Opening a document previews it locally. **Excerpt to chat** attaches up to 6,000 UTF-8 bytes of a workspace file to the next request after you approve it. The reader accepts files up to 32 MiB and bounds extracted content for the desktop preview.

**Edit** opens Markdown, text, CSV/TSV, Word, Excel (XLSX) and RTF files for editing in the side panel. Markdown has Edit and Preview tabs, a formatting toolbar and word and line counts. Spreadsheets open as a grid with sheet tabs. Right-click a row number or column letter to insert or delete rows and columns. **Save** writes over the original and refuses if the file changed on disk since you opened it. **Save as** always writes a new file. Spindle's Word and Excel writer keeps text and cell values only, so saving over a .docx or .xlsx first warns that fonts, styles, formulas, charts and images will be lost. RTF, XLS, XLSM, XLSB and DOC save only as a new file.

### Recover a conversation and tracked files

Open the recovery control in the message toolbar, choose **+ → Recover chat or files** in a narrow chat, or choose **Undo edits** on a project change. Choose **Earlier** or **Later** to select the user request immediately following the point you want to recover.

| Selection | What happens after confirmation |
| --- | --- |
| Conversation only | Opens a new branch ending before the selected request. The original chat remains intact. |
| Tracked files only | Reverses the selected request's checkpointed project changes and all later applied changes in this chat. Updates both the project and its sandbox copy. |
| Both | Restores the files and opens the earlier conversation in a new branch. Other chats still see the shared project files. |

Choose **Preview recovery**. Read the branch summary and proposed file diffs, including any deletions. **Cancel** or Escape leaves the chat and files unchanged. Confirmation rechecks the active branch, checkpoint chain and files. An external edit, a conflicting sandbox copy or a missing snapshot blocks file recovery. You can still choose **Conversation only**. For a single saved file version, use **File history** below.

Recovery covers local project apply checkpoints. Untracked changes, shell activity, sent mail, other external actions and Bobbin run records are outside its scope. It does not rerun prompts or restore permissions.

### File history

The file summary below a reply lists the files it edited or produced. Each row has a primary **Open**, **Preview**, or **Download** button and a **More** menu for actions such as downloading or opening file history. HTML preview opens in Spindle’s Browser tab. Generated images still display inline. The summary shows added and removed lines and offers **View changes** for the recorded diff. Project apply batches offer **Undo** when their previous versions are available on this device.

Choose **History** beside a file in **Panel → Files** or **Library**, or choose **More → File history** on a file card. Select a saved version to compare it with the file on disk. Copy the comparison or save a `.diff` file for UTF-8 text up to 1 MiB. **Restore this version** asks for confirmation and saves the current contents first, so you can switch back.

Spindle saves previous contents when its file tools, document editor, or sandbox apply replace files up to 32 MiB. These snapshots stay encrypted on this device. History starts with changes made after the update. Edits made outside Spindle have their own history.

Ask the model to compare file versions or explain what changed. It can call the read-only `file_history` tool within its working folder and request the applied file's history for a project. For revisions to an existing file, ask it to keep editing the same path.

## Review council

Use `/council` to get independent feedback on the latest response, or `/council <question or material>` to focus the review. An approved attachment can supply the material. The council calls its saved reviewers sequentially, with no execution tools, and returns each model's feedback under its own heading. Use `/council roster` to inspect the panel and **Settings → Review council** to change it. The initial roster prefers local `qwen3.5:9b` and `Maternion/spark-x2.6:4b` when installed.

## Images (ComfyUI)

Spindle tries ComfyUI on this device at port 8188 when the address is blank. For another device, use the host's reachable LAN or VPN address in **Settings › Model providers › Image**, or use `/image server http://model-host.local:8188`. A bare hostname uses port 8188. **Refresh models** lists checkpoints and separate diffusion models and reports any unreadable part of the catalog.

- `/image a red fox in the snow` generates a PNG. Models can also generate pictures with the `image` tool.
- Attach a PNG or JPEG and send `/image edit make the sky violet`, or use `/image edit "red fox.png" -- make the sky violet` with a workspace file or an image created in this chat. The edit saves a separate file.

**Image tasks.** Besides making and editing images, Spindle can remove a background, upscale, extend the canvas (outpaint) and change a painted area (inpaint):

- From a reply's file card: **More › Remove background**, **Upscale 2×**, **Edit with a description…**, **Extend (outpaint)…** or **Inpaint a painted area…**. Inpaint opens a painter: brush over the area to change (with Erase, Undo and Clear), describe what goes there, and choose **Make it**. Everything outside the painted area stays exactly as it was.
- As commands: `/image remove-background fox.png`, `/image upscale fox.png --scale 4`, `/image outpaint fox.png --extend right=256,top=128 -- a wider beach`, `/image inpaint fox.png --mask fox-mask.png -- a red scarf`. With an image attached, leave out the file name. A mask is white where the image should change; a PNG with a see-through area works without one.
- Models use the `image` tool with a `task` (new, edit, remove_background, inpaint, outpaint, upscale), and `image_models` tells them which tasks this server can do.

**Import from ComfyUI…** (Settings › Model providers › Image) lists the workflows saved in ComfyUI's Workflows panel. Pick one, give it a name and task, and point each value at the node field it goes in: the prompt, negative prompt, source image, mask, width, height and seed. Spindle guesses these (the text feeding the sampler's positive input, the empty latent's size, the sampler's seed, the first Load Image); anything left as *Not used* keeps the workflow's own value. You can change the fields later under the workflow's **Fields**. The default model you choose in Spindle replaces the workflow's own checkpoint or diffusion model loader.

**Several images.** `/image 4x a turkey` (or `--count 4`) makes up to four images, shown as a gallery to pick from; **Images per prompt** sets the default. Workflows get the count as their empty latent's batch size, or run once per image with a new seed when they have none. Each made image shows its **Open** and **More** actions in the same card, under the picture.

Each task runs on a workflow you've tagged for it in **Settings › Model providers › Image** (Add workflow › Task), or on Spindle's built-in graph when the server has what it needs: a background-removal model for removing backgrounds, an upscale model (or a plain Lanczos resize), and an SDXL-style checkpoint for inpainting and outpainting, preferring one made for inpainting. Workflows can be used as ComfyUI saves them, without exporting to API format: type `{{prompt}}` into the prompt text, and Spindle puts the source image in the first Load Image node, with the mask in its transparency (Load Image's MASK output). Outpaint workflows can use `{{pad_left}}`, `{{pad_top}}`, `{{pad_right}}` and `{{pad_bottom}}`, and upscale workflows `{{scale}}`.

Both commands have built-in SDXL workflows in ComfyUI. To customize one, use **Workflow › Export (API)** in ComfyUI and set the corresponding workflow path in Spindle. Templates accept `{{prompt}}`, `{{negative}}`, `{{seed}}`, `{{width}}` and `{{height}}`. An edit workflow also needs `{{image}}` as an input value, such as the **Load Image** node's image field. You can also select Stable Diffusion WebUI with its API enabled. That backend uses its currently loaded checkpoint. The selected image server receives prompts and edit source files.

### Full ComfyUI access for models

Capable models can use your ComfyUI server directly with the `comfyui` tool, for anything the `image` tool doesn't cover: 3D meshes, video, audio or a custom pipeline.

- **Look things up (no approval on your configured server):** find installed nodes (`search`), see a node's inputs and outputs (`names`), list model files by folder, or check the server's GPUs and queue.
- **Run a workflow (approved per server):** the model sends a workflow, either inline or as a `.json` file in its working folder. ComfyUI's editor format and its API format both work, so a workflow you saved in ComfyUI can be used as it is. Files from the working folder can be uploaded, and the workflow refers to each one as `{{input:NAME}}`.
- **Before anything is queued,** Spindle checks the workflow against the nodes and model files installed on the server. Missing nodes, missing required inputs, links of the wrong type, and model or file names the server doesn't have all come back to the model as a list to fix.
- **Outputs:** every file the run produces is saved in `comfyui/` in the working folder (or the folder the model names) and shows as a card on the reply. That covers images, video, audio and `.glb`/`.obj` meshes. Nodes that save a file and only return its path, such as Hunyuan3D's export node, are handled too.
- **Waiting:** runs wait up to 20 minutes by default, and up to 3 hours when asked. If ComfyUI stops answering for 2 minutes during a run, Spindle reports that it has probably crashed instead of waiting out the time.

Approving the server for a run also covers `http_request` calls to the same server, and the other way round. From a terminal, `spindle comfyui URL '{"action":"nodes","search":"3d"}'` does the same from the current folder.

## Model privacy

Open **Settings → Trust and approvals → Model privacy** on each device that runs models. These choices apply across trust levels. A permission to search a project does not grant permission to send its chat titles.

- **Default protection.** Before sending model text, Spindle replaces recognized passwords, tokens, private keys and formatted US Social Security numbers. For SSNs, choose **Hide all** to send `<Redacted SSN>`, **Keep last two** to send `###-##-##56` for an example ending in 56, or **Off**. Other categories can still hide an overlapping value.
- **Optional rules.** Enable contact and card details, labeled health data or device identifiers. For your own forms, add field names such as `Case ID, Customer code` and select **Save field names**. These are literal labels. Enter labels alone, never the values. Use **Preview with sample data** to check the current rules.
- **On-device detection.** The optional [PII Nano model](https://huggingface.co/newmean-ai/pii-nano) can recognize personal names and street addresses in prose, plus additional contact and secret spans when those categories are on. Its CPU engine, model and tokenizer are bundled. Detection runs in process and needs no network service, API key or model download at runtime. Spindle checks the latest prompt immediately and batches the older messages. Each message keeps its own context for detection. Other live prompts can be checked during a long scan. Sending waits until the entire outgoing request has passed. The first scan of a long conversation may take several seconds. The reusable scan cache holds only digests, offsets and categories in memory. A failed local scan withholds text.
- **Replies.** Enable **Check replies before displaying or running tools** to filter Spindle model output. **Stream checked lines and longer passages** releases scanned lines and complete sentences in long paragraphs. Incomplete text, fenced code and structured output can wait until the reply ends. Turn streaming off to check the entire reply before displaying it. Spindle stops a recognized sensitive tool call instead of editing its arguments and executing a different command.
- **Titles and MCP.** By default, project recall cites chat numbers. The MCP bridge omits chat titles and project folders, and blocks project listing until you opt in. You can separately disable MCP history, status, resuming chats and file retrieval. This still allows new requests. Update both the MCP bridge and the running Spindle instance.
- **Images.** Text scanning does not read pixels or binary attachments. Enable **Block images** to refuse image-bearing prompts and binary MCP downloads.

Spindle filters the model request copy, including assembled history, quoted project chats, tool results, helper prompts and text handed to connected apps. Inspect the latest request in the chat's context view. The originals remain in local history and follow your existing device sync settings. When you use **Run on**, configure the computer executing the chat too. External apps retain their own history and control their own data collection. Titles already quoted in message bodies, paths or files can still appear in that content.

These checks can miss unlabelled passwords, medical explanations, encoded material or fragments separated across messages. They can also hide valid code. They do not establish HIPAA de-identification. Review sensitive work before sending it. Never paste a real secret in the composer.

See [Model privacy performance](model-privacy-benchmarks.md) for Windows CPU measurements and the benchmark commands.

### Custom privacy rules

Open **Settings → Trust and approvals → Model privacy → Custom privacy rules → Add rule**. Select a match, an action and where to apply it. **Preview** runs on this device against sample text. It includes the draft and active text rules, skips the optional name detector and shows automatic redaction for warnings. Choose **Save and enable** to apply the rule. Each device can have up to 64 rules. Rules contain the text you enter and are saved in settings. Keep passwords and other credentials out of this list.

| Goal | Match | Action | Example sent to the model |
|---|---|---|---|
| Keep a project recognizable under an alias | Word or phrase · `Night Heron` | Substitute · `Project Alpha` | `Review Project Alpha.` |
| Obscure ticket IDs | Regular expression · `\bOPS-[0-9]{5}\b` | Mask | `O********` |
| Hide a disclosure such as “I practice Buddhism.” | Personal beliefs | Redact | `<Redacted religion>.` |
| Remove terms even from general discussions | Religious terms | Redact | `The old <Redacted religion> has a stained-glass window.` |

- Phrases match anywhere, ignoring case. Patterns use Rust regex syntax with case-insensitive matching by default. A mask preserves the initial of each word with three or more characters and reveals lengths. Overlapping matches can be fully redacted.
- The English presets recognize common terms and phrases. **Personal beliefs** leaves general references such as “Buddhist architecture” alone. **Religious terms** targets a broader vocabulary. **Personal health** and **Political affiliation** recognize selected disclosures. These are limited text rules. Check your wording and add phrases or patterns as needed.
- Substitutions use one alias per rule. Choose distinct aliases. For a literal phrase, **Show the original in local replies** displays the configured name in plain text on replies to affected prompts. Expand **Model reply with aliases** to see the saved text. Aliases stay in model history and tool arguments. Changes to a mapping can prevent restoration on earlier replies.
- **Ask before sending** offers redaction, a one-call exception for warning matches, or cancellation. A warning covers the whole assembled input, including past messages. It can recur when history is sent again. Noninteractive paths and filtered replies redact automatically. **Block** stops the matching request or reply.
- Rules can apply everywhere, to the selected project folder, to the current chat, or to the current provider. When Spindle lacks scope information, such as on an external MCP request, it applies every potentially relevant rule. The text filter switches above the list control direction. If reply filtering is enabled, patterns, presets, blocking rules and long or multiline phrases hold the full reply for inspection before display.

### Check an authenticated HTTPS endpoint

1. Open the intended conversation and choose the model. In **Model privacy → One-use HTTPS credential**, enter the exact HTTPS URL without query parameters or credentials.
2. Select **Bearer token**, **Basic auth** or **API key**, enter the credential and select **Arm once**. The credential is available to this chat and model on this device for five minutes. You can revoke it earlier. Arming another replaces it.
3. Give the model only the URL and ask it to check the HTTP status with the one-use credential. Its `http_request` uses GET with the sole header `X-Spindle-Credential` set to `once`. Spindle checks the destination and network approval, replaces that marker with the authentication header at dispatch and consumes the grant even if the network request subsequently fails.

Only the numeric HTTP status goes back. Bodies, response headers, redirects and file output are excluded from these checks. The credential is never saved with the chat or copied from your model provider's sign-in. Shell commands and browser forms cannot use this mechanism.

## Model trust

Each model has a trust level that decides what it may do on this device without asking. Choose a model's level from the **Trust** menu on its row in **Settings › Models**; the row also shows how many of its attempts were blocked. Edit what each level allows in **Settings › Trust and approvals**.

- **Untrusted** is the chat-only default for new models. You can review blocked tool attempts under **What blocked models tried**.
- **Observer** can find filenames in the current working folder and add links to your local viewer. It cannot read file contents, edit the project, run code, browse, or delegate. A cloud model can see returned names and folder paths. Messages, attachments and prior chat history still go to the selected model as usual. Use a fresh chat for a clean boundary.
- **Low**: reads the project and works in the sandbox; asks before changing files, reaching servers or installing. No shell or app control.
- **Medium**: also changes project files; asks once per chat for the web; asks for outside files, installs and shell commands (read-only commands such as `git status` or `Get-ChildItem` run without asking).
- **High**: also reads outside files and reaches the web freely; asks once per chat for shell commands and outside changes.
- **Full control**: everything, including shell commands and mouse/keyboard control, without asking.

Choose **Observer** in **Settings › Models › Trust** or enter `/trust chat observer` for one chat. A project minimum cannot automatically raise Observer or Untrusted. Try “Find the saved 3D models in this project and present them by folder.” Select **View 3D** on a result, then use **This reply** to step through the models. See [Review files](review-files.md).

Spindle checks explicit requests to find, present or read project files before sending them to a model. If a needed permission is blocked, it explains which setting to check. Ambiguous prompts can still reach the model. Spindle checks actual tool calls separately.

To customize Observer, choose **New level from…** and copy it. **Find project files by name**, **Show files in the local viewer** and **Read project files** have independent controls. On editable levels, click a cell to change it or click a level's name to edit its shell rules. A changed built-in level is marked with * and has **Reset to default**. Shell patterns can allow a single command such as `git *` or deny matching commands. Chained commands, pipes and redirection still ask.

A project can cap trust (**At most**, for sensitive work or large files) or raise it (**At least**, for throwaway tests) from **Model trust** on the project's page. The limit is kept on this device rather than in the project folder, so a model that can change project files can't change it. An approval card can also **Trust as High for this chat**; if you then switch models in that chat, Spindle asks whether the new model keeps that trust or uses its own level. Sending messages and changing accounts always ask, and no model can change trust levels. On Android, shell and app control are shown but not available yet. `/trust model <model> <level>`, `/trust chat <level>|off` do the same from the composer.

## Servers outside the sandbox

Code a model runs in the sandbox has no network. When a model needs a server (an API on your network such as ComfyUI or a home server, or a web API), it asks Spindle with `http_request`. The approval card shows the method, the full address, the server (scheme, host and port), the headers by name and the body. Choose **Allow once**, **Allow for this conversation** or **Allow for this project**. A standing approval covers only that exact server: another port, or another name for the same machine, asks again. Restricted models can be approved once or for the conversation.

Spindle makes the request itself, to the addresses it looked up when it checked the request. It doesn't follow redirects; the model sees where a redirect points and has to ask for that address. Spindle sets the Host, Cookie and connection headers itself. Bodies are limited to 1 MB and replies to 16 MB. A reply the model asks to `save` (an image, for example) is written to the conversation's working folder. The model gets up to 12,000 characters of a text or JSON reply.

**Settings › Sandbox › Block web access for the model browser** also blocks these requests. Bobbin runs can't use them. With the **Custom** approval profile, **Reach a server outside the sandbox** is its own category.

## Audio

Spindle talks and listens through Ollama when you have a model that can (for example `ollama pull lfm3-omni`). Use the microphone button in the message box to dictate, or the speaker button on a reply to hear it. Attach a recording (.wav, .mp3, .m4a, …) and Spindle writes down what is said and attaches the transcript. `/speak some text` saves a WAV in the chat, and models can use `speak` and `transcribe` when you ask. Settings › Model providers › Voice picks the models and voice, turns on reading every reply aloud, or points Spindle at another server with the OpenAI audio API. You can also use Fish Audio (paid, many voices) for speaking, transcribing or both: choose it there and add your API key.

**Built-in speech.** In **Settings › Model providers › Voice**, choose **Built-in** for speaking, transcribing or both, and nothing else needs setting up:

- **Windows:** speaking uses the voices that come with Windows, with no download. Transcribing uses Whisper on this PC, and so can speaking with a Piper or Kokoro voice. Spindle suggests a Whisper size for the PC (Tiny, Base or Small), and **Download** fetches the speech program (sherpa-onnx) and the models once, into Spindle's data folder.
- **Linux (x64):** the same, with a small Piper voice suggested for speaking.
- **Android:** uses the phone's own voices and speech recognition, with nothing to download; the microphone button listens live. **Keep my voice on this phone** uses only voices and recognition that work without the internet (on-device recognition needs Android 12 or later). If the phone has none, speech stops with a message instead of using the cloud. Attached recordings still need a speech server to be written down.

When nothing can speak or hear yet, the Voice page offers built-in speech with a suggested size in one button.
