---
name: image-generation
description: Generate pictures and assets, choose installed image models or workflows, and control aspect ratio, size, count, and transparency.
---

# Make an image

1. Call `image_models` when the current image catalog is missing or stale. Reuse a recent result from this run. Pick only an available model or a workflow for the requested task. Ask for setup only when the tool reports a missing connection or capability.
2. Put the requested subject first in `prompt`. Add the requested style, composition, colors, and text. Preserve the user's constraints. If defaults are sufficient, leave the model and workflow unset.
3. Call `image` and wait for the saved file. Use the returned filename, including any suffix. If the model can see the output, check the requested subject, composition, and text. Otherwise report that the file rendered and let the preview speak for itself.

```spindle-tool
{"name":"image","args":{"task":"new","prompt":"A full-body wild turkey, standing in profile, on a clean white studio backdrop","aspect_ratio":"4:3","path":"turkey.png"}}
```

- Translate user intent into `aspect_ratio` (for example `16:9`, `16:10`, or `4:3`) or a `width` and `height` pair. Use `count` from 1 to 4 for variants. A saved workflow may constrain its output size.
- For a transparent background, set `transparent: true` and save PNG. Use a workflow with alpha output or the built-in background-removal capability reported by the catalog. Check that the output has an alpha channel.
- For a registered workflow, use its exact name and pass only options listed in `parameters`. Leave `model` unset to keep that workflow's saved weights and encoders. Some diffusion weights require a compatible workflow.
- If the output repeats the workflow's default subject, such as a skull when the prompt asked for a turkey, check the saved workflow's active positive prompt binding. Fix the binding or choose a compatible available workflow before retrying.
