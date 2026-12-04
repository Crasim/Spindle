# User-triggered verification and repair

## Using Verify and repair

Choose **Verify and repair** beside an assistant response to recheck that result in the same chat. In **Response settings**, the same action prepares a request you can edit before sending. You can also type `/verify` followed by the failing behavior, or reply **“still broken”**. Describe the action you took and what you saw when you have those details.

Spindle uses the chat’s selected model, workspace, tool approvals and step budget. To escalate, select another model in that chat and send the remaining failure. Ordinary implementation requests also ask the model to test each changed behavior. In a repair, expand the work steps to inspect the actual calls and results. **Repair open** means Spindle has no passing check for the current attempt. A browser check can cover clicking, typing or moving a game character. A clean page load covers startup.

The [game acceptance test](../tests/verify-pickup.ps1) runs three messages in one chat with a synthetic game. It defaults to local Inkling 2 Mini and escalates the final message to Inkling 2 Small through Ollama Cloud. The independent assertion script stays outside the game's workspace.

## Design and remaining coverage

A user report can reopen a completed step even when every tool exited successfully. “It still freezes after I restart” is evidence that the prior checks missed an outcome. The following design includes platform adapters and recovery work beyond the initial implementation.

## How the user triggers it

- Put **Verify and repair** in the response actions and in the composer's existing Response settings for the next request. It starts a deeper check in the same chat. Show which result it applies to, what will be tested, and any proposed handoff. It works with models that expose no reasoning slider.
- Treat a clear follow-up such as “same issue on my tablet” like the button. Reuse the user's words, screenshots, project, artifact revision and available device details. Ask a focused question only when the missing information would change the reproduction and Spindle cannot obtain it within its permissions.
- Reopen the affected acceptance check. Keep the earlier evidence with its revision. The same symptom after another claimed fix belongs to the existing incident. A different defect gets a linked check and preserves the first as a regression test. An ambiguous “still broken” following several outputs can offer a short choice of targets.
- Show one expandable chat entry with the failing behavior, steps attempted, target, evidence and remaining gaps. Repeated reports of the same failure can offer a specialist immediately. Selecting **Verify and repair** requests deeper work under the current model and limits. The recovery preference governs model handoffs. Device selection and project permissions still govern where files and test jobs may go.

## The loop on an ordinary task

For a small change, one observable check can be enough. For a larger task, split the requested behavior into independently testable pieces before editing. Give each piece an expected outcome, target and usable test. The [conversation checklist](../src/plan.rs) is a starting point for these steps. A model marking a checkbox is a progress update; the engine should link verification status to the actual test result.

1. **Reproduce or establish the baseline.** For a reported bug, run the user's sequence against the affected revision, viewport and input method where available. Preserve the first failing observation. A green automated test and a contrary user report can both be accurate if they used different conditions. Record **Could not reproduce** when appropriate and keep the issue open.
2. **Change one piece and exercise it.** Run against the staged files or artifact that the user will receive. Collect exit status, assertions and relevant logs, plus screenshots or input traces for interactive behavior. For subjective outcomes use a human review or a clearly identified rubric.
3. **Use the result.** A failed check with new evidence feeds the next repair. A pass advances to the next piece. Unchanged evidence and a repeated attempt invoke the [recovery policy](recovery-controls.md). Each loop consumes the same task budget, honors Stop and approvals, and resumes only within the current scope.
4. **Integrate and report.** Rerun the reported failure, affected neighboring checks and one end-to-end path on the assembled artifact. Show **Verified**, **Failed**, **Could not reproduce**, or **Untested on target** per outcome. The word “fixed” needs evidence for the reported behavior.

These loops belong in normal build and repair requests. `/goal` can extend the objective across turns. Neither `/goal` nor proactive prompt enhancement should be a prerequisite for running checks. A simple question or a prose-only reply does not need a build loop.

## What a game playtest should do

