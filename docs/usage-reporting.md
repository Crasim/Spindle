# Usage reporting in Spindle

Open **Misc → Usage** in the sidebar or use `/usage`. Choose **Limits** to see how much of a subscription is left, **Tokens** to see where Spindle spent tokens, or **Cost** to review charges and estimates.

## What the numbers mean

| View | Source | Coverage |
| --- | --- | --- |
| Limits | Codex account service and Claude subscription usage through the signed-in CLIs | Provider-reported utilization and reset times for that account, including activity from other apps or computers in the same allowance |
| Account token history | Codex account usage when the installed version and plan provide it | Up to 92 daily buckets and a lifetime total when available. A quota percentage alone cannot identify which chat used it. |
| Tokens | Spindle inference records, optional paired summaries or one selected local history | Hourly or daily totals, model breakdowns, cache reads and writes, reasoning within output, helpers and protocol retries where known |
| Cost | Reported amounts, configured model rates and manual reporting prices | Estimates are API equivalents. Unpriced records stay visible. The dashboard never grants permission to spend. |

On first opening **Usage** on desktop, Spindle looks for installed Codex and Claude executables. Each account check has its own switch. Sign in with the appropriate CLI on this device and select **Refresh** if a login is missing. Spindle sends control requests without submitting a model prompt. The CLIs handle authentication. Spindle retains the reading and a derived account identifier, without storing the raw replies or email in the report.

Spindle checks enabled sources every five minutes while the desktop is active, and on returning to the app after a minute since the last check. Manual refreshes within ten seconds of a check are coalesced. A failed check, expired reset or old reading is marked stale. The last known values remain visible. API response headers, including possible throughput limits, appear separately. Account budgets and the household reserve continue to use their own enforcement checks.

For example, if another client uses 25 percentage points of the same weekly allowance, the next provider reading reflects that change once the provider updates. No file sync is needed. Spindle cannot attribute those points to a project from the percentage alone. Different accounts, organizations or separate API billing pools can have independent limits.

## Find the busiest projects

Open **Usage → Limits** to see the six biggest users of tokens on this device over seven days. Switch between **Projects** and **Threads** or pick a provider. The plan and API budget menus beside the message box show the same ranking for the active provider. Select a project to see its threads, then a thread to see its activity by time and model. **See full project usage** opens the complete list.

The percentages divide each row by **all tracked tokens in the selection**, including rows outside the top six. A project using 40% of the recorded tokens might consume a different share of a subscription. The provider measures account limits separately. The seven days follow the dashboard’s UTC day boundaries and can differ from a plan’s reset window.

Under **Tokens** or **Cost**, change the date range, provider, model or device to recalculate the ranking. Cost shares combine reported amounts and API-equivalent estimates for priced calls. Project membership follows each thread’s current folder. **No project** covers standalone threads. **Unattributed** includes calls without a matching local thread and totals shared by other devices. External history summaries have no local thread breakdown.

## Detail and privacy

- **Local activity** starts with the new reporting ledger. Existing conversation and project analytics remain available. Filter by time, provider, model, device, local project or chat. Daily bars use UTC boundaries. The local ledger keeps about 92 days of hourly summaries and graphs up to 90 days.
- **Reporting prices** under Cost lets you set input, cache read, cache write and output rates in USD per million tokens. Unpriced rows can then be valued. Already priced local rows retain their recorded amounts. These settings do not change provider billing or budget policy.
- **History sources and device sharing** lets you opt in separately to Codex, Claude Code, OpenCode or Hermes history on this desktop. The isolated reader requires Python 3.11+. It reads supported local logs or databases and keeps usage summaries. It does not import conversations. JSONL cursors are rebuilt on restart. Choose a history in the source selector to avoid counting a CLI call again in Spindle. A missing field is shown as a dash where unavailable.
- **Share usage with paired devices** is off by default. Enable it on participating devices to display peer summaries in the existing encrypted pool. Sharing publishes daily Spindle counts and costs by model, plus subscription windows and a pool-specific account identifier. The freshest reading wins for a matched account. External history, account token history, project paths, chat IDs and prompts stay out of usage summaries. A relay call is recorded on its execution host. Turning sharing off withdraws the active listing on the next sync. Previously shared copies can remain. Android can display paired readings without installing either desktop CLI.

## Implementation checks

The five synthetic importer examples below now each report 1,050 tokens. The history tests exercise partial appends, overlapping snapshots, repeated IDs, duplicate files, rewrites and read-only SQLite sources. The opt-in live Rust test `reporting::tests::live_dashboard_refresh` queries both signed-in clients and checks persistence without sending inference prompts. The local Codex client provided weekly utilization and 92 daily buckets. Claude provided five-hour and weekly utilization. No personal transcript scan was used for verification.

---

## Original feasibility review

