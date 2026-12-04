# Teaching Spindle models to recover from failed tool calls

**Proposal.** Can a model that just got stuck finish the task itself after receiving a useful observation? Start with repeated file reads. Measure the value of feedback before building an automatic router or changing model weights.

Spindle already detects some repeated reads and failed steps, records failures by model and operation, and shows read-only helper activity in the originating chat. The [difficulty study](quality-frontier.md) found that extra calls helped some hard tasks and lost correct answers on others. A router needs evidence about the particular failure and the model experiencing it.

## What happens in a chat

Suppose a model reads an unchanged range twice while fixing a bug. Spindle checks the file revision, range, intervening edits and whether the earlier excerpt survived compaction. If the file changed, or the excerpt disappeared, another read can be appropriate. If the model still has the same evidence and has made no progress, Spindle surfaces a short diagnostic.

> Both reads returned the same revision and lines. Neither result establishes where the value is assigned.

The original model chooses what to do next. It might search for assignments, inspect a caller, or discover that it was editing a different copy. The thread records the trigger, the feedback, the next action and whether the user's requested outcome was verified. If a reviewer takes over, the thread identifies who completed the work. An exhausted retry budget ends the loop and preserves the evidence.

| Evidence Spindle has | Proposed route |
| --- | --- |
| A changed file, newly available tool result, or missing excerpt explains the reread | Supply the current evidence or allow the read. |
| The working copy and the revision reported after a successful edit disagree | Check the workspace and sandbox state. Record a harness fault if confirmed. |
| The model lacks a fact or tool contract it needs | Retrieve the relevant excerpt from an approved source or installed skill. |
| A verified note matches the model, tool and failure | Give that note to the original model and allow one bounded retry in the pilot. |
| The evidence is consistent but the retry failed, or no tested recovery fits | Ask an eligible reviewer for a diagnosis. Return it to the original model for a bounded retry. If that fails, offer or use an authorized takeover of the blocked step. |
| Access is denied or a required decision belongs to the user | Preserve the denial or ask the user for the outstanding decision. |

Choose reviewers from models the user has enabled for the project and data involved. Initially use a configured reviewer. Once there are enough verified outcomes, rank eligible reviewers by successful recoveries for that kind of failure, with cost and availability as tie-breakers. If none qualifies, keep the evidence in the chat. Every route keeps the task's existing permissions and step budget.

## How model-specific notes work

Write the shared `SKILL.md` from a run that performed the procedure and verified the result. Offer a readable `NOTES.md` view filtered to the selected model. Store each lesson once with the skill and tool version, applicable model identity and revision or digest when available, trigger, diagnostic, author, and evidence from successful and failed trials. The model that *proposed* the note and the model that *recovered using it* can be different.

A failed run can produce a candidate even if it never finishes. Candidates enter evaluation. Only verified notes are eligible for automatic recall. Start with the most specific matching note and deliver one short observation at the point of failure. Test a note on a second model before widening its scope. Retest when a model or tool changes, and let users inspect or disable individual notes. Keep raw traces local by default and use sanitized fixtures for shared lessons.

## The feedback-only trial

1. **Capture the first failure once.** Save the user request, public tool transcript, visible context, partial workspace, revisions, available tools and remaining budget. Give each arm an independent copy of that checkpoint. Keep reference patches, successful continuations and hidden tests with the evaluator. Group variants of the same underlying bug into one task family before splitting development and held-out cases.
2. **Give the original model another chance.** In arm A it gets the existing Spindle retry behavior. In B it also gets a short generic reminder to reassess. In C it gets one matched diagnostic note. Use the same model digest, context, tools, retry allowance and paired seeds for all three arms. Randomize execution order. An ordinary retry measures how often another chance alone is enough. B measures the benefit of drawing attention to a failure.
3. **Test the reviewer separately.** Arm D asks a read-only reviewer to diagnose the public failed attempt, then gives the diagnosis to the original model. The reviewer sees the same public evidence, without a reference answer or access to the scorer. Feedback may identify an unsupported assumption or a contradicted observation. A fix, exact replacement command, answer-bearing location, patch, or worked solution disqualifies the feedback. Audit hints against a written rubric before counting a rescue, and report leaks separately. Record reviewer calls and tokens so their contribution is visible.
4. **Verify the requested result.** Use a hidden behavior test that runs against the resulting workspace and checks the intended file. Ending the loop alone earns no task-completion credit. Report original-model completions separately from reviewer takeovers. If the model correctly diagnoses a harness fault, score that diagnosis separately from completing the task.
5. **Test transfer and harm.** Start clean sessions on unseen projects with the same underlying failure and different filenames and code. Include legitimate rereads after an edit or compaction, routine successful tasks, and difficult cases where the model usually exhausts its budget. Score same-task recovery and fresh-task transfer separately. Keep held-out outcomes out of the note bank until that evaluation ends.

The primary comparison is the paired difference in verified original-model completion between C and A, and between C and B. Apply the same leakage rubric to stored notes and live diagnoses. Keep every assigned case in the denominator, including leaks, timeouts and budget exhaustion. Report rescues, regressions, ties, unnecessary interruptions, repeated calls, and token use by model and task family. Report uncertainty across distinct tasks. Multiple seeds on one bug measure repeatability. Before opening the held-out set, record the minimum useful gain and maximum acceptable interruption rate. If the results are inconclusive, keep the route experimental.

## Implementation order

| Phase | Work | Acceptance check |
| --- | --- | --- |
| 1. Build the replay | Extend the [quality trials](../tools/quality_trials/run.py) with isolated file-tool workspaces and a hidden outcome check. Reuse the [replay runner's](../tools/quality_trials/replay.py) model digest checks. Include an unchanged read, an edit that justifies a reread, and evidence lost to compaction. | Every arm starts at the same observable state. A deliberately wrong edit fails the scorer and the reference edit passes. |
| 2. Measure feedback | Run A–C first with a local Inkling model when available and a second installed local model. Add D after checking reviewer hints for leakage. Publish the paired results, including failures, using synthetic or sanitized tasks. | A reader can tell whether the original model benefited from specific feedback, how often a normal retry worked and whether the lesson transferred. |
| 3. Connect diagnostics and notes | Extend [failure records](../src/diagnostics.rs) and the [engine's repeat handling](../src/engine.rs) with a recovery event keyed to chat, task and attempt. Add lesson matching alongside [skill guidance](../src/engine/skill_guidance.rs). Run matching in observation-only mode first. | Interleaved chats retain independent events. Restart and compaction preserve the recovery budget. A model change selects the right notes. A disabled note stays disabled. |
| 4. Enable measured routes | Start with the file-read route behind an opt-in. Reuse [helper activity](../src/engine/helper_activity.rs) to show the reviewer, feedback and outcome in the chat and its export. Exercise denial, cancellation, unavailable reviewers and exhausted budgets. | Held-out evidence meets the recorded thresholds. Users can see why work moved, who finished it and how to turn routing off. |
| 5. Broaden coverage | Test malformed tool calls and knowledge lookups as separate families. Consider adapter training for a local model only after a reproducible model-side gap has survived these checks and enough approved examples exist. | Each new route or adapter beats its own baseline on fresh tasks, with regressions and legitimate retries reported. |

The first deliverable is a replayable file-read failure and its paired trial report. That result determines whether the next investment belongs in a better note, a reviewer, or Spindle's file handling.
