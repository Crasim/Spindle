# Using Claude subscriptions with Spindle

Reviewed December 30, 2026. This review covers ordinary subscription usage only. It assumes one person using their own account. Public documentation cannot confirm private agreements with Anthropic.

## Recommendation

Keep Claude Code in charge of the conversation. Let Spindle organize the work, offer selected context and mirror the result. The user signs in and submits requests in the unmodified Claude Code application. No Spindle login to Claude, paid fallback or new hosting service is needed for this design.

### Available today

1. Under **Connected chats → Local libraries**, enable **Claude Code** on the computer that has the original session. Keep **Connected send · Experimental** and the Claude Code helper off for this workflow. **Sync all** is optional and shares history with paired devices.
2. Open the original project in Claude Code. Use `claude --resume` to pick an existing session. Check the active account and billing source with `/status` before submitting. A configured `ANTHROPIC_API_KEY` can take precedence over a subscription. If the billing source is unclear, stop there. Keep [paid usage credits](https://support.claude.com/en/articles/12429409-manage-usage-credits-for-paid-claude-plans) disabled and wait for reset when a limit is reached. See [Claude Code with a paid plan](https://support.claude.com/en/articles/11145838-use-claude-code-with-your-pro-max-or-ultra-plan).
3. Work in Claude Code. Follow the saved transcript in Spindle. A branch created in Spindle is independent and uses its own selected model if you send a message there. For phone access to a running local session, Anthropic provides [Remote Control](https://code.claude.com/docs/en/remote-control) in its own apps.

On Windows with Claude Code 2.1.334, a single interactive prompt in an empty test directory delegated three independent tasks to Ergo, GLM-5.4 and DeepSeek v4.1 Flash through Spindle. The native CLI handled setup and workspace trust before the task. Spindle observed two response batches. All three saved worker replies matched the summary. This is functional evidence only. It does not establish billing terms for another account.

## Native session launch

Choose **Resume in terminal** on an original local session. Spindle opens the installed CLI in the project folder with [interactive resume](https://code.claude.com/docs/en/cli-reference) and its session ID. It passes no prompt. Sign in and handle workspace trust, tool approvals and questions inside Claude Code. For a shared copy on another device, use the originating machine. See [session options](cli-and-mcp.md#native-sessions-and-scoped-delegation).

### Live read-only mirror

An opt-in local observer can follow the user's own interactive Claude Code session. The observer runs on loopback for the lifetime of the native process. The interfaces support observing events. They do not establish permission to offer automated subscription access.

| User sees | Source and behavior |
| --- | --- |
| Session activity | Track the launched child and accept only events addressed to its temporary hook URL. [Native session discovery](https://code.claude.com/docs/en/agent-view#list-sessions-as-json) could extend this to already running sessions in a future version. |
| Question and live reply | Use [`UserPromptSubmit`](https://code.claude.com/docs/en/hooks#userpromptsubmit) and [`MessageDisplay`](https://code.claude.com/docs/en/hooks#messagedisplay). Display completed lines as they arrive. Keep Claude's own display unchanged. The display hook blocks rendering, so return immediately after a bounded local enqueue, even when Spindle is offline. |
| Collapsed work summary | Show tool names and outcome from [tool hooks](https://code.claude.com/docs/en/hooks#posttooluse). Exclude raw tool arguments and results by default. Leave all approvals in Claude Code. |
| Nested agents | Claude can [delegate to native subagents](https://code.claude.com/docs/en/sub-agents#invoke-subagents-explicitly). Pair [start](https://code.claude.com/docs/en/hooks#subagentstart) and [stop](https://code.claude.com/docs/en/hooks#subagentstop) events and show the reported closing message when available. A closing message can differ from the report delivered to the parent. |
| Final history | On stop or exit, refresh enabled local libraries. Keep the bounded activity preview separate from the [saved transcript](https://code.claude.com/docs/en/sessions#access-conversations-from-scripts). For the selected native session only, match Spindle worker results to the original tool-call IDs. Ignore unrelated tools and duplicate request records. |

No sign-in screen capture, keystroke recording or raw tool log is needed. Only public display fields are retained in the preview. **Copy quote for parent** puts a short excerpt on the clipboard. The user can review and submit it in the original session. Previously enabled sharing of the parent transcript continues independently.

### Further option for a user-initiated handoff

**Prepare for Claude** would stage a reviewed question, a selected subagent quote and optionally selected supporting text. Inside Claude Code the user would invoke a proposed `/spindle:handoff` command. Claude Code supports [local MCP servers and prompts as commands](https://code.claude.com/docs/en/mcp#use-mcp-prompts-as-commands). The user initiates the work from Claude. No background polling for tasks, automatic submission or model-to-model delegation.

Spindle's [existing MCP server](../src/mcp.rs) exposes broad tools including sending to Spindle models. Add a separate read-only mode for this handoff with only one explicitly staged item, scoped to the current user, project and session. Do not expose other chats, credentials or files. Expire the handoff on use or cancellation. Match saved results to the original session and avoid duplicate imports. The normal [connected library](../src/libraries.rs) can still mirror the conversation without the handoff feature.

**Two-way chat** is a longer-term option. Anthropic's [Claude Code Channels](https://code.claude.com/docs/en/channels) support messages and replies in an active, opted-in session. Anthropic even demonstrates a local browser chat. During the preview [custom channels require allowlisting for ordinary use](https://code.claude.com/docs/en/channels-reference). Local development support does not confer approval for distribution. Seek explicit coverage for a Spindle channel and its billing before release. Keep tool approvals in Claude and bind the channel to the signed-in individual. Never share a subscription across the sync pool.

### Claude delegates work to other models

Claude Code can use [MCP tools](https://code.claude.com/docs/en/mcp) and [scope additional servers to individual subagents](https://code.claude.com/docs/en/sub-agents#scope-mcp-servers-to-a-subagent). A user working in Claude Code could ask it to send one review task to a local model through Spindle and use the result in the same Claude session. Claude remains the parent. The worker runs under its own permissions and usage limits.

The optional [session tool](../src/companion.rs) offers one bounded text assignment per permitted Ollama model. The general-purpose [Spindle MCP server](../src/mcp.rs) remains separate. That server can start full chats, read messages and retrieve files. It is not exposed by the session launcher.

**Allow delegation** starts empty. It grants only the chosen models, with no worker-accessible tools, file reads, account switching or automatic retries. A worker cannot grant itself new permissions. Model selection is per launch and is never synced. The current implementation supports the local Ollama service, including explicitly chosen cloud routes. Remote host selection remains future work.

## How other harnesses compare

| Harness | Publicly documented behavior | Implication for Spindle |
| --- | --- | --- |
| [T3 Code](https://github.com/pingdotgg/t3code/blob/main/docs/user/providers-claude.md) | Drives an installed Claude Code with native sign-in and separate profiles. [An adapter report](https://github.com/pingdotgg/t3code/issues/15011) describes the SDK invoking the executable. | Preserve native sign-in and separate profiles. The fact that the executable is installed locally does not settle permission for automated routing. |
| [Hermes](https://github.com/NousResearch/hermes-agent/blob/main/plugin-catalog/claude-subscription-directsdk.yaml) | An experimental plugin uses the signed-in CLI through the SDK path and checks for the installation. | Adopt the prerequisite check. Avoid account rotation or offering subscription limits as a model backend. |
| [OpenClaw](https://docs.openclaw.ai/providers/anthropic) | Labels the native CLI runtime and billing source separately and documents no silent switch from that selection to metered access. | Make the source visible. Treat unknown billing as unknown. Do not infer billing from remaining quota. |

## Where the terms draw the line

- [Consumer Terms §3](https://www.anthropic.com/legal/consumer-terms) constrain automation and account sharing. [Claude Code legal guidance](https://code.claude.com/docs/en/legal-and-compliance) explicitly permits an end user to sign in to the official unmodified binary with their own subscription. Products running Claude Code must meet applicable commercial conditions, preserve sign-in choices, and avoid credential handling, resale or intermediating user charges.
- [Agent SDK guidance](https://code.claude.com/docs/en/agent-sdk/overview) requires prior approval to offer Claude.ai login or plan limits in another product. The [Commercial Terms](https://www.anthropic.com/legal/commercial-terms) and [Service Specific Terms](https://www.anthropic.com/legal/service-specific-terms) also apply to SDK products.
- [Plan billing guidance](https://support.claude.com/en/articles/15036540-use-the-claude-agent-sdk-with-your-claude-plan) describes cases where signed-in SDK and print-mode calls count toward a subscription. [Third-party access guidance](https://support.claude.com/en/articles/13189465-log-in-to-your-claude-account) reserves discretion to charge usage credits and prohibits forcing third-party traffic onto plan limits. A successful call is no guarantee of entitlement or future billing.
- Spindle's [experimental send](../src/libraries/native.rs) uses `--print --resume`. The [Claude helper](../src/engine/cli_helpers.rs) passes assignments using `-p`. Both submit programmatically. [Usage reporting](../src/reporting/accounts.rs) is separate. Before advertising subscription-backed programmatic sends, request [written clarification from Anthropic](https://www.anthropic.com/contact-sales) for each of local user-initiated messages, background tasks, remote delegation and distribution of a channel.
