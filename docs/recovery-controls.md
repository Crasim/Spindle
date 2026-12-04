# What happens when a Spindle task gets stuck?

This is the proposed product policy for the [recovery router](feedback-routing.md). A new installation should recover from ordinary failures without a settings tour. The user gets involved when a decision changes who sees their work, what it costs, or what deliverable they will receive.

## What the user sets

Put one control, **When work gets stuck**, under Preferences → Conversation. Show its current value in Response settings. The existing **Use Enhancement workflows** switch still controls proactive planning and parallel work on a healthy task. Users can get recovery help without turning on prompt expansion.

| Choice | Behavior |
| --- | --- |
| **Ask before using another model** (default) | Use the current model and permitted local evidence first. If another model could help, offer one concrete handoff. Name the model, whether it runs locally or with a provider, what it would receive and whether usage may be billed. |
| **Use current model only** | Keep recovery with the selected model. Show the blocker if it runs out of viable approaches. |
| **Use approved models automatically** | Route within the user's approved model pool, permitted data destinations and usage limits. On first selection, suggest eligible local models. The user can add specific hosted providers. An empty pool falls back to the current model. |

Keep infrequent choices under **Manage**. Users can select eligible models, restrict them to advice or also allow them to take over a step, adjust the extra-call allowance within existing usage limits, and disable recalled community lessons. Project settings inherit the device preference and can narrow it. A chat can request less help or authorize a specific eligible handoff once. Display the effective choice and where it came from. Changing provider access still goes through the existing project permissions. A fresh install and an upgrade start with the same default.

**Run maintenance while idle** is a separate, default-off setting in Troubleshooting. With it off, users can run or dismiss saved review items themselves. With it on, start with this device and a local model, yield to foreground work and honor background, power and scheduling preferences. A cloud maintenance reviewer requires an explicit model choice and maintenance budget. Turning on automatic foreground help leaves maintenance off.

## What runs every time

A user can trigger recovery even after a successful tool run or completed reply. **Verify and repair** and a clear “still broken” follow-up reopen the affected check in the same chat. Normal implementation steps also get bounded verification without a continuing goal. [User-triggered verification, playtests and platform coverage](verify-and-repair.md)

The engine enforces permissions and usage limits, honors Stop, associates results with the correct chat and task, and checks relevant evidence when a step fails or repeats. It compares the file revision, tool result and the excerpt still visible to the worker. It uses an available completion check before marking a deliverable verified. If success requires human judgment, label it **Needs review**. These checks run on events and add no model call to a healthy turn.

On a stall, try a permitted local lookup or one matched, enabled lesson if it could change the next action. Put the result in the worker's next budgeted step. Honor disabled memory and search scopes. Extended diagnostic capture, maintenance evaluation and training each have their own consent or existing capture setting. A normal retry never enrolls a chat in a training set.

## How the escalation path is defined

Each route declares the **trigger**, the evidence that distinguishes it from a legitimate retry, prerequisites, destination, information it may send, completion check, and what to do if it fails. Spindle owns permission checks, cancellation, and budgets. The offline trials determine which eligible routes and model versions qualify for automatic use.

| Situation | Action now | If it fails |
| --- | --- | --- |
| File changed, context lost, or tool returned an outdated revision | Restore or refresh the relevant evidence and let the worker resume. | Check the sandbox or tool adapter. Flag a confirmed harness fault for maintenance. |
| A fact or contract is missing | Fetch the smallest permitted, version-matched excerpt. Give it to the worker and repeat the failed check. | Try an independent authoritative source if available. If sources disagree, disclose the uncertainty and request diagnosis. |
| The worker has the fact but repeats the same mistake | Try a validated model-specific hint. | Ask an eligible read-only reviewer for a different diagnosis, subject to the selected mode. |
| The worker lacks a capability, or a diagnosis failed despite fresh evidence | Send the bounded step to an eligible specialist if authorized. The lead verifies and integrates the result. | Preserve the checkpoint. Continue independent work or mark the required step blocked. |
| Access was denied, the user stopped, or an external action's outcome is uncertain | Respect the stop or denial. For an uncertain action such as sending an email, check its receipt before considering a retry. | Ask only if a user decision can unblock the work. Background maintenance cannot replay the action. |

**Pilot budget.** Try a given intervention once per cause and evidence revision. Allow one reviewer diagnosis and one original-worker retry on that diagnosis per incident. The proposed initial task allowance is two auxiliary model calls across all recovery incidents, including any specialist call. Reserve them against the task's remaining steps and provider limits before dispatch. The original worker uses its next ordinary, budgeted step for the retry. Rewording feedback, switching models, restarting, or moving to another device does not refill the allowance. Tune these pilot defaults using the evaluation data. A user can explicitly extend an exhausted allowance for a named step.

### When the reviewer can solve it but the worker stays stuck

While the step is unresolved, allow **at most one answer-free diagnosis and one opportunity to act on it** in the live task. If an eligible solver is already known to handle this failure and its coaching has repeatedly failed, dispatch the solve directly. Judge progress against the failed check. If it now passes, the worker can continue. If an independently verifiable subproblem is resolved, let the worker finish normal execution within budget. Repeating the same failed check on unchanged evidence, paraphrasing the hint or promising a different approach earns no extra coaching turn.

