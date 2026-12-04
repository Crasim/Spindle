---
name: image-editing
description: Edit a source image, paint a masked area, extend the canvas, lift a background, or upscale with Spindle.
---

# Edit an image

Use `image_models` for the current task and workflow list. Select the exact compatible workflow the user requested, or use the configured default if it supports the task. Preserve the source. Use its saved path or `"attached"` when the user attached it to this turn. Save the result to a new PNG.

- `edit`: say what changes and what stays the same. Include the subject, lighting, framing, and relevant details to preserve.
- `inpaint`: pass the source and a mask the same size. White marks the area to change. For an existing transparent hole, the source may supply the mask through alpha. If a mask is needed, ask the user to paint the intended area with **Edit image**.
- `outpaint`: supply `extend` with the pixels to add on each requested side. Describe how the new scene should continue across the edge. Preserve the subject, camera perspective, color, and lighting.
- `remove_background`: use an alpha-capable workflow or the listed built-in option. `upscale`: give the source and optional `scale`; preserve content.

```spindle-tool
{"name":"image","args":{"task":"inpaint","source":"turkey.png","mask":"glasses-mask.png","prompt":"Add sunglasses aligned over the turkey’s eyes. Preserve the entire head, beak, pose, and feathers.","path":"turkey-with-glasses.png"}}
```

```spindle-tool
{"name":"image","args":{"task":"outpaint","source":"turkey.png","extend":{"right":256},"prompt":"Continue the white studio backdrop and ground shadow into the new area on the right.","path":"turkey-wide.png"}}
```

Submit one call and wait for the result. For a poor edit, adjust the mask or prompt for the visible defect, or choose a preview preset if the workflow lists one. If a requested model is incompatible, explain the catalog or validation result before substituting a different model. Report the saved output path and what you actually checked.
