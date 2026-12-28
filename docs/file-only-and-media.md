# File-only requests and media checks

## Limit one request

Type `/files-only` followed by the assignment in Spindle. For example, `/files-only Audit the readings in meter.csv and save a dashboard. Check the saved files.` The command is available from the slash menu. Spindle records the request with an `@files-only` prefix. You can also type that prefix directly.

Only list, read, search, create and patch are available in the workspace. Use relative paths. Spindle rejects an attempt to open the browser, run a shell, call a helper, submit a remote job, reach a service or request an exception. A block is visible in the activity record. It does not open an approval card. Review of HTML in this mode means reading source. Visual and behavioral checks require a separate request that permits them.

This limit applies to the model's tools. The selected model still receives the prompt and tool results through its configured provider. A cloud model still runs in the cloud. Existing project, sync, account, manual approval, sandbox and merge settings continue to apply. A file-only request grants no additional access. For example, a model restricted to reading cannot use this mode to gain permission to write.

A fresh request gets its own restrictions. Spindle also recognizes a few phrases, including “use only the project file tools” and “no browser”. Use the command for a precise boundary. Free-form language is not a complete permissions interface.

## What Spindle verifies

- The image tool checks decoding and visible pixel variation. If the current model already receives the first generated image, Spindle asks it to compare the result with the brief. Additional images and text-only responses carry a clear limit on what was checked.
- ComfyUI workflow downloads include a local check for supported images and WAVs up to 128 MiB. Other formats and larger downloads are marked unverified. Subject accuracy still needs a visual review.
- Speech checks each WAV for valid frame sizes, a plausible format and a changing signal. For short clips, the speak tool can compare words with an already selected and installed built-in Whisper recognizer. Its word differences are a review cue. Proper names can sound right and transcribe differently. The check never sends audio to another provider.
- A slow loopback speech request gets a bounded wait based on the passage length. After five minutes Spindle samples local load once and can allow extra time, up to twenty minutes per chunk. Connection timeout stays at ten seconds. Hosted speech keeps the five-minute limit. Waiting never submits the job again.
- A ComfyUI workflow with no explicit timeout gets up to twenty minutes initially. Spindle extends it in ten-minute increments up to one hour only while the server lists that job as running or queued. An explicit timeout takes precedence.

## Regression check

`spindle --eval --files-only --model MODEL --seed SEED --dir RUN "Read brief.txt and save the result in report.md"` uses an isolated folder and the existing Low permissions for project reads and sandbox edits. Any approval request is denied and fails the run. The final report counts approval requests. Check its recorded calls and the deliverables too. A zero count alone cannot demonstrate successful work.

The older `--workspace-only` mode deliberately asks and answers once per eligible operation, including local browser checks. Its approval count measures decisions in that test configuration. It does not estimate how many dialogs a person would see under their own trust settings.
