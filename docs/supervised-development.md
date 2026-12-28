# Supervised development in Spindle

Open the conversation for the working copy, select the model, set Run on to this PC and open Supervise this task. Write the assignment once. Watch runs the allowed steps while the activity monitor stays visible. The other review modes can still stop before each change or each action.

## Godot on Windows

1. Choose **Godot · repair, test and export Windows** and **Select Godot project files**. Review the list. Only the selected text is copied. Exclude secrets. The model provider can receive the selected source and diagnostics.
2. Select the directory containing a stable Godot 4 x64 editor and the matching **export_templates** directory. **Find matching Godot tools** picks the latest matching release. Review both paths before starting. Spindle needs a passing sandbox check.
3. Choose **Watch** and start. **Workflow** in Activity shows the current step. Keep the monitor visible. Pause, closing the monitor, locking the desktop and expiry still interrupt access.
4. Review the staged edits and the build path in Activity. A successful Windows build remains under the local Spindle data directory in **supervised-builds**. Review the changes before running it outside the sandbox. No project files are automatically overwritten.

The workflow verifies the editor version, loads scripts and scenes, starts the scene headlessly, runs standalone SceneTree tests in the tests folder and builds a Windows release using Godot’s PCKPacker and the approved x64 template. Keep **game.exe** and **game.pck** together. Spindle smoke-tests both files in a fresh private sandbox. When a check fails, the model gets the diagnostics and current source. An exact replacement in the snapshot triggers verification from the beginning. No shell or arbitrary arguments are granted. Signing, custom export hooks, imported binary assets, C# and extension libraries are outside this workflow.

Repeated actions on unchanged inputs are skipped, including calls separated by other actions. A new revision permits new checks. Three repeats without an edit end the loop. Watch remains subject to the model lock, project restrictions, run and account limits, approval boundaries, monitor heartbeat and session expiry.

Headless checks cannot verify how the rendered scene looks, how the controls feel or whether a level is fun. Inspect any changes to tests as part of reviewing the patch.

## When a reply ends early

The Activity monitor records the per-reply token request and the provider's reported output count when a length stop interrupts a step. Check account availability separately in Usage. An output count can include tokens that produce no visible answer.

For providers that let Spindle set the reply size, the initial target for an unknown output ceiling ranges from 16,384 to 65,536 tokens before applying limits. Spindle can increase the target after a confirmed length stop. Each request must fit the available context, the model's reported output limit and any caller or run cap. Every attempt counts toward usage. See [How Spindle sizes a reply](token-capacity.md) for how Spindle measures capacity across models and quants.

Spindle keeps partial text and asks for the missing part. It waits for a complete tool request before scheduling an action. If the model returns no usable reply twice, Spindle pauses the task so it cannot spend the rest of the account on the same step. Resume in the original chat while supervision is active.
