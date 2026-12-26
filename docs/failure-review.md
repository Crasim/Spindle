# Review recurring failures

Use **Analyze recurring failures** in Settings under Troubleshooting. The review runs on a snapshot of the current workspace, including archived conversations and synced history available locally. Use **Copy editable cases** to save the JSON in a private file. Keep separate reviews from devices that have separate histories. A diagnostic entry and a conversation event may describe the same incident. Treat these counts as overlapping signals.

From a terminal in the workspace folder, use these commands.

```text
spindle --review-failures
spindle --review-failures --json
spindle --replay-cases docs/benchmarks/regression-cases.json
```

The runner prints how many expectations matched under strict and current rules. A failed current expectation exits with a failure status. The strict comparison models the earlier limit or approval decision. It does not run an old binary. Only the token reservation, step continuation, grant coverage and tool parsing decisions are replayed. A passing check does not prove that a model would complete the whole task. Review-only examples score separately.

## Prepare a case

1. Find the local source by chat, zero-based row, run and time where recorded. Compare the observed result to the failure that motivated the test. Repeated requests for a tool may be appropriate for different operations.
2. The export uses anonymous model slots and numeric settings where recorded, tool names, permission counts and prior-step evidence. It excludes message bodies, command arguments, credentials, paths and original prompts. Historical defaults that were never recorded cannot be reconstructed reliably. Keep unsanitized source material local.
3. Start from the [editable examples](benchmarks/regression-cases.json). Set `expected` to the desired Boolean outcome. A token case tests whether another request can reserve input and reply room. A step case tests eligibility to continue. A grant case tests whether a write grant covers a proposed action. A parse case tests recognition of one well-formed tool call. A case of kind `inspect` has no automated verdict.
4. When a failure needs more context, add sanitized strings to `source.notes` using keys such as `conversation`, `model_settings`, `system_prompt`, `project_instructions`, `agent_instructions`, `skills`, `tools`, `permissions`, `workspace`, `mock_results`, `observed` and `expected_result`. The runner treats notes as data. It never executes a saved command, reaches a provider or changes the original project.
5. For behavior that depends on the actual model, build a disposable fixture with synthetic files, mocked external actions and redacted instructions. Spindle's existing `--eval` mode can use a fixture directory via `--seed` and consumes model resources. Run the unchanged fixture first and record its output. Keep an unconfirmed failure separate. Change one prompt, skill or tool at a time, rerun the same fixture and compare the observed postcondition. Add safe deterministic cases to the offline suite.

## Limits

The review keeps up to three representative examples per cause plus replayable cases among the first 100 occurrences. Saved diagnostics cover only their retention period. Silent devices and unsynced workspaces are outside the current snapshot. An ignored test named `review_local_history` is available for an explicit, local-only audit of saved Spindle workspace directories. It writes anonymized samples under the ignored build directory. Never include those private reports in a release.
