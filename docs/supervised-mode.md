# Approvals and supervised tasks

**For everyday project work**, use your existing model and project settings. When Spindle offers **Allow for this task**, that decision covers matching work in the current request on this device. A new request needs its own decision. Task grants disappear on exit and expire after an hour at most. Open the shield in chat, choose **View activity**, then **Revoke task permissions** to withdraw active grants. This prevents future use. It cannot undo a completed command.

**For a model you want to watch**, set **Normal access** to **Draft only**, then start a supervised session. The model can work on copies of the files you select while you watch in a separate window.

## Choose normal access

Open the shield in chat and expand **Normal access**, or go to the model's advanced settings. Settings apply to that model on this device.

| Setting | What the model gets |
| --- | --- |
| Chat only | The current request and explicit attachments. No tool dispatch. |
| Draft only | The same limited input. Ask for a proposed edit in text. Spindle does not execute it. |
| Guided tools | A temporary text workspace with the attached text file if present. The model can list, read, search and propose edits there. It may request a fixed Python check when isolation is ready. |
| Use configured permissions | The regular chat, project and trust rules. This preserves existing configurations. |

A project minimum cannot elevate an Untrusted model. A chat trust increase or saved approval cannot override Chat only, Draft only or Guided tools. Select **Lock to normal access** to disable supervised exceptions for the model. Anyone with control of the local Spindle interface can change this setting. It is not an operating system access control.

## Supervise one task

1. Choose a regular chat, the model and **This device** on Windows or Linux. Finish active work, clear regular attachments and type the task without sending it.
2. Click the shield. Choose **Supervise this task** if activity is already open. Confirm the task and select **Empty lab**, **Project snapshot** or **Selected files**. A project snapshot includes only the files you list, with their project-relative names. Selected files use their filenames. Choose files on Windows or enter one path per line.
3. Choose **Inspect copy**, **Edit copy**, or **Edit and run checks**. Pick 15, 30 or 60 minutes. Remembering the choices saves only the scope, time and review mode. Each session requires a fresh start.
4. Click **Start supervised session**. Choose **Pop out** for a separate desktop window. You can return it with **Dock in Spindle**.

| Review mode | When Spindle waits |
| --- | --- |
| Watch | Runs allowed private tools automatically. |
| Pause before changes | Reads run automatically. Review each edit and check before it runs. |
| Step | Inspect and release each action individually. |

You can switch review modes without widening the task's access. **Pause** holds the next action and requests cancellation of a running check. The clock keeps running. Wait for the check to stop before resuming. The monitor can pause on close, minimization, missed updates or a detected desktop lock. Linux needs a working session lock signal. Keeping the monitor visible in another window lets you use other apps. It cannot detect whether you are watching. Choose **Step** if you need to see every action before execution.

**End access** closes the exception. Completion, expiry or a change to the selected model, project or local permissions also ends it. Review staged files in Activity and copy any text you want to keep before closing Spindle. The copies are temporary and older finished sessions can be discarded as new ones start.

## Boundaries

- No host shell, desktop actions, connected accounts, helper delegation, remote execution, automatic merge or arbitrary test command is available through this session. A prohibited action ends the task. Network restrictions on checks do not prevent Spindle from contacting your chosen model.
- Text files only, up to 256 files, 512 KiB each and 4 MiB combined. Leave secrets out. Selected text and check output may reach the provider. Normal chat text, including the task and reply, can sync. The live monitor and private tool transcript stay in memory. Sensitive-line masking is best effort.
- The only check is Python unittest discovery on the temporary copy using Spindle Python and the OS sandbox. Test files can run code. Without a ready sandbox Spindle will not run them. The check has a 60-second timeout. Android supports ordinary approvals and model settings. Start and supervise checks on the executing desktop.

## What changes in ordinary chat

- An already permitted project listing or read does not require a second confirmation because a model requested one. A small set of literal PowerShell file lookups can be handled by Spindle's filename search. The shell text never runs in that case.
- A filename-only grant returns matching paths. It does not authorize reading or launching those files. Spindle checks the local tool catalog for common executables, including Godot.
- Real host shell commands still require a decision or an existing exact grant. A changed command, executable preview, model or working folder needs a new decision. A shell can affect files outside its working directory.
- For eligible staged work Spindle offers one combined review at the end. **Keep staged** leaves the project unchanged. **Apply changes** checks for stale edits first. Automatic apply still requires permission, a clean project check and the existing automatic-apply setting.
- The monitor also shows ordinary conversation requests and outcomes. The live pause, step and end controls are specific to private tasks. Desktop input continues to use its own review process.
