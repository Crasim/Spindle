# Conversation illustrations and narration

The image and speak tools work in a normal conversation. Ask for one filename per scene, a stable description of the character, and the text to narrate. Spindle uses the configured image and voice services.

## Retakes

When a model repeats the path of a PNG produced during the current request, the local chat folder or sandbox copy can keep a numbered take, such as `scene1-take-2.png`. The source remains unchanged for an edit. Check the filenames in the tool results or the final file cards to see every take. A file that appears during rendering cannot be silently replaced.

Each image can have two automatic retakes during one request. After that Spindle keeps the existing versions and directs the model to finish the remaining work. A different scene has its own allowance. For intentional variations, request distinct filenames.

This applies to ordinary local image calls. Existing user files, direct project edits, remote jobs, Bobbins and explicit permission requests retain their normal permission checks. The feature grants no additional access.

## Changing scenes

For a different moment, put the action and important objects early in the prompt. Keep character details and art style consistent. Vary the camera angle, subject position and surroundings. A fresh generation works well for major changes. For an edit using an earlier picture as reference, set `new_scene` to true. Spindle also recognizes a later numbered scene referencing a different scene generated in this request. Set `new_scene` to false to keep the ordinary edit behavior.

The built-in SDXL and Stable Diffusion WebUI image-to-image paths use a stronger change for a new scene. Custom workflow parameters stay under the workflow's control. A coarse visual comparison flags possible repeats of an earlier scene. It can miss repeated poses and flag intentionally similar views.

## What gets checked

- A vision-capable conversation model gets a preview of the first image. Otherwise, Spindle looks for a visible, installed vision model on the local Ollama endpoint. The local check receives a thumbnail and the image brief. It has no tools or conversation history. Only constrained labels for subject, action, key object and setting return to the conversation. They are estimates. Further images in a batch get pixel checks only.
- Automatic voice checks use the configured offline recognizer or a local Ollama transcription model. Spindle compares the spoken request with the transcript, flags omissions and repeated names recognized inconsistently, and tolerates differences such as “bluebell” versus “blue bell”. The comparison uses the text sent to the voice tool. It cannot prove the complete original document was submitted or establish exact pronunciation.
- Automatic local checks skip remote endpoints and cloud model aliases. If no eligible reviewer is available, or recognition fails or times out, the output is still saved with its limitations reported. No review model is downloaded. Local inference can take extra time and memory.

Review a finished result by opening the saved pictures, listening to the WAV and expanding the tool activity. A file count alone cannot establish that the illustrations depict the requested moments.
