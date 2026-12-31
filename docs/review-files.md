# Reviewing a folder in Spindle

In the conversation's side panel, choose **Files** to browse the conversation's inputs and outputs or **Library** for the project tree. On Windows you can also use **Library → Choose folder…** to review a folder such as ComfyUI's Stories output without switching projects. **Back to project** restores the project root. Choosing a folder for review gives the model no additional access.

- Click a file to preview it while keeping the list open. The preview sits beside the list in a wide panel and below it in a narrow one.
- Select a file and use the arrows or the left and right arrow keys. Keyboard shortcuts pause while typing. Selecting a CFG file steps through CFG files, a GLB through GLB files, and so on. Choose another extension in the type menu or **All files** for a mixed sequence. **Loop** wraps around at either end.
- Turn on **Subfolders** to step across the selected Library root, including collapsed directories. Search and changed-only filters still apply. In Files the scope is the current chat or the linked output folder. Chat inputs and outputs stay separate.
- Selecting a picture chooses **Images**. Use the type menu to narrow the list to PNG or JPG. **JSON** shows the matching file from the same folder. **Image** returns to the picture without changing its position.
- **Expand** fills the available desktop area. **Restore** returns to the previous width. Drag the divider between the list and preview, double-click it to reset the split, or use **Layout** to stack the panes. Side-by-side view needs at least 570 px.
- **Focus** enlarges the preview. **Split** brings the list back. **List** closes just the preview. You can also double-click the picture to switch views.
- **Open** sends a text file or document to the existing full viewer. Save or cancel pending edits first. Return to Files or Library to continue your review.

For example, if a reply produced `Stories/scene_00001_.png` and `Stories/scene_00001_.json`, a relative Markdown link to `Stories/` can open just those chat outputs. This only filters files already associated with the reply. Use the folder picker for unrelated paths.

## Game assets and logs

For example, open the game root in Library, select a log under captures and turn on **Subfolders**. Use the type menu to move from logs to scripts or shaders without navigating back up the tree. The preview highlights log levels, configuration keys, GDScript, shaders, JSON and common source files. Long logs show the last 64 KiB with **Start** and **End** controls. Other text previews show the first 64 KiB. Spindle reads UTF-8 and BOM-marked UTF-16 and can fall back to Windows-1252 for legacy text. Binary logs show file details and header bytes.

## 3D viewer

Open **Library → 3D models** to step through all matching formats across subfolders. The count reflects filenames, including files that might contain unsupported data. Click a file in the ordinary list to start with just its extension. Use **←** and **→** to review the selection, **Focus** for a larger preview and **View** to inspect a face from a fixed direction. Drag to orbit, scroll or use **+** and **−** to zoom, and double-click to reset.

| File | What you can inspect |
| --- | --- |
| GLB and glTF 2.0 | Static triangle geometry with transforms and base colors. Embedded PNG and JPEG base colors use float UVs. JSON glTF can use base64 geometry or adjacent regular `.bin` buffers. |
| FBX and OBJ | Static instances, polygon triangulation and available base colors. External materials and texture files stay unloaded. |
| PLY | ASCII and little-endian binary polygon meshes with simple vertex attributes. Point clouds are unsupported. |
| Godot 4 binary SCN and RES | A subset of embedded ArrayMesh and PackedScene data, including near-detail meshes, vertex colors and embedded RGB or RGBA albedo textures. |
| STL and 3MF | ASCII or binary STL and basic 3MF builds with local mesh components. Z is vertical. X, Y and Z give the original bounding box. Check STL units in your slicer. A 3MF build uses its declared unit or defaults to millimeters. |

For Unreal packages, Unity prefabs, Blender project files or procedural game content, ask for a static GLB or FBX export alongside the source. If the current file list includes both `Gate.uasset` and `Gate.fbx` in the same folder, selecting the package offers **View matching FBX**. Spindle matches the file name only. Check that the export is current.

The viewer skips animation, rigging, shader programs and compressed glTF primitives. It never launches an editor or executes project code. Per-file limits are 96 MiB and 600,000 triangles. Other limits apply to compressed resources and textures.

For prints, see [Autodesk’s STL scale guidance](https://help.autodesk.com/view/fusion360/ENU/?caas=caas%2Fsfdcarticles%2Fsfdcarticles%2FSTL-files-exported-from-Fusion-360-are-scaled-down-in-3d-printing-software.html) and [the 3MF core specification](https://3mf.io/wp-content/uploads/sites/55/2025/02/3MF_Core_Specification_v1.3.0.pdf#page=12).

See the [Unreal glTF exporter](https://dev.epicgames.com/documentation/en-us/unreal-engine/how-the-gltf-exporter-handles-unreal-engine-content), [Unity asset types](https://docs.unity3d.com/es/current/Manual/AssetTypes.html), [Blender export options](https://docs.blender.org/manual/en/latest/files/import_export/index.html) and [Godot model formats](https://docs.godotengine.org/en/latest/tutorials/assets_pipeline/importing_3d_scenes/available_formats.html) for exchange workflows.

### Show models from a reply

Choose **Observer** under **Settings › Models › Trust** for a filename-only search. The `find_3d` tool discovers supported file extensions recursively and reports folder counts. It skips hidden folders, links and dependency caches. A partial scan is marked so the model can narrow its search. Discovery does not load geometry or confirm that a file renders.

For other files, `present_file` adds a local viewer link to an image, document or diagram. Spindle supports simple SVG drawings and Spindle diagram JSON saved as `.diagram`. Large or unsupported diagrams show their source. Active HTML previews require separate access. The model receives confirmation of the link without the file contents.

Ask the model to “Show me the 3D models in the fittings folder.” The read-only `present_3d` tool accepts a relative file path or a folder containing up to 128 model files directly inside it. For example, `{"name":"present_3d","args":{"path":"fittings"}}`. The model receives a count. It cannot verify the rendered appearance from that count.

Choose **View 3D** on the reply. For a group, **This reply** cycles just those files. Choose **3D models** to widen the selection. Presentations store relative references, so reopening shows the current files. Another device needs its own matching files or file sync. The tool never enables sync or changes project access.

Quick previews are read-only. HTML appears as source until explicitly opened. The preview never runs project programs. The library skips private Spindle directories, version control internals and generated dependency trees. See [the user guide](user-guide.md) for the full document viewer.
