# Inline visuals in Spindle

Try asking “Draw the production chain with two parallel fabricators, then chart the output of each shift.” For an illustrated reply, ask “Put the portraits beside the character bios and show the locations in a captioned gallery.”

Spindle paints these blocks in the conversation. You can mix them with Markdown paragraphs and tables. Tap **</>** to inspect or copy a block. Point at or tap the plot to inspect a measurement. Tap a pie or donut legend to select a slice. **View data** shows the exact values for a line, bar or scatter plot.

### Trends and comparisons

Use a fenced `spindle-visual` block with a title. Line charts and grouped bars use ordered categories. For a scatter plot, set `chart` to `scatter` and use numeric strings for the x coordinates. Give each series one number per label. Units are appended to the values. The readings here are fictional.

```spindle-visual
{
  "title": "Tidal station output",
  "chart": "line",
  "unit": " MW",
  "labels": ["06:00", "08:00", "10:00", "12:00", "14:00", "16:00", "18:00"],
  "series": [
    {"name":"Generated","values":[21,26,44,39,57,68,80]},
    {"name":"Consumed","values":[15,18,19,28,26,32,37]}
  ],
  "stats": [["Peak output","80 MW","good"],["Current surplus","43 MW"]],
  "note": "The second turbine came online after noon."
}
```

Use `bar` for comparisons. Use `pie` or `donut` for parts of a whole, with one nonnegative series, a positive total and at most six slices.

```spindle-visual
{"title":"Stored energy","chart":"donut","labels":["Habitat","Transport","Reserve"],"series":[{"name":"Storage","values":[38,27,35]}],"unit":" MWh"}
```

### Diagrams

Each flow entry is one stage. A nested array splits the path into parallel steps that join again at the following stage. Nodes accept a title, detail, incoming connection label (`via`) and optional icon. Available icons are `source`, `power`, `storage`, `build`, `process`, `compute`, `check`, `branch`, `time` and `file`.

```spindle-visual
{
  "title":"From ore to components",
  "flow":[
    {"title":"Iron deposit","icon":"source"},
    {"title":"Smelter","detail":"Refines ore into ingots","via":"Conveyor belt","icon":"process"},
    [
      {"title":"Fabricator A","detail":"Plates","icon":"build"},
      {"title":"Fabricator B","detail":"Rods","icon":"build"}
    ],
    {"title":"Assembly","detail":"Combines plates and rods","icon":"check"}
  ]
}
```

For a freeform illustration, use a separate `svg` fence. Give it a viewBox, a background and contrasting colors. Supported shapes include rectangles, circles, ellipses, lines, polylines, convex polygons and text. Group shared fill and stroke attributes with `g`. Use numeric coordinates and hex colors. Keep labels short for phones. Scripts, references, CSS, transformations and path commands are unsupported. Unsupported blocks stay available as code.

```svg
<svg viewBox="0 0 520 300">
  <title>The tide gate</title>
  <desc>Align the three gold markers with the opening at the top.</desc>
  <rect width="520" height="300" rx="14" fill="#102936"/>
  <g fill="#214a58" stroke="#74cfc6" stroke-width="2">
    <circle cx="260" cy="157" r="124"/>
    <circle cx="260" cy="157" r="94" fill="#193e4b"/>
    <circle cx="260" cy="157" r="65"/>
    <circle cx="260" cy="157" r="39" fill="#102936"/>
  </g>
  <g fill="#ffd17b">
    <polygon points="250,24 260,9 270,24"/>
    <circle cx="260" cy="48" r="9"/>
    <polygon points="340,147 350,157 340,167 330,157"/>
    <rect x="253" y="202" width="14" height="14" rx="3"/>
  </g>
  <g fill="none" stroke="#a0f5df" stroke-width="3">
    <polygon points="260,131 282,171 238,171"/>
    <circle cx="151" cy="157" r="8"/>
    <circle cx="260" cy="77" r="7"/>
    <polygon points="208,150 215,157 208,164 201,157"/>
    <polyline points="362,160 369,151 376,160"/>
  </g>
</svg>
```

### Readouts

Meters accept percentages from 0 to 100. Rows and statistics accept a label, a value and an optional tone (`good`, `warn` or `bad`). These fields also work beneath charts, flows and galleries.

```spindle-visual
{
  "title":"Transit diagnostics",
  "meters":[["Energy reserves",24,"warn"]],
  "rows":[["Beacon","Offline","warn"],["Pressure seal","Intact","good"],["Transit rail","Locked","bad"]]
}
```

### Images and galleries

For a single image use `![Caption](lantern.png)` on its own line. Use `profiles` for portraits with text alongside them and `gallery` for captioned images that stack on narrow screens. Tapping an image opens its preview. Files remain available from the reply's file actions.

```spindle-visual
{
  "title":"Station crew",
  "profiles":[
    {"image":"lantern.png","title":"Lantern","detail":"Guides the night shift through the flooded passage."},
    {"image":"skiff.png","title":"Skiff","detail":"Carries spare parts between the two turbine halls."}
  ]
}
```

```spindle-visual
{"title":"Field team","gallery":[{"image":"lantern.png","title":"Lantern","detail":"Navigation"},{"image":"skiff.png","title":"Skiff","detail":"Transport"}]}
```

Replace the example filenames with images saved in this conversation. To place a picture attached to the prompt being answered, use `![Caption](attachment:1)` or set `"image":"attachment:1"` in a profile or gallery. Pictures are numbered from 1 to 4 in attachment order. These references cannot reach into earlier messages.

Spindle uses the existing image service for new artwork. The renderer displays PNG, JPEG, WebP and GIF previews from local conversation outputs. It never fetches remote images. An unavailable image keeps its caption. If a conversation syncs without its image files, the illustrations and charts encoded in the message still work.

### Limits

Each visual block can contain up to 48 KiB of source. Charts accept up to six series and 128 labels, with up to 96 bars. Flows accept 18 stages and up to four branches per stage. Image cards accept 12 pictures. Drawings accept 256 shapes. Oversized or malformed blocks fall back to their source.
