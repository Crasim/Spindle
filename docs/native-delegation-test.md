# Native conversations and delegation test

Windows · December 30, 2026 · local development build

## Claude Code and Ollama Cloud

Spindle launched the official Claude Code terminal in an empty test directory. The operator submitted one prompt to Opus 5.5 after completing initial setup and confirming workspace trust. Browser access stayed off. No approvals, retries, extra messages or corrections were needed during the assignment.

The prompt asked three workers for independent parts of a fictional shift brief. Each invented its own callsign. The parent had to use every actual result and give a go or no-go decision. The only Spindle tool granted was `spindle_delegate`. The parent retained its usual native tools.

| Worker | Callsign | Verified result |
| --- | --- | --- |
| `ergo:cloud` | Ember Relay | 47 packets fit in 48 slots, leaving one spare. |
| `glm-5.4:cloud` | Ember Vector | Four seven-minute transmissions with two-minute gaps start at 14:00, 14:09, 14:18 and 14:27. Finish at 14:34. |
| `deepseek-v4.1-flash:1214-cloud` | Quartz Heron | An eight-minute delay pushes the finish to 14:42. Shortening each gap by one minute moves the finish to 14:39. |

Claude correctly rejected the delayed schedule against a 14:40 deadline. The terminal reported 19 seconds. Spindle reported two live reply batches and three completed assignments. [The transcript check](../tests/companion.py) recovered three distinct worker calls, each with its own answer, and found the same three callsigns in the saved synthesis. It ignored duplicate API request records.

Claude Code and the selected Ollama Cloud models used their respective existing accounts. No additional paid route was configured. Account limits and billing depend on the user's plan and settings.

## Codex

- The installed interactive CLI reported one connected tool from the Spindle session server. No live Codex model prompt was sent for this check.
- [The round-trip test](../tests/connected_roundtrip.py) drove the native Codex CLI with a disposable profile and a local response fixture. Spindle sent turn two using the original session ID. The third turn, back in Codex, had both earlier replies in context. The initial check exposed a feature-flag rename. It passed after the compatibility fix.
- Spindle verified the desktop link scheme was registered on this computer. Unit tests cover local ID validation and reject shared copies and query injection. No personal desktop thread was opened or edited for the test.
- The live CLI check and the desktop layout checks ran separately. Live Codex token streaming, a real Codex subscription inference, other operating systems and remote execution were outside this test.

### Follow-up with a live Codex session on Windows

The Windows beta.166 executable resumed a local conversation and finished three Ollama Cloud assignments. Codex reopened all three results. Spindle's saved history initially showed zero because the bundled Codex CLI recorded completed MCP events rather than separate function calls and outputs.

The patched development build resumed a local Codex fork of that conversation. The same fictional ferry prompt went to Codex once. The terminal reported 33 seconds, three successful assignments and zero retries. Automatic approval review ran without manual intervention.

| Worker | Callsign | Verified result |
| --- | --- | --- |
| `ergo:cloud` | Velvet Narwhal | One free seat after reserving five seats and seating 36 passengers. |
| `glm-5.4:cloud` | Quartz Heron | Final arrival at 09:54 after 44 minutes. |
| `deepseek-v4.1-flash:1214-cloud` | Amber Kestrel | A seven-minute delay misses the deadline by one minute. |

Codex desktop reopened the branch. Native history returned both sets of worker results. The compiled Spindle reader passed cold, cached and forced reads, and a headless desktop panel rendered all six replies. The 19 inherited messages matched the original, whose checksum was unchanged. This test used one new prompt. It did not send another message to test model recall.

The offline [companion fixtures](../tests/companion.py) cover both event formats, duplicate IDs, errors and unrelated tools. The [connected history tests](../tests/test_connected.py) cover mixed client versions, fork boundaries and local-only display.

### Claude Code on Windows beta.167

Spindle resumed an existing Claude Code conversation with three earlier worker replies. The published Windows beta.167 executable started Claude Code 2.1.334 under the existing subscription. One new ferry exercise requested three calls to the session's MCP delegation tool. The run took 18 seconds with no manual approval, retry or follow-up prompt.

| Worker | Callsign | Returned result |
| --- | --- | --- |
| `ergo:cloud` | Velvet Comet | One seat remaining |
| `glm-5.4:cloud` | Amber Gull | Arrival at 09:54 |
| `deepseek-v4.1-flash:1214-cloud` | Tidal Lark | Arrival at 10:01, one minute late |

Claude concluded **NO-GO**. A fresh native resume displayed the new answers. The prior session bytes stayed intact. The Spindle reader matched the six tool calls and their replies across both rounds. A headless test of the compiled beta.167 conversation panel displayed all six on first open, cached reopen and forced refresh. This verifies persisted history and display. No second prompt tested what the model would recall.

## Regression checks

The final filtered Rust suite passed 229 tests, with ten opt-in tests skipped in that run. Two additional loopback tests and the isolated native Codex round trip passed separately. The final Windows debug executable built successfully. See the [workflow](user-guide.md#keep-working-in-the-original-session) and [session limits](cli-and-mcp.md#native-sessions-and-scoped-delegation).
