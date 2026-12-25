# Visual Fixtures

Scissors includes runtime visual fixtures for manual GPUI review. They seed the app
with deterministic state so contributors can inspect UI surfaces without finding
matching media files, waiting for conversions.

The source of truth is `scissors-app/src/lib.rs` for fixture names and
`scissors-app/src/app/fixtures.rs` for seeded state.

## Running a Fixture

Set `SCISSORS_GPUI_VISUAL_FIXTURE` before launching the app:

```bash
```

Any fixture can be combined with a supported interface scale using
`SCISSORS_GPUI_UI_SCALE`. Values may be written as `80` or `80%`; supported
presets are `80`, `90`, `100`, `110`, `125`, `150`, `175`, and `200`.
Use `SCISSORS_VISUAL_THEME=dark|light` to override the persisted color theme for
the fixture process without writing the override back to settings.

```bash
SCISSORS_GPUI_VISUAL_FIXTURE=settings-video-filters \
SCISSORS_GPUI_UI_SCALE=200 \
SCISSORS_VISUAL_THEME=light \
cargo xtask run
```

Use a clean app window for visual review when possible. Fixtures run at startup
and intentionally override only the state they need for the target scenario.

## Appearance Regression Pair

Run this pair after changing shared card, button, input, or separator styling.
It replaces unit assertions against the internal order of `BoxShadow` layers
and raw button color tokens with a review of the rendered result.

```bash
SCISSORS_GPUI_VISUAL_FIXTURE=app-settings \
SCISSORS_GPUI_UI_SCALE=100 \
SCISSORS_VISUAL_THEME=dark \
cargo xtask run
```

```bash
SCISSORS_GPUI_VISUAL_FIXTURE=app-settings \
SCISSORS_GPUI_UI_SCALE=100 \
SCISSORS_VISUAL_THEME=light \
cargo xtask run
```

For both themes, verify the following rendered relationships:

1. the settings sheet and its cards remain visually separated from the app
   surface without clipped shadows;
2. default, secondary, ghost, disabled, hovered, and pressed buttons remain
   distinguishable;
3. text inputs and select controls use the same recessed depth as neighboring
   buttons;
4. separators remain crisp at the platform pixel scale and do not turn into a
   blurred band;
5. focus rings, text contrast, and disabled-state contrast remain legible.

Capture before-and-after images at the same window size when a change is
intentional. The code-level WCAG contrast and focus behavior tests remain the
automated safety net; this pair checks what those structural tests could not:
the final GPUI rendering.

## Available Fixtures

