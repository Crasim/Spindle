---
name: comfyui-workflows
description: Inspect ComfyUI node and model catalogs, validate an API workflow, run it, and recover from graph errors.
---

# Run a ComfyUI workflow

Use `image` for a registered image workflow. Use `comfyui` for custom graphs, video, audio, or 3D where the tool is offered. Work with the configured server unless the user requested another one. Let Spindle present the workflow and any uploads for approval.

1. For a new graph, call `comfyui` with `action: "nodes"` and `search`, then use `names` for the exact installed node types and inputs. Use `action: "models"` to find model folders and weights. `checkpoints`, `diffusion_models`, `text_encoders`, and `vae` are different roles. Preserve the loader, encoder, and VAE combination of a working graph.
2. Prefer an existing workspace workflow. Use API-format nodes with `class_type` and `inputs`, and refer to an output as `["node-id", output-index]`. Include a compatible save node. Check that the active sampler or edit node receives the new prompt rather than a template value.
3. Pass referenced workspace files by name in `inputs`. In the graph, use a whole value such as `"{{input:ref}}"` to refer to the uploaded file. Use only files needed for the requested work.

```spindle-tool
{"name":"comfyui","args":{"action":"run","workflow":"workflows/edit-photo.json","inputs":{"ref":"photo.png"},"save":"comfyui"}}
```

When validation names a missing node, weight, or socket, inspect that exact item and repair the graph before retrying. Wait for the completed result and return the paths Spindle saved.

[ComfyUI server documentation](https://docs.comfy.org/development/comfyui-server/comms_routes)
