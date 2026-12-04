# How the community can improve Spindle workflows

**Proposed contribution format.** Contributors can bring a reproducible failure, a counterexample to an existing lesson, a better intervention, or an independent replay. Each is useful on its own. Evaluate the released combination of skills, facts, prompts and routing rules on fresh tasks and prior recoveries. A generalization can earn wider use even if a specialized rule still wins on some cases.

## What a contribution contains

Start with a GitHub pull request adding a small directory for the change. The proposed pack uses data files and Markdown so people can contribute examples without writing a plugin.

| Part | What goes in it |
| --- | --- |
| `manifest.json` | Stable pack ID and version, author and license, compatible harness/tools, model scopes tested, dependencies or superseded lesson IDs, proposed trigger, exceptions, route and checker ID. Reference built-in routes and checkers by ID. |
| `lesson.md` | One transferable instruction or definition and its provenance. Identify the observable condition that makes it relevant and what would make it inappropriate. Optional for a case-only submission. |
| `cases/` | Small synthetic inputs, starting tool state, permitted sources, user goal and expected *observable outcome*. Include a positive case and the nearest case where the intervention would be wrong. Keep reference outputs and grading fixtures outside material given to the worker or reviewer. |
| `results.json` | Optional contributor replay with commit, pack-set hash, model digest or provider version, context, tool versions, seeds, budgets, scorer version, paired outcomes and usage. Omit private transcripts. Independent runners can challenge or reproduce the claim. |

A submission might say, “On an unchanged snapshot, this worker rereads the same range after a failed edit. The fixture passes when it edits the intended file and the behavior test succeeds. The companion fixture changes the file between reads and requires the new data.” A user who only has the counterexample can submit it as an issue with a minimal synthetic reproduction. Someone else can supply the intervention.

The first implementation should extend the [existing trial runner](../tools/quality_trials/run.py), [digest-aware replays](../tools/quality_trials/replay.py) and [paired reports](../tools/quality_trials/frontier_report.py). A lightweight PR check can validate the manifest, fixture isolation and known-good/known-bad scorer behavior. Maintainers run model trials separately on isolated workers with pinned inputs and no publishing credentials. New executable checkers receive ordinary code review. A pack can propose text and conditions; installing it grants no new file, tool, network or model permissions. Publish tested pack versions and hashes so a device can pin, disable or roll back a pack.

## Protect the wins the current release already has

Maintain a versioned **regression suite of previous recoveries**. When a lesson earns promotion, preserve the original failure, an unseen variant that the enabled lesson rescued, the closest legitimate action it might interrupt, and the verified user outcome. Record which approved pack set and model configuration earned that result. Keep a smaller rotating set of unreleased cases with maintainers to catch tuning to public fixtures. Retire and disclose those sets periodically for independent replay.

For each candidate, run three arms on the same checkpoints:

| Arm | What it answers |
| --- | --- |
| Worker with baseline Spindle behavior | How much of the task the worker can already handle. |
| Worker with the complete currently approved set | Which gains users receive today. This is the release baseline. |
| Same complete set with the proposed addition, update or replacement | Whether users keep those gains when the change ships. Remove specifically superseded rules in this arm. |

Run the real retrieval, ranking and context assembly path. A good sentence can still cause a regression by matching too broadly, displacing a more useful fact, contradicting another lesson, consuming the remaining context, or spending the last reviewer call. Under the same model, budget, permissions and starting state, record which notes were eligible, which actually reached the worker, which route ran and what passed. Exercise small and large context settings, each affected model, neighboring skills, healthy tasks, difficult tasks and prior rescues. Keep a feedback-only rescue distinct from a reviewer takeover.

For a quick PR check, run the affected families plus nearby triggers. For release approval, run the full protected suite against the exact proposed bundle. Two separately approved changes can compete for the same retrieval slot when shipped together. Changes to the system prompt, retriever, tools or context assembly should face the same release comparison even when no lesson text changed.

**Promotion rule.** Before looking at the held-out results, record how the workload is weighted, the target improvement, acceptable loss for each protected group, extra-call allowance and how paired uncertainty across independent task families will be measured. Protect difficult tasks near each model's capability limit as their own group. Report rescues, lost passes, ties, failures and denominators for each group. Permission, cancellation and data-isolation requirements must pass every deterministic check. For variable model outcomes, require the lower confidence bound for the candidate's change on protected groups to clear the predeclared loss margin. An occasional lost pass stays in the scorecard. Insufficient evidence keeps the change experimental or restricts its scope. Multiple seeds on one case do not establish transfer.

