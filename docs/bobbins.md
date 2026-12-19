# Bobbins

A Bobbin is a named agent in Spindle. It has a purpose, model, instructions, avatar, permissions and history. It can follow a conversation, work through a recurring assignment, stop for an answer and bring back a result.

## Create your first Bobbin

1. Open **Bobbins → New Bobbin** in Spindle. Choose a character or start from Forge, Mallow, Orbit or Bastion. All four profiles and the 15 characters are built into Spindle.
2. Choose a connected model. Tell the Bobbin what you want to accomplish, or leave the message blank to let it ask first. Choose **Bring online and start interview**. Spindle creates the profile and starts the conversation on the selected model.
3. The Bobbin can ask about missing details one at a time. Answer in your own words, pick a suggestion or skip. Select **Draft the brief after this answer** when you have given enough detail. Tools, project reads and automatic check-ins are off for the interview. The conversation stays in Runs, separate from ordinary memory.
4. Review the proposed brief. Edit it before choosing **Save assignment** or **Save and run once**. Recurring work requires a separate schedule. Use **Messages → Talk it through…** for another interview at any time.

New built-in profiles take their default name from the avatar and their initial purpose from the opening request. **Manual setup** allows a custom name, project, access settings, memory and model before saving a draft. Saving alone starts no work. New built-in profiles start with **Remember recent work** on. Older profiles and imported templates start with recall off. Automatic check-ins require separate permission.

## Customize and share

Use **Customize appearance** for poses, artwork and sigils. **Edit role and assignments** opens the name, purpose, instructions and up to eight reusable assignments. Choose **Continue to interview** when ready.

To give someone a copy, open a saved Bobbin’s **Export** tab. Review the shared name, purpose and artwork. Include standing instructions and individual assignments only if you want to share them. **Export Bobbin…** saves a readable `.bobbin.json` file. The recipient chooses **Bobbins → Import a shared Bobbin… → Review template**, checks the contents and picks their own model and permissions.

[Creator guide and file specification](bobbin-kit/README.md) · [JSON schema](bobbin-kit/bobbin.schema.json)

## Stay in touch

**Keep nearby** puts a movable group of avatars inside Spindle on wide Chat, Notes and Projects screens. Click one to open its most important run or message it while idle. Right-click a raised hand to answer a question without leaving your current chat. The same menu offers **Messages** and **Tuck away**. Up to three avatars appear at once. The group steps aside on narrow layouts and when a drawer or detail panel is open.

| What you see | What you can do |
| --- | --- |
| Raised hand | Pick a choice, type a reply or skip in **Messages**. An answer resumes the same run and grants no additional access. Permission requests open the full run for review. |
| Open book | The Bobbin is working or using a tool. Open the run to see progress or stop it. |
| Envelope | Read a completed delivery. The profile keeps signaling it while the result chat is unread. |
| Resting | Check the label for a paused Bobbin, unavailable model or planned return time. |
| Needs review | Open the failed or interrupted run to inspect what happened. |

The **Inbox** filter groups open questions, permission requests, unread deliveries and failures. Questions come first. **Messages** shows previews of the latest six direct runs even if recall is off. **Runs** keeps the full record, including assignment results, timestamps, model and home. Use **Steer** for queued work or **Cancel run** to stop a run. An unanswered question holds later messages in the same remembered conversation. Other Bobbins and separate assignments can still progress within available capacity.

**Hand off…** on a completed result starts a message to a different Bobbin. Pick a recipient, inspect its model and access, edit the proposed text, then send. Long results start with an excerpt. Only the reviewed text goes across. The new run links to the original for you. The recipient uses its own instructions, context and permissions. Neither Bobbin gains access to the other’s notebook, files or tools through the handoff.

## Memory and access

