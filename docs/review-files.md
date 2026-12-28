# Reviewing a folder in Spindle

In the conversation's side panel, choose **Files** to browse the conversation's inputs and outputs or **Library** for the project tree. On Windows you can also use **Library → Choose folder…** to review a folder such as ComfyUI's Stories output without switching projects. **Back to project** restores the project root. Choosing a folder for review gives the model no additional access.

- Click a file to preview it while keeping the list open. The preview sits beside the list in a wide panel and below it in a narrow one.
- Use the arrow buttons or the left and right arrow keys. Keyboard shortcuts pause while typing. Navigation stays in the same folder, follows the visible order and respects the Library's filters. Chat inputs and outputs are separate.
- Selecting an image turns on **Images only**. Clear it to include other files in the sequence. When a matching JSON file is visible, **JSON** shows it and **Image** returns to the picture. Neither changes the current picture number.
- **Focus** enlarges the preview. **Split** brings the list back. **List** closes just the preview. You can also double-click the picture to switch views.
- **Open** sends a text file or document to the existing full viewer. Save or cancel pending edits first. Return to Files or Library to continue your review.

For example, if a reply produced `Stories/scene_00001_.png` and `Stories/scene_00001_.json`, a relative Markdown link to `Stories/` can open just those chat outputs. This only filters files already associated with the reply. Use the folder picker for unrelated paths.

Quick previews are read-only. They display PNG, JPEG, WebP and GIF thumbnails up to the existing image decoder limits, or the first 64 KB of UTF-8 text. HTML appears as source until you explicitly open it. Documents that can't be previewed as plain text can still use the existing document viewer. The preview doesn't run programs or load a whole folder of pictures into memory.