### When 20 general rules could replace 200 specific ones

Always name the comparison and use percentage points for differences in completion rate. Consider two hypothetical results:

| Result on matched tasks | Release decision |
| --- | --- |
| The 20 rules beat the 200 by 5 points on the representative workload and lose 1–2 points on previously rescued cases. | Prefer the 20 as the default if the gain holds on fresh tasks and the protected groups pass their margins. Keep a narrowly retrieved exception wherever the loss concentrates and the exception earns its place on a fresh holdout. |
| The unassisted worker passes 70%, the 200-rule set passes 77%, and the 20-rule set passes 75% on that same workload. | The 20 rules beat the unassisted worker by 5 points but cost 2 points against the release. At equal operating cost and coverage, keep the higher-quality set. Accept the loss only within a predeclared tolerance and for a measured benefit worth that loss, such as fitting a smaller context window or transferring to more unseen task families. |

Trial a fourth arm when losses cluster: the 20 general rules plus only the relevant exceptions. Count the rules and tokens **actually retrieved per task**, unintended matches, verified completions and outcomes on the hardest cases. A library of 200 rules may already retrieve only one brief note. Keep the original fixtures and versioned rules available for replay even when their advice is retired.

When a previous win disappears, rerun the approved set, then disable **only the candidate** in the new build. Inspect the actual selected evidence. If necessary, remove the nearest competing lesson and replay to isolate an interaction. If the model or harness also changed, run old and new pack sets on both versions where available. Mark provider drift as uncertain when a prior model version cannot be reproduced. Record an accepted trade-off in the scorecard. If a requirement or loss margin fails, fix the trigger, narrow its scope, or reject the candidate. After release, a bounded opt-in rollout can catch issues outside the fixtures. Roll back an out-of-tolerance result for affected users and preserve its counterexample.

## Turn several callouts into one transferable rule

1. **Collect contrasting traces.** Group independently verified failures by the missing decision or invariant. Include successes with the same visible symptom. Two tools both returning “timeout” is insufficient evidence that they need the same recovery.
2. **Find the appropriate home for the fix.** A deterministic parser or adapter defect belongs in Spindle code. A changing fact belongs in a versioned source. A stable decision the worker repeatedly misses is a candidate for a shared skill or a model-specific cue. A stronger reviewer can propose the abstraction from observable attempts and checks.
3. **Write a conditional rule with a boundary.** One candidate is “Before repeating an observation, identify what may have changed or which evidence is missing.” This could help with a repeated file read, schema lookup and page snapshot. Changed revisions, an expected asynchronous transition, an evicted excerpt and an explicit refresh request justify another observation. Repeating a side-effecting action needs its own outcome check.
4. **Make generalization earn its scope.** Compare the released set with its individual callouts, the broader rule replacing those callouts, and the set with both removed. Develop on file and schema cases, then test on an untouched tool family, fresh projects, and a second model. Rerun each original case and exception. Apply the workload comparison and protected-group margins above. Record which IDs were superseded so both versions cannot crowd the prompt.
5. **Keep measuring after promotion.** A later model may handle the decision unaided. Test removal against the released set when the model changes. Retire the cue for that model if it adds no measurable benefit and the protected cases still pass.

**What counts as objective evidence?** For coding, use hidden behavior tests and verify the intended workspace changed. For UI, check reachability, clipping, contrast and keyboard operation at named viewport sizes. A factual task can check the cited source and supported claim. For writing, independently verifiable constraints can have pass/fail checks; reader preference for voice remains a separate, blinded result. Publish mixed and negative results alongside improvements. A scorecard should say which task and model benefited and what the workflow cost.

## Proposed release path

A submission starts as a **candidate**. A maintainer curates an independent holdout and checks the scorer. An independent replay can move it to **experimental**, available to opt-in testers. Passing the release comparison promotes it to **approved** for the tested scope. A broken requirement or a confirmed loss beyond the accepted margin can **quarantine** a version while its predecessor remains available. Attribute cases, interventions and independent replications so contributors get credit for discovering where a popular rule fails as well as where it helps.