For a request with movement, collisions, scoring, pause and restart, drive each feature through player input. Use a fixed seed or a small fixture to reach rare states, record the input sequence, and check visible state or independent assertions. Then play a short combined sequence. For example, pause while moving, verify the position and score stay still, resume, collide, restart, and verify the score resets **and** the next movement input works. A screenshot helps diagnose a frozen game; the before-and-after input and state establish whether it moved. On a touch target, repeat the relevant sequence with touch at the requested viewport.

Keep the failing sequence across repairs. A correction that fixes restart while breaking pause should reopen pause before delivery. Use the normal input path for the acceptance test. A test hook can set up the board, but assigning the expected score directly cannot verify scoring.

## Tool coverage and the gaps to close

Give the model a capability inventory per authorized device. Track **build**, **run**, **test**, **drive input** and **capture evidence** separately, with the runner, target OS/architecture, toolchain version and last successful probe. Use project manifests, lockfiles, wrappers and existing test scripts to select a command. Offer a permitted setup or execution device when a capability is missing. Bind results to the sandbox revision, build artifact identity and actual execution target.

| Target | Existing starting point | Required acceptance before advertising coverage |
| --- | --- | --- |
| Browser apps and games | The [browser check](../src/browser.rs) runs local-page scripts, reports console and request failures, and captures a screenshot. | Replay keyboard, pointer and touch sequences across multiple steps and viewports. A known-broken mechanic must fail its check even when the page loads cleanly. |
| Python, JS and TypeScript | The [tool interface](../src/tools.rs) offers sandboxed Python unittest. Spindle also documents installed CLI execution. | Discover existing unittest/pytest and package-manager build/test scripts separately. Run a failing assertion and a passing repair from the staged project. Record browser checks separately from JS unit tests. |
| Rust, C and C++ | The [native runner](../src/native.rs) supports source builds and binary smoke tests. | Exercise Cargo workspaces and CMake/CTest projects with fixtures for build failure, runtime failure and passing tests. Test GUI behavior separately from a successful process exit. |
| Go, Java/Kotlin and .NET | Approved shell and installed-tool paths can invoke available toolchains. | Add project-aware probes for Go modules, Gradle/Maven and .NET solutions. Verify dependency resolution under the configured network policy, build, test discovery and failure propagation. Zero discovered tests is a separate result. |
| Linux targets | Spindle supports Linux native work and [explicit remote job targets](computer-use.md). | Run the produced artifact on an authorized Linux target of the requested architecture. Report distribution, architecture and display backend when relevant. A Windows build or a cross-compile covers only its build step. |
| Android apps and games | The [Android builder](../src/android_apk.rs) supports a constrained Java APK profile. Projects can also have their own Gradle wrapper. | Build the project, then install the exact APK on an authorized disposable emulator or test device. Launch, drive touch/Back and relevant lifecycle transitions, capture logs and screenshots, and verify behavior. Keep build-only results visible if no device is available. |

**Windows spot check during this review.** Three existing tests passed using the local Spindle test binary. One loaded relative assets, clicked Start and followed a link. One observed a missing resource, runtime and interaction-script errors, and a PNG screenshot. One compiled and ran a multi-file Rust fixture in Spindle's sandbox. These checks cover those specific paths. Linux execution, Android device interaction and the additional language adapters remain unverified in this review.

## Rollout and release checks

1. Ship the same-chat trigger and evidence-backed check states. Exercise a plain chat request with enhancements off, a user reopening a falsely green result, two related defects and a report against an older delivered artifact. None should require a new thread or a goal.
2. Pilot the bounded loop with one browser game and one project test suite. Deliberately inject a defect that passes startup and fails only after player input. Require a failing reproduction, a repaired passing run, preserved neighboring behavior and a useful report when the target is unavailable.
3. Add language and target adapters incrementally. Run known-good and deliberately broken projects through the same model-facing entry points used in chat. Advertise only the operations exercised on each platform. Include duplicate reports, cancellation, unreachable remote workers and stale build artifacts in release checks.