- **Memory → Notebook** holds up to 2,000 bytes of owner-written preferences for direct messages. Save only what you want the selected model to see.
- With recall enabled, direct messages and each saved assignment have independent histories. Spindle uses bounded excerpts of up to six completed request and answer pairs per history, with less on small context windows. A reply can contain quoted evidence. Raw tool receipts, failed work and cancelled attempts are excluded. Click a history entry to review the original chat.
- **Start fresh… → Clear memory** clears the notebook and recent references while retaining the run chats. Changing model, purpose, instructions, project, tool access or recall starts a new context and pauses schedules. Review and save an inactive note again before the new model can use it. Editing an assignment resets its own history.
- By default a Bobbin can converse and ask questions. You can separately grant read access to the selected project, creation of deliverables under the run’s own `outputs/` folder and public web access. The project folder remains read-only. Workspace restrictions still apply. A run keeps the model and instructions it started with.
- **Duplicate** copies the configuration and assignment definitions with fresh memory, run history, tool grants, project binding, schedule settings and nearby visibility. Automatic check-ins start off.

## Device routes and setup

Use **Settings → Delegation and failover** to choose an ordered list of approved connections for mail or image generation. The Bobbin stays on its home computer. A delegated step runs on one executor and returns a receipt. Devices and connection grants stay local when sharing a Bobbin. See [delegating work across devices](user-guide.md#delegating-work-across-devices) for the two-device setup, privacy boundary and handling of uncertain outcomes.

Use **Setup checklist** to record the tools this Bobbin needs and check each computer. The [portable checklist](user-guide.md#portable-setup-checklist) follows a shared template. It never enables a tool or grants access.

## Time and usage

On Windows and Linux, choose **Assignments → Schedule…** to preview a one-time start or fixed repeat interval in elapsed hours or days. **Enable schedule** authorizes future runs. **Run now** submits one independently. Overdue repeats combine into one unless you choose **Skip missed runs**. An assignment can only have one active run at a time.

**Settings → Allow one automatic check-in per run** lets the model request a single return 5 minutes to 24 hours later, with a reason. This is useful for “Check whether the report has been posted yet.” You can send another message while the timer runs. At the scheduled time the original run continues under its existing access and step limits. Turning check-ins off cancels pending returns. Changing that setting pauses schedules for review. Waiting for input and avatar animation use no model time. Scheduled work, replies, check-ins and handoffs use the selected provider’s normal allowance.

**Pause after current runs** holds queued work and prevents new starts. **Pause and stop runs** cancels active work too. **Resume** returns held work to the queue. Archive stops active work, removes nearby visibility and disables schedules while keeping history.

The home is this installation. Bobbins share the Spindle engine and its concurrency limits. Timed work needs the desktop app or an already configured Spindle background runner. Android supports manual runs while active. Paired-home execution, automatic cross-device failover and a system-wide floating overlay remain future work.

## Make the avatar yours

**Appearance → Companion** offers 15 forms across Originals, Ridge, Foundry, Meadow and Night. Select a collection, then click a character. Preview the gestures at two sizes and toggle **Animate gestures** for a still pose per state. **Artwork → Use as pose sheet** adds a custom animated avatar to an existing profile. [Original artwork](../assets/bobbins/companion-prompts.md) · [New sheets and prompts](../assets/bobbins/collection-prompts.md)

Sigils are optional per Bobbin. Choose **Appearance → Show a sigil on this avatar → Design your sigil** for a corner badge. Orbit and Bastion have examples built in. Hiding the badge preserves the saved design. Compact avatars below 56 px stay clear. **Messages → Model, home and access → Reading the sigil** appears only for Bobbins using a sigil. You can also use **Sigil only**, **Character with display**, one of seven earlier shells, initials, simple presets, or uploaded or generated artwork under **Artwork**.

The border, layer geometry, role and responsibility describe the Bobbin. The top circles indicate responsibility. Set kernel, architecture, weights terms, tier and physical layers under **Model display details**. Overrides are per model. Automatic tiers use reported parameter counts where available. The legend explains the source of the tier. Run throughput and preview speed are separate. Sigil and shell avatars can be duplicated exactly, as a lineage variant with different motion, or with a new sigil.