| Fixture | Visual scenario | What it is useful for checking |
| --- | --- | --- |
| `app-settings` | Settings sheet | Theme and interface size segments, accent swatches, export folder, the interface speed meter switch, focus treatment, and close action. |
| `app-settings-theme-open` | App settings appearance controls | Light, Dark and System segments, selected checkmark, and keyboard focus treatment. |
| `app-settings-ui-open` | App settings at 200% UI scale | Scaled geometry and typography, scrollable sheet body, and titlebar coexistence. |
| `export-dialog` | Export dialog for a ready video with a custom size and the advanced section open | Preset list, format and frame rate menus, size segments with width, height and **Keep shape**, quality slider, disclosures, summary, file name, folder, and footer actions. |
| `export-progress` | Export at 30% with the FFmpeg output shown | Percentage, time left, progress bar, log lines and scrollbar, copy, cancel and close actions, and progress in the header button. |
| `cleanup-menu` | The editor with a film on V1 | The **AI Assistant** menu with nothing saved. Click the button to open it. |
| `cleanup-return` | The editor with a review in progress | The **AI Assistant** menu with **Resume review** and its buttons on top. Click the button to open it. |
| `cleanup-setup` | Choosing clips and what to find | Clip cards, the clip without sound, pause and filler word rules, the ready line with **Details**, and **Start scan**. |
| `cleanup-missing` | The setup without the speech model | The notice with its ways out, and the disabled **Start scan** with its reason. |
| `cleanup-scanning` | A scan 56% through | Percentage, time left, the four steps, what was found so far, and the dimmed unscanned part of V1. |
| `cleanup-stopped` | The same scan after Scissors closed | The notice with **Resume scan**. |
| `cleanup-scanned` | A finished scan | The summary with **Choose what to cut** and **Mark the 8 clear ones**. |
| `cleanup-groups` | Six groups in three steps, the pauses marked | The order of the steps, each group with an example, what it saves and its state, the selected group with its decisions, and the marks on V1. |
| `cleanup-transcript` | The filler words in the text | The switch between types, marks to decide, marked and kept, marked pauses, no undecided marks of other types, the outlined current mark, and its decisions. |
| `cleanup-review` | The first of two suggestions of a group | The queue, the player, the three decisions with their keys, the words around the cut, and the timeline with its grips. |
| `cleanup-unsure` | A short sound nobody listened to yet | The notice, and the disabled **Mark for removal**. |
| `cleanup-decided` | The summary after the pauses | The new length, the decisions and **Next: Short sounds**. |
| `cleanup-resumed` | A review opened again | The welcome line. |
| `cleanup-nothing` | One clip without suggestions | The empty groups screen with the pause length and the word field. |
| `cleanup-changed` | One clip edited after the scan | The notice with **Check it again**, and the other clips' suggestions. |
| `cleanup-draft` | A draft with eight joins | Its length, the text on both sides of a join, the list of joins, and the draft's timeline. |
| `cleanup-confirm` | The question before the cuts go to V1 | Lengths, counts and **Apply 8 cuts**. |
| `cleanup-locked` | The same draft with V1 locked | The notice with **Unlock V1**, and the disabled **Apply 8 cuts**. |
| `cleanup-persian` | The transcript of a synthetic Persian talk | Right-to-left lines with English terms, Persian digits, a restart («از دِو، از دِولاپر») and pause marks. |
| `cleanup-timeline` | The same talk back in the editor, zoomed to the first 40 s, with a filler word whose edges were dragged | The **Suggestions** toggle, the review bar with its switch between types, the patterns on V1, and the outlined current band with its edge grips. |
| `livestream-menu` | The editor with two recordings on V1 | The **AI Assistant** menu with nothing saved. Click the button to open it. |
| `livestream-return` | The editor with a review in progress | The **AI Assistant** menu with **Resume review** on top. Click the button to open it. |
| `livestream-setup` | Choosing recordings, a goal and words to listen for | Recording cards, the goal, the ready line with **Details**, and the words of this project and of other recordings. |
| `livestream-missing` | The setup without a language model | The notice with its ways out, and the disabled **Start scan** with its reason. |
| `livestream-scan` | A scan that found four sections so far | Percentage, time left, the five steps, and the sections that can already be opened. |
| `livestream-stopped` | The same scan after Scissors closed | The notice with **Resume scan**. |
| `livestream-scanned` | A finished scan | The summary with **Review words** and **Open sections**. |
| `livestream-words` | Three unclear words, the first selected | The Persian line as heard and as suggested, the marked word, text sizes, the four answers and **Edit spelling**. |
| `livestream-sections` | Three of seven sections reviewed | Draft length bars, progress boxes, the draft meter, the selected section, and the recording with its bands and boundaries. |
| `livestream-changed` | Two sections edited on the timeline | The notice with **Check 2 sections again**. |
| `livestream-review` | The second suggestion of a section | The queue, the player, the three decisions with their keys, the transcript around the cut, and the timeline with its grips. |
| `livestream-compare` | The same suggestion beside its first version | Both pictures with their names and times. |
| `livestream-finished` | The summary of a reviewed section | Its new length, the decisions and **Next**. |
| `livestream-resumed` | A review opened again | The welcome line. |
| `livestream-empty` | A section without suggestions | **Mark as reviewed**, and the timeline without a cut. |
| `livestream-draft` | A finished draft with 24 joins | Its length, **Output speed**, the text on both sides of a join, the list of joins, and the draft's timeline. |
| `livestream-evidence` | A draft where a cut relies on a passage that is cut too | The notice, the **Check** row and the dot on the timeline. |
| `livestream-confirm` | The question before the draft goes to the timeline | Lengths, counts, the fade switch, and **Apply 24 cuts**. |
| `m3-gallery` | Gallery of the `app::m3` components | Buttons, icon buttons, toggles, words, accents, segments, switches, checkboxes, sliders, progress, tags over footage, toast, fields, menus, presets and details in both themes. |
| `project-timeline` | One library source reused on V1 and V2, plus audio clips on A1 and A2 | Toolbar (play, timecode, undo/redo, split, delete, Snap (S) to close gaps on the main track, Smart guides (G) to snap dragged and resized clip edges to other clips with guide lines, zoom slider, Fit), track headers with hide/mute/lock and the track menu, timecode ruler with playhead handle, scrollbar, status line, library import/add controls, instance selection, movement within and across tracks, trim handles, selected track speed at 2x, video thumbnails over a waveform band of the selected audio track (decoded from `/tmp/scissors_project_fixture/video.mp4` when present), and project timeline in both themes. Check Ctrl+wheel and touchpad pinch zoom, horizontal or Shift+wheel panning, and Fit. Zoom must keep the visible start time fixed and leave output duration unchanged; moving and trimming clips must keep the view scale stable. |
| `project-import` | The `project-timeline` project with files held over the window | The library as a drop target, with the count of usable and skipped files. |
| `project-missing-media` | The `project-timeline` project with its video gone | The missing file dialog and the marked clips on the timeline. |
| `preview-multitrack` | Video timeline with music and a muted voice track | Shared ruler, audio clip positions, add audio, mute and remove controls in both themes. |
| `preview-ready` | A single ready video source without a project | Preview stage, transport, inspector and the source trim timeline. |
| `preview-crop` | Crop mode on a single source | Crop panel in place of the clip settings, shapes, black bar detection, crop overlay and handles. |
| `settings-audio-filters` | Audio tool with enabled filters | Compact source summary, expandable file and audio stream details, M3 filter controls, compressor strength, reset actions, and scrolling in both themes. |
| `settings-video-filters` | Video tool with enabled filters | Compact video header, expandable stream details, track speed, M3 filter controls, and scrolling in both themes. |
| `settings-presets` | Export dialog with an edited built-in preset, a custom preset, and a name draft | Grouped preset library, saving current options, custom preset deletion, and preset form spacing. |
| `workspace-empty` | Empty workspace | Welcome/import screen, empty project timeline, primary and secondary import actions, and first-run visual balance. |
| `workspace-audio` | Workspace with a selected audio source | Library card for audio media, audio metadata display, preview controls hidden for audio-only sources, and audio conversion defaults. |
| `workspace-image` | Workspace with a selected image source | Library card for image media, image metadata display, image preview state, and image conversion defaults. |

The `cleanup-*` fixtures use a short English film, except for the two Persian ones. For pictures and
sound they need these videos in `/tmp/scissors_project_fixture`: `Ridge at dawn.mp4` (12 s or
longer), `Boat.mp4` (9 s), `Lighthouse.mp4` (14 s), `Open water.mp4` (15 s), `Night sky.mp4` (5 s) and
`Docker lesson 3.mp4` (12:34).

The `livestream-*` fixtures use a synthetic three-hour Persian stream. For pictures and sound they
need `/tmp/scissors_project_fixture/Live coding, part 1.mkv` (1:32:10) and `Live coding, part 2.mkv`
(1:27:50).

## Maintenance Checklist

When adding or changing a visual fixture:

1. Add the enum case in `VisualFixture`.
2. Add the environment key in `visual_fixture_from_env_value`.
3. Seed the state in `ScissorsRoot::apply_visual_fixture`.
4. Add or update focused coverage in `scissors-app/src/app/tests.rs`.
5. Update this document with the fixture key and the scenario it covers.

Keep fixture data realistic enough to exercise layout pressure: long labels,
multiple tracks, logs, or metadata values should be included when
the target UI needs wrapping, scrolling, or dense row treatment.
