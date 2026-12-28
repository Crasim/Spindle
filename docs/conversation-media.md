# Conversation illustrations and narration

The image and speak tools work in a normal conversation. Ask for one filename per scene, a stable description of the character, and the text to narrate. Spindle uses the configured image and voice services.

## Retakes

When a model repeats the path of a PNG produced during the current request, the local chat folder or sandbox copy can keep a numbered take, such as `scene1-take-2.png`. The source remains unchanged for an edit. Check the filenames in the tool results or the final file cards to see every take. A file that appears during rendering cannot be silently replaced.

Spindle counts up to three saved versions of the same PNG during one request, including the original. Giving the next take a new number such as `scene1-take-8.png` still counts toward the same allowance. Numbered scenes such as `scene01.png` and `scene-1.png` share an allowance within the same folder. A separate scene, a separate folder or a new user request starts its own count. Failed renders do not use a slot. After two retakes, Spindle tells the model to finish the remaining work. Distinct filenames unrelated to the original stem are independent. Spindle cannot tell whether two unrelated names describe the same subject.

This applies to ordinary local image calls. Existing user files, direct project edits, remote jobs, Bobbins and explicit permission requests retain their normal permission checks. The feature grants no additional access.

## Changing scenes

For a different moment, put the action and important objects early in the prompt. Keep character details and art style consistent. Vary the camera angle, subject position and surroundings. A fresh generation works well for major changes. For an edit using an earlier picture as reference, set `new_scene` to true. Spindle also recognizes a later numbered scene referencing a different scene generated in this request. Set `new_scene` to false to keep the ordinary edit behavior.

The built-in SDXL and Stable Diffusion WebUI image-to-image paths use a stronger change for a new scene. Custom workflow parameters stay under the workflow's control. A coarse visual comparison flags possible repeats of an earlier scene. It can miss repeated poses and flag intentionally similar views.

## What gets checked

- A vision-capable conversation model gets a preview of the first image. Spindle also looks for a visible, installed vision model on the local Ollama endpoint. It first describes the subject, action, key object and setting in short phrases without seeing the brief. It then compares those observations and the picture with the brief. Only fixed labels return to the conversation. A positive label needs supporting words from the corresponding observation. Repeating the subject alone cannot confirm an action. If the review runs out of output space, Spindle marks it incomplete and keeps the image. The reviewer has no tools or conversation history. It can still mistake decorations for objects or miss a detail. Further images in a batch get pixel checks only.
- Automatic voice checks use the configured offline recognizer or a local Ollama transcription model. Spindle compares the spoken request with the transcript, flags omissions and repeated names recognized inconsistently, and tolerates differences such as “bluebell” versus “blue bell”. The comparison uses the text sent to the voice tool. It cannot prove the complete original document was submitted or establish exact pronunciation.
- For short local Fish Speech jobs (up to 1,200 UTF-8 bytes), a repeated name that differs from the transcript can trigger one more synthesis. Spindle adjusts punctuation around the name while preserving the words. It only selects the new recording if the local transcript improves to a full match. Otherwise it saves the first recording. This can roughly double synthesis time. It never orders an automatic second recording from a remote speech service.
- Automatic local checks skip remote endpoints and cloud model aliases. If no eligible reviewer is available, or recognition fails or times out, the output is still saved with its limitations reported. No review model is downloaded. Local inference can take extra time and memory.

Review a finished result by opening the saved pictures, listening to the WAV and expanding the tool activity. A file count alone cannot establish that the illustrations depict the requested moments.

## When the model goes quiet

A valid tool call can arrive with no visible prose. When a supported provider instead finishes normally with neither text nor a usable call, Spindle can request one more reply for that step. The last tool result stays in place. The dispatcher checks the usual budgets and permissions again. Length cutoffs, explicit refusals and provider limits have separate handling. A second empty reply stops the step. The retry shows in the reply statistics and evaluation report. Diagnostic details include the reported finish reason, token counts and allowance when available. Spindle records whether reasoning was present without saving its contents in the retry record.
