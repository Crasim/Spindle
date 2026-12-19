# Spindle Bobbin creator guide

**Template format 1 · December 2026**

[User guide](../bobbins.md) · [JSON schema](bobbin.schema.json) · [Mallow pose sheet](../../assets/bobbins/mallow.png)

Create a Bobbin in Spindle. Characters, starter profiles, the appearance editor and the interview ship in the executable. You only need a template file when sharing a copy.

## Make one without code

1. In Spindle, choose **Bobbins → New Bobbin**. Pick any of the 15 characters, or choose Forge for workshop planning, Mallow for reading, Orbit for releases or Bastion for reviews.
2. Choose **Customize appearance** to preview poses, enable a sigil or supply your own artwork. **Edit role and assignments** lets you set a name, purpose, standing instructions and up to eight starter assignments. These are optional.
3. Choose a connected model. Enter a request or leave it blank so the Bobbin asks first. **Bring online and start interview** creates the profile and uses the model’s allowance. For a profile with no model call, use **Manual setup → Create Bobbin**.

## Share a copy

Open a saved Bobbin’s **Export** tab. Check the avatar, name and purpose. A purpose may contain words from your opening message. Edit the shared text freely without changing the original. Standing instructions and assignments are excluded until selected. Review every included prompt and completion criterion. **Export Bobbin…** saves one readable `.bobbin.json` file. Choose a new filename for each export.

To use someone else’s Bobbin, open **Bobbins → Import a shared Bobbin… → Review template**. Check the wording, then choose your own model and access. Use **Manual setup** to change or remove tasks before saving. Importing never starts work.

**Only replacing artwork?** Open a Bobbin’s **Appearance → Artwork**. Select a file and choose **Use artwork** for a still or **Use as pose sheet** for a grid. Save the changes. The regular still-image importer also accepts JPEG.

## What the first meeting does

The greeting is local. After you send your opening request, the model can ask up to four follow-ups, subject to the run’s step limit. It can ask about your goal, desired output, deadline or boundaries. Pick an option, type a reply or skip. Check **Draft the brief after this answer** to end the questions with your next reply. Pending questions survive restart. The interview cannot read projects, search the web, write deliverables or schedule a return visit.

For example, tell Forge “I need a workbench for a narrow garage.” Forge might ask how much space is available, whether it needs to fold and what tools you have. The proposed brief could be “Compare two folding workbench layouts for a 120 cm wall. Include a material list and flag any measurements still needed.”

- **Save assignment** keeps the edited brief in Assignments without running it.
- **Save and run once** saves the brief and starts one run with the Bobbin’s current permissions.
- **Dismiss proposal** leaves the conversation in Runs and creates no assignment.
- **Messages → Talk it through…** starts a new interview with an existing Bobbin. Enable a repeating schedule separately in Assignments.

## File contract

Use one UTF-8 JSON object without a byte-order mark. The maximum file size is 9 MiB. Give each property once. The importer rejects unknown fields and versions. Count lengths in UTF-8 bytes. The [JSON Schema](bobbin.schema.json) checks structure and character counts. Spindle additionally checks byte lengths, the decoded PNG and individual cells.

```json
{
  "version": 1,
  "name": "Rook",
  "purpose": "Help me decide what needs a second look.",
  "avatar": { "kind": "builtin", "form": "Rook" }
}
```

| Field | Required | Rule |
| --- | --- | --- |
| `version` | Yes | Integer 1 |
| `name` | Yes | One nonempty line, at most 80 bytes |
| `purpose` | Yes | One nonempty line, at most 240 bytes |
| `instructions` | No | Standing guidance, up to 6,000 bytes. Defaults to empty. |
| `avatar` | Yes | One of the four objects below |
| `motion` | No | Enable motion. Defaults to true. |
| `sigil` | No | Include a design object to add a badge. Omit to keep the avatar plain. |
| `assignments` | No | Array of 0–8 starter tasks. Defaults to empty. |

Every assignment has exactly three required nonempty strings. The title fits on one line in 100 bytes. The prompt is limited to 6,000 bytes. The completion criteria in `done` are limited to 2,000 bytes. Multiline fields accept tabs, carriage returns and line feeds. Avoid all other control characters.

```json
{
  "title": "Review a build",
  "prompt": "Identify missing measurements and dependencies in the proposed build.",
  "done": "A short sequence and a list of unresolved questions."
}
```

### Avatar objects

| Kind | Other required property | Content |
| --- | --- | --- |
| `builtin` | `form` | One exact, case-sensitive name from the table below |
| `symbol` | `picture`, `color`, `shell` | Initials, Spool, Shuttle, Loop, Sigil or Character with a palette index and shell design |
| `portrait` | `png` | A single square PNG, 64–2,048 pixels per side |
| `sheet` | `png` | A PNG grid, six columns and one or two rows of square cells, 64–512 pixels per cell |