If the escalated model already has a fix that passes the task check, use that result as soon as the handoff is authorized and it is valid for the current workspace revision. Do not make the user wait for the worker to reproduce it. If the reviewer only *says* it can fix the issue, let it perform the bounded step under the applicable permissions and verify the output. Advice-only approval leaves execution with the lead or requires a separate takeover decision. Credit the verified outcome to the solver, then return the remaining work to the lead. A coaching attempt that failed to transfer can still yield a successful user task.

One failed handoff ends coaching for this incident. It gives us a case for the [offline coaching viability test](feedback-routing.md#when-to-retire-a-coaching-route). Keep review of that case within the user's maintenance and retention settings. If a route has already failed its offline viability test for this worker, reviewer and task family, skip coaching and offer the proven solver directly.

### When to spend more tokens on a lesson

Once the solver has delivered a verified fix, close the live incident. If retention permits, record a small review item using the evidence already produced: the failure signature, model/tool versions, checkpoint reference, public diagnostic if one exists, verifier result and usage. This bookkeeping takes no inference call. Keep the verified solution on the evaluator's side of a future replay. A useful diagnostic that came with the fix is already a candidate; generating a retrospective explanation has an additional cost.

Group repeat incidents within their allowed scope. A one-off can remain saved without scheduling any model work. At the next enabled maintenance window, prioritize recurring expensive escalations where several future tasks could benefit before the lesson goes stale. Estimate the number of eligible future incidents times the expected savings per incident, including failed coaching retries. Compare that with the incremental cost of drafting, testing and maintaining the lesson. Use the actual provider price or quota units where available. The completed live solve is already paid for. Local evaluation still consumes device capacity. A user can prioritize an important quality issue explicitly when cost savings alone would not justify a trial.

Use an existing candidate and an eligible local worker first. Request a fresh paid diagnosis only within the user's separate maintenance allowance. Put a cap on the whole experiment, including validation on fresh cases. Pause at the cap or when foreground work resumes, and retain completed trials. If the candidate fails or has poor payback, keep the verified direct route. An idle window changes *when* resources are used; the spending decision still applies.

## When feedback is bad

For example, a reviewer says an image workflow uses an obsolete input. The installed schema says the input is valid. Discard the advice before editing the graph, record the contradiction, and check what Spindle transmitted. That gives the worker a genuinely different next action. If feedback is relevant but the verifier still fails, record an unsuccessful attempt. If it breaks a previously passing check, restore the isolated recovery edit where possible and flag the lesson for review. Record missing evidence or cancellation as inconclusive.

| What is at stake? | User-visible outcome | Maintenance outcome |
| --- | --- | --- |
| Another route completes the requested work | Deliver the verified result. The failed suggestion stays in expandable activity. | A reproducible failure or harmful lesson can become a review item. |
| One of several independent deliverables is blocked | Finish the others. Name the outstanding deliverable and the reason. | Queue the underlying issue when the evidence and retention settings permit it. |
| The primary deliverable is blocked and another viable attempt needs authority or budget | Show one **Needs attention** card with the proposed next action and **Allow** or **Stop**. A user may separately choose to skip the deliverable. | Preserve the checkpoint. A queued review does not mark the task complete or resume it later. |
| There is no viable next action | End this attempt as **Blocked** and explain what evidence or capability would change the outcome. | Offer **Save for review** if an eligible record has not already been queued. |

Suppress a contradicted hint for this incident immediately. Quarantine a shared lesson for the affected model/tool version when an independent check reproduces harm. One inconclusive run stays evidence for review. Maintenance can replay a sanitized fixture in isolation, propose a correction, and test it on held-out tasks. Promotion or re-enabling requires the same checks as a new lesson. Routine background work cannot modify the original project or silently restart the user's chat. If a verified fix becomes available, show **Resume** on an applicable, still-blocked thread.

## Front-end and back-end questions before rollout

| Question | Proposed answer and acceptance test |
| --- | --- |
| How much activity does the user see? | One collapsible line per recovery incident. Expand to see who acted, the data source, the check, usage and outcome. Reuse [attention indicators](../src/attention.rs) for actual decisions. Test with two busy chats, a narrow Android screen, keyboard navigation and a screen reader. |
| How do users understand a handoff or cancel it? | Present the purpose, actual provider, evidence shared, and scope of a one-time approval. Keep Stop visible. A late reviewer result cannot apply after cancellation or steering that supersedes its assignment. |
| Who owns queued work across a crash or sync? | Persist a chat, task, incident and attempt ID, policy snapshot, checkpoint and budget reservation. Give one device execution ownership. Reconcile indeterminate external actions before resuming. Test crash-after-send, two devices resuming, provider timeout and budget exhaustion. |
| How does maintenance avoid a backlog? | Group by failure signature, model/tool version and permission scope. Retain frequency and affected chat links without merging private evidence across projects. Prioritize verified harm, recurring required-step blockers, then optional failures. Show review, dismiss and delete controls. Test foreground preemption, disk limits and revoked source access. |
| What leaves the device or survives deletion? | Keep minimal incident metadata with the chat. Use existing capture controls for detailed traces. Preview and redact exports; community sharing is a separate user action. Recheck source access when queued work starts. Test deletion through the chat, review queue, caches and exports yet to be created. |
| Which choices require evidence from the pilot? | Before rollout, set acceptable false interruptions, quality gain and extra usage per completed task. Measure prompt fatigue, how often users decline handoffs, queue growth, and regressions on healthy tasks. Usability-test the settings language and handoff preview; keep routes experimental when the evidence is inconclusive. |
