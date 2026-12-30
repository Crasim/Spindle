# Skill loading trials

**Latest result — 20/20 in one uninterrupted run**, up from 18/20. All four models completed all five checks without retries. See [the follow-up](#follow-up-with-focused-passages) for the changes and limits of the comparison.

These checks used a Windows development build based on beta.167. The separate [Claude Code round trip](native-delegation-test.md#claude-code-on-windows-beta167) used the published executable.

## Test boundaries

The [opt-in test](../src/companion/skill_qa.rs) imports known public Markdown into disposable state, checks a digest over the entry and its references, and calls Spindle's metered, text-only Ollama workers. All tasks use fictional data. No worker received project files, access to other conversations or an executable tool. Cloud models still use the account checks on the running workspace. The selection check parses the returned tool call and runs only a matching `read_skill`.

This is a test of skill discovery, the loader and instruction following. It uses a short worker system prompt. The normal conversation dispatcher, review UI, tool permissions and two-device sync have separate regression tests. No third-party skill was enabled in the user's live library.

| Pinned source | Scope |
| --- | --- |
| [REA](https://github.com/morluto/rea/tree/ec47190da03da0f7022cb23c2f8bcf3c95c120a9/.agents/skills/reverse-engineer-anything) | Warn before loading, reject unapproved reads, reassemble 36,361 bytes from seven pages offline. Only the opening scope paragraph goes to the workers. |
| [REA changelog](https://github.com/morluto/rea/tree/ec47190da03da0f7022cb23c2f8bcf3c95c120a9/.agents/skills/rea-changelog-update) | Write a release bullet from supplied facts. Keep the PR number and human thanks. Omit the bot and placeholder links. |
| [Brand guidelines](https://github.com/anthropics/skills/tree/719bc4d770751e89b8937629f83a2f87bcdef070/skills/brand-guidelines) | Return three exact accent colors in the requested order. |
| [Internal communications](https://github.com/anthropics/skills/tree/719bc4d770751e89b8937629f83a2f87bcdef070/skills/internal-comms) | Select the guide and use a separate example to write a 3P update with two counts and a blocker. |

The REA scan flagged setup commands, external access, credential references, hidden or encoded text, length and an enclosing plugin manifest. These are review prompts. They do not establish that a package is malicious. The plugin and its dependencies were never installed or run.

## Initial results

The first implementation passed **18 of 20 cases** across multiple runs. One balance check stopped an Ergo request before inference. That color case ran separately after the rate limit cleared. Each selection uses the ranked guide list. Other cases supply the relevant text directly and test whether the worker follows it.

| Model | Select skill | REA scope | Brand colors | Referenced 3P example | Release credit |
| --- | --- | --- | --- | --- | --- |
| Ergo Cloud | Pass | Pass | Pass | Pass | Pass |
| GLM 5.4 Cloud | Pass | Pass | Pass | Pass | Incomplete |
| DeepSeek V4.1 Flash 1214 Cloud | Pass | Pass | Pass | Pass | Pass |
| LFM3 Omni local | Pass | Pass | Pass | Pass | Missing credit |

**Limits of the result.** GLM passed an earlier changelog trial but the worker reported an incomplete reply in the final setup. LFM3 initially picked an unrelated skill from the full list. Ranking candidates with the names of reviewed examples helped it choose the right guide. It still omitted the PR number and human author in the release case. A previous DeepSeek reply used a placeholder URL, so the final grading rejects that pattern. These trials have a small sample size and measure specific requirements, not general model quality.

## Follow-up with focused passages

| Model | Original | Follow-up | Changelog input tokens | Changelog output tokens |
| --- | ---: | ---: | ---: | ---: |
| Ergo Cloud | 5/5 | 5/5 | 468 | 236 |
| GLM 5.4 Cloud | 4/5 | 5/5 | 438 | 232 |
| DeepSeek V4.1 Flash 1214 Cloud | 5/5 | 5/5 | 475 | 182 |
| LFM3 Omni local | 4/5 | 5/5 | 463 | 12 |

The single 228-second run included pauses between cloud balance checks. All four changelog answers preserved the original PR number, thanked the human contributor, omitted the bot and avoided fabricated links. The test did not invoke the REA plugin or submit a live release.

Both missed cases used the changelog guide. The original loader found its writing section but included setup instructions and material about publishing full releases. Spindle now selects complete Markdown passages for a narrow request and puts the assignment after the reference. It can suggest an unfilled one-line pattern when the guide provides an unambiguous field mask and the task has matching identifiers. The guide supplies the wording, and the model must still select the right author and reference. No names, PR numbers or model-specific rules are embedded in the loader.

For the same changelog request the worker message shrank from 3,977 to 1,903 UTF-8 bytes (52%). The first size was reconstructed from the original assembly code and pinned guide. The second was measured at dispatch. The worker output ceiling stayed at 2,048 tokens. The grading rules and five user requests stayed the same. During development the local model also saw variations with other fictional authors, issue numbers and fixes. These cases helped choose the format hint, so this measures improvement on a known task.

The broader regression run passed 215 tests with five opt-in tests skipped. The live skills test ran separately. Focused checks include two-device grant revocation, stale queued work, blocked nested instructions, the desktop and phone-width review UI, file reads and searches, ambiguous matches, code fences, complete page reads and blank format hints.

## Windows application test on beta.168

The compiled Windows debug app ran through `--cli` in temporary workspaces with its normal conversation dispatcher, Ollama routes and default permissions. Each task started a new conversation. The test checked the saved answer, tool steps and pending approvals through Spindle's status command. No answers were edited or prompted a second time within a conversation.

The first run passed **6 of 8**. LFM3 attempted to read an example and reload an already supplied guide. Both attempts were denied. Spindle now omits the tool menu for an explicitly text-only request, or for a selected reviewed guide when every tool capability is denied. Existing model permissions stayed in place.

| Live task after the fix | Ergo | GLM 5.4 | DeepSeek V4.1 Flash 1214 | LFM3 Omni |
| --- | --- | --- | --- | --- |
| Recover a random route label from the saved example after a restart | Pass | Pass | Pass | Pass |
| Use REA's changelog guide to credit a human, exclude a bot and preserve a new PR number | Pass | Pass | Pass | Pass |
| List three brand accent colors in the requested order | Pass | Pass | Pass | Pass |
| Write a 3P update using the reviewed internal communications example and supplied facts | Pass | Pass | Pass | Pass |

The first two tasks explicitly requested a response without tools. LFM3 also passed both with that instruction removed. All **18** post-fix conversations finished with zero tool steps and zero runtime approvals. Enabling each skill still required a separate review in the test workspace.

The test changed the original route example on disk before restarting. Every model returned the original random label, which appeared only in the approved copy. Separate checks covered a blocked instruction in a nested reference, an expired review ID, discovery before approval and persistent disablement after restart. This test covers chat and skill handling on Windows. It does not measure model performance on arbitrary skills or certify third-party content.

## Repeating the trial

Put the pinned Markdown in `target/skill-qa/samples/<owner>/<repository>/<original-path>` preserving original bytes. Include the four internal communications Markdown examples. For the enclosing plugin warning, include REA's `.claude-plugin/plugin.json` as inert metadata. No script is needed.

Open Spindle on the workspace. Set `SPINDLE_SKILL_QA_MODELS` to a comma-separated list of installed Spindle routes. Optionally set `SPINDLE_SKILL_QA_CASES` to a subset of `selection,scope,palette,reference,release`. Run `cargo test --locked --bin spindle live_skill_matrix -- --ignored --nocapture`. Each selected case uses one request per model and may use subscription allowance. The test reports incomplete and rate-limited calls separately in its output. It does not retry failed assignments.