The `png` value is the standard, padded Base64 encoding of the PNG file bytes, with no whitespace, path, URL or `data:` prefix. The input PNG is limited to 6 MiB. Use an ordinary static PNG with an alpha channel. Spindle drives animation by choosing cells. A completely transparent cell fails validation. Export re-encodes the pixels to omit source metadata. Review the visible artwork for private information.

| Collection | Characters |
| --- | --- |
| Originals | Pip, Tuft, Reed |
| Ridge | Flint the bison, Rook the raven, Cairn the ram |
| Foundry | Forge the blacksmith, Orbit the salvage pilot, Bastion the guardian |
| Meadow | Purl the rabbit, Crumb the mushroom, Kelp the whale |
| Night | Luma the star, Inky the cat, Sprig the seedling |

A form carries no model, abilities or job. For instance, the same Rook avatar can be a planner, a writing coach or a reviewer. Mallow is a custom example with its own sheet. It is intentionally absent from the built-in form list.

### Optional sigil

Orbit starts with a blue event horizon and Bastion with an amber star. Other characters start plain. The editor previews the design, motion and compact avatar. Only a visible design is exported. The recipient’s model settings determine any model-specific details.

For an existing Bobbin, open **Appearance → Show a sigil on this avatar → Design your sigil**. The badge sits at the bottom right on avatars 56 px and larger. Turn it off to hide both the badge and its legend without losing the design in Spindle. This choice belongs to the individual profile. Dedicated **Sigil only** and **Character with display** avatars still have their built-in displays.

To hand-author one, add this optional property alongside `avatar` in your template.

```json
"sigil": {
  "kernel": "horizon",
  "border": "octagon",
  "geometry": "circle",
  "ticks": "chevrons",
  "role": "operations",
  "rank": "lead",
  "color": 1,
  "seed": 1647
}
```

All design fields are optional. The [schema](bobbin.schema.json) lists valid choices. Color indices 0 through 5 select jade, blue, violet, amber, rose and teal. `seed` and `motion_seed` support unsigned 64-bit integers. Missing or zero identity seeds get a fresh value on save. For six independent layer settings, provide exactly six entries in each supplied `lines` or `directions` array. The kernel is a fallback for models without a local override. The recipe cannot set the actual model, override its capabilities or grant permissions.

### Draw a pose sheet

Start with a 1,536 × 512 px canvas for twelve 256 px cells or a 1,536 × 256 px canvas for six. Omit gutters, grid lines and text. Keep a consistent baseline, lighting and center of mass. Leave breathing room inside each cell. Check silhouettes at 32 px and 64 px against light and dark backgrounds. A loop of thread, cable or braided cord is the family signature and is optional.

| Column | First row | Optional second row | When Spindle shows it |
| --- | --- | --- | --- |
| 1 | Ready | Looks up or shifts stance | Idle, queued, hover |
| 2 | Blink | Optional alternate blink | Brief idle blink |
| 3 | Focused on work | Turns a page or checks progress | Model work and tool use |
| 4 | Signals for attention | Changes hand position | Question or approval. Failed runs use the first pose with a failure label. |
| 5 | Presents the result | Lifts or offers it | Completed work |
| 6 | At rest | Settles or breathes | Paused, unavailable or waiting for a check-in |

The second row is a second keyframe of the same pose. Match scale and registration to the first row. A one-row sheet still changes with work and can blink. With gestures disabled, the first row alone conveys the state. The native player uses the closed blink in row one. Avoid relying on the alternate blink to communicate anything essential.

[View Mallow’s twelve cells](../../assets/bobbins/mallow.png). The bundled collection artwork uses separate multi-character atlases. For a custom import, put just one character in each file using the layout above.

## Optional setup checklist

`requirements` accepts an array of unique catalog IDs. The supported values are `python`, `kee-pass`, `rust`, `git`, `ollama`, `lm-studio`, `comfy-ui`, `codex` and `claude`. Only Spindle supplies the setup links and installation code. A checklist cannot grant tool access.

Omit `checklist_id` for a new template. Spindle creates this 32-character hexadecimal identifier. Retaining it lets copies in the same sync pool share future checklist edits. A second copy in the same workspace receives a fresh identifier.

## What stays local

Version 1 contains text, artwork and optional checklist data. It cannot supply executable code, remote downloads, a provider or model, a project path, credentials, tool grants, schedules, check-ins, saved context, messages, device routing or placement. The importer caches validated artwork locally for preview. Saving creates a new profile. Review text before you send it to a provider. Treat a shared file as readable by anyone who receives it.

To revise a Bobbin, update it through Settings or Appearance, then export a fresh copy if needed. Reimporting makes another independent Bobbin.
