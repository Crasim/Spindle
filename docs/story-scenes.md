# Illustrating a story in Spindle

Open a conversation and choose `/story` from the slash menu. You can also submit `/story Mara climbs the lighthouse stairs` to fill in a scene. The command opens an editor. **Illustrate scene** submits one image to the ComfyUI address in Spindle's image settings. You can keep chatting while it renders.

1. Enter a title and choose **SDXL** or **FLUX.3**. You can give two stories the same title. Each has a unique key.
2. Describe the recurring characters, clothing and style in **Characters and art direction**. Put only the new action, camera angle and relevant plot details in **Next scene**. The full conversation stays out of the image prompt.
3. Choose **Illustrate scene**. Reopen `/story` in the same conversation to return to that story. Choose a take to see its saved image and original scene.
4. **Continue** uses the newest take even when browsing an older picture. **Retry latest** uses the newest take's parent and a fresh seed. Leave the scene blank to reuse its text. Retrying the opening creates a fresh visual anchor. **Branch from** uses the displayed take as the parent. A successful render appends a new take and resets the action to Continue. Clear the notes to inherit the source notes instead of replacing them.

For example, retrying take 3 after a straight sequence creates take 4 with parent 2. Branching from 1 creates 5. The next scene continues from 5. Each branch uses its own opening as a visual reference. Faces, clothing and framing can still vary.

## Storage and recovery

Spindle stores the selected story, notes, draft, job IDs, lineage and downloaded PNGs under its device data directory in `story-scenes/<workspace>/<conversation>/<story-key>/`. Keep that directory when moving the workspace. The workspace identifier is derived from its path. Moving or renaming the workspace changes the lookup. These records are local and outside the model's project folder.

ComfyUI also keeps PNGs and matching JSON records under `output/Stories/Story-<key>/`. Preserve both on the original server for future reference images. Treat the server as trusted. A random story key prevents accidental collisions and does not restrict server access. Do not put secrets in prompts.

If a connection fails, reopen the story and choose **Check saved job**. Spindle checks the original job. If the submission reply was lost, it looks for the same story key and seed in the queue and recent history. It does not resubmit an uncertain request. A failed job or a recap without a saved image leaves the draft and the previous image intact. If history and references have been removed on the server, start a new story.

## ComfyUI prerequisites

Spindle bundles the two API graphs and checks them against the server before submission. Both need LocalStoryScene and LocalSaveStoryScene. SDXL also needs its IPAdapter and vision models. FLUX.3 uses the packaged MultiGPU loaders on devices 0 and 1. The exact files and nodes are in [SDXL](../src/story/sdxl.json) and [FLUX.3](../src/story/flux3.json). Spindle installs nothing on the server.

The graphs came from the local `comfyui-story-scenes-v1.zip` handoff with SHA-256 `6b9c201c15f2672e9fa26720741a5aa71d62c550e4767eef7a2243cd5b8ec932`. Production uses their original settings. The explicitly ignored Rust live test submits six 512 × 512 trials per workflow. Run it only against an available test server by setting `SPINDLE_STORY_SERVER` and `SPINDLE_STORY_QA` to the endpoint and a dedicated local output directory, then running `cargo test --bin spindle story::tests::live -- --ignored --nocapture`. Reusing the directory resumes saved progress.