The following design notes compare [T3 Code e90402d9](https://github.com/pingdotgg/t3code/blob/e90402d94a61df5e6acc55b696880f258803380a/docs/user/usage.md) with Spindle before implementation at `4963e00`. The examples and gaps below describe that baseline. The guide above describes the implemented behavior.

**Recommendation.** Build one Usage view with **Limits**, **Tokens** and **Cost**. Keep the compact charts on project pages and in conversation settings. Link the existing plan ring to the corresponding account. Prioritize the limit that protects family use and make the data source visible. The collection and reporting can run locally in Spindle without a hosted service.

### Original import discrepancies

I ran five synthetic transcripts through Spindle's current [importer](../src/pylib/spindle_migrate.py#L252-L282). Each describes one response with 1,000 input tokens and 50 output tokens. The expected totals come from the fixture fields and provider conventions. The comparison did not execute T3.

| Fixture | Imported input | Imported output | Imported total | Expected |
| --- | ---: | ---: | ---: | ---: |
| Claude Code, final block | 100 | 50 | 150 | 1,050 |
| Claude Code, two blocks for one request | 200 | 60 | 260 | 1,050 |
| Codex, cumulative snapshot | 1,000 | 50 | 1,050 | 1,050 |
| Codex, per-response record alone | — | — | Unknown | 1,050 |
| Codex, both records | 1,000 | 50 | 1,050 | 1,050 |

- **Claude** reports [separate input categories](https://platform.claude.com/docs/en/build-with-claude/prompt-caching). The first example has 100 fresh input, 800 cache reads, 100 cache writes and 50 output. In the second example the output progresses from 10 to 50 for the same message. Spindle adds both snapshots and drops both cache fields. [T3 identifies repeated blocks](https://github.com/pingdotgg/t3code/blob/e90402d94a61df5e6acc55b696880f258803380a/apps/server/src/provider/Drivers/claudeUsage.ts#L19-L56) and [merges counts per category](https://github.com/pingdotgg/t3code/blob/e90402d94a61df5e6acc55b696880f258803380a/apps/server/src/usage/usageAggregation.ts#L397-L441).
- **Codex** includes 800 cached tokens in the 1,000 input tokens and 20 reasoning tokens in the 50 output tokens in this example. Spindle [retains the last cumulative total](../src/pylib/spindle_migrate.py#L124-L158). T3 [reads per-response usage](https://github.com/pingdotgg/t3code/blob/e90402d94a61df5e6acc55b696880f258803380a/apps/server/src/provider/Drivers/codexUsage.ts#L262-L304) and reconciles older cumulative formats. Adding both would double the result.
- **Live collection has related gaps.** [Spindle's CLI helpers](../src/engine/cli_helpers.rs#L390-L393) keep only input and output and default missing values to zero. The [streaming provider parser](../src/providers.rs#L992-L1010) captures Claude cache reads separately, but the [chart](../src/project_usage.rs#L168-L176) assumes reads are included in input and caps them there. The [price calculation](../src/engine.rs#L282-L309) uses two rates. Correcting the importer alone will leave current chats inconsistent.

## How T3 gets the numbers

| Question | T3 approach | Spindle approach |
| --- | --- | --- |
| What was used? | With [per-agent permission](https://github.com/pingdotgg/t3code/blob/e90402d94a61df5e6acc55b696880f258803380a/docs/user/usage.md), read supported local transcripts and provider stores. [Verify file identity and earlier bytes before resuming](https://github.com/pingdotgg/t3code/blob/e90402d94a61df5e6acc55b696880f258803380a/apps/server/src/usage/usageTranscriptReader.ts#L517-L645). Cache parsed records and summaries. T3 retains scanned usage for 92 days by default and displays up to 90. | Record each Spindle attempt at [inference reconciliation](../src/engine.rs#L252-L310). Offer an independent, one-time **Include usage history** switch per external source and device. Read only approved roots. Keep usage metadata without importing chats or retaining text. |
| How much subscription capacity is left? | Codex uses an [App Server account read](https://github.com/pingdotgg/t3code/blob/e90402d94a61df5e6acc55b696880f258803380a/apps/server/src/provider/CodexProvider.ts#L797-L811) and [live updates](https://github.com/pingdotgg/t3code/blob/e90402d94a61df5e6acc55b696880f258803380a/apps/server/src/orchestration-v2/Adapters/CodexAdapter.ts#L6497-L6550). Claude uses an [experimental SDK usage query](https://github.com/pingdotgg/t3code/blob/e90402d94a61df5e6acc55b696880f258803380a/apps/server/src/provider/ClaudeProvider.ts#L698-L728) and [live rate-limit events](https://github.com/pingdotgg/t3code/blob/e90402d94a61df5e6acc55b696880f258803380a/apps/server/src/orchestration-v2/Adapters/ClaudeAdapter.ts#L13866-L13892). | Reuse [Ollama usage, balance and provider headers](../src/usage.rs#L122-L236). Add supported account checks to the existing connections. Keep API throughput, subscription windows, API credit and local budgets separate. Report source, exact account, last success and reset if available. |
| What would it cost? | [T3 pricing](https://github.com/pingdotgg/t3code/blob/e90402d94a61df5e6acc55b696880f258803380a/apps/server/src/usage/usagePricing.ts#L548-L606) distinguishes provider-reported, model-priced and unpriced records. It uses [cached LiteLLM rates](https://github.com/pingdotgg/t3code/blob/e90402d94a61df5e6acc55b696880f258803380a/apps/server/src/usage/UsageService.ts#L98-L105) and supports overrides. Cache savings can be partial. | Show **Reported cost**, **API-equivalent estimate**, **Unpriced** and priced coverage. Track cache reads, writes, output and applicable rate tiers. Keep original model IDs and rate versions. Never subtract hypothetical API cost from subscription capacity. |
| How do multiple computers count? | [T3 reconciles history sources](https://github.com/pingdotgg/t3code/blob/e90402d94a61df5e6acc55b696880f258803380a/packages/shared/src/usageMerge.ts#L204-L250) separately from [matching account snapshots](https://github.com/pingdotgg/t3code/blob/e90402d94a61df5e6acc55b696880f258803380a/packages/shared/src/usageLimits.ts#L296-L337). The same subscription can appear on several machines. | Count a job at its executing device. Keep stable request IDs through sync, fork and reimport. Share small, versioned summaries over authorized peer sync only if enabled. Use the newest trustworthy reading per account and window. Show ambiguous matches separately. |
| Where do the graphs come from? | [Time buckets](https://github.com/pingdotgg/t3code/blob/e90402d94a61df5e6acc55b696880f258803380a/packages/contracts/src/usage.ts#L36-L83) group token categories, sessions and cost by model and provider. The app offers 24-hour, 7-day, 30-day and 90-day views. | Preserve [project and thread attribution](../src/project_usage.rs#L44-L113) and [run, helper and retry details](../src/engine/run_limits.rs#L406-L432). Add daily and hourly totals. The [short activity and spend logs](../src/meter.rs#L140-L166) alone cannot reconstruct 90 days. |

## What I would show

**Limits** opens on the current account. Example with a 15% household reserve and a session reset in 42 minutes. The bars show capacity in five percentage point increments. These numbers are illustrative.

```text
Session   ██████████████░░░▒▒▒   70% used   15% above reserve   15% protected
Weekly    ███████████░░░░░░▒▒▒   55% used   30% above reserve   15% protected
```

The tightest reported window leaves **15 percentage points above the reserve**. Show both reset times. Resetting one window might leave the other one binding. Do not convert percentage points into a promised number of prompts. Concurrent use outside Spindle can consume capacity after the last check.

**Tokens** shows a stacked hourly or daily chart with numeric legends for fresh input, cache reads, cache writes and output. Reasoning appears as an output detail where included. Provide account, model, device, project and conversation filters. Show helper calls and retries within the parent run, with an option to break them out. Label outside activity without a trustworthy project match as **Unassigned**. A missing counter stays unknown. Show how many requests reported totals.

**Cost** shows reported charges and equivalent API value separately, with cache savings and pricing coverage. For a local model with no configured price, report tokens and runtime. A missing price is different from a known zero charge.

## Delivery order and checks

1. **Make the numbers trustworthy.** Normalize at each provider boundary, then save one local usage record per attempt with source, original provider ID, account reference where verified, model, UTC time, device, optional project/chat/run, request identity, outcome and optional counters. Keep provider-reported numbers separate from internal estimates used to manage context and runs. Check all five fixtures, an interrupted stream, a retry and a helper. A second scan must be idempotent.
2. **Ship Limits and Tokens using existing sources.** The plan ring and project charts open the same filtered view. Reuse the [household guard](../src/providers/household.rs#L59-L82). A stale or missing reading may appear with a warning but cannot authorize protected work. The [Codex CLI restriction](../src/engine/cli_helpers.rs#L131) stays until the exact signed-in account can be verified. Keep a separate refresh time for each source. Opening a report must never send a model prompt.
3. **Extend coverage and add Cost.** Start with opt-in Codex and Claude history, followed by OpenCode and Hermes where counters exist. Reuse existing integrations within the executable. No sidecar is required for local reporting. A provider-specific query that requires an unavailable tool must say so. Use cached prices and local overrides. Report source errors and the earliest reliable date.
4. **Add device summaries through existing sync.** Scope sharing separately from conversation invitations. Keep prompts, paths, secrets and raw transcripts local. For the same originating source and time bucket, replace older revisions. Use exact request identities for overlaps, keep uncertain sources separate and never count a synced display copy as new consumption. A laptop that was offline should still show the last collected numbers with their age. Check a delegated run, a duplicated history folder and a single subscription on two devices. Verify no new idle poll per project or conversation.

### Baseline verification before implementation

The existing 17 focused Rust tests and six Python importer tests passed. Three of the five additional synthetic cases exposed missing or incorrect counts. The standalone comparison is a local QA aid in `artifacts/qa/usage-reporting-probe.py`. It creates temporary JSONL files and calls the shipped importer. No real CLI invocation, provider request, account sign-in or personal history scan was used. Exact subscription coverage still needs an authorized live check per provider and runtime.
