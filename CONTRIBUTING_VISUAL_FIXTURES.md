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
| `app-settings` | Runtime app settings sheet | Settings sheet layout, accent swatches, concurrency stepper, appearance segments, switches, modal focus treatment, and close action. |
| `app-settings-theme-open` | App settings appearance controls | Light, Dark and System segments, selected checkmark, and keyboard focus treatment. |
| `app-settings-ui-open` | App settings at 200% UI scale | Scaled geometry and typography, scrollable sheet body, and titlebar coexistence. |
| `export-dialog` | Export dialog for a ready video with a stereo audio track, a custom size, and the audio and advanced sections open | M3 dialog, scrim and focus trap, preset library, format cards, custom width and height fields with the aspect link, frame rate and quality controls, audio channels, codec radios and bitrate field, encoder and pixel format radios, encoding speed slider, file name field, summary panel, and footer actions. |
| `export-progress` | Export dialog at 30% with the FFmpeg output shown | Progress headline, time-left estimate, cancel action, the "Show FFmpeg output" switch, output panel header and copy button, Roboto Mono log lines, and the log scrollbar. |
| `cleanup-setup` | Three uses of a 12:34 video on V1 with the middle clip skipped | Clip checklist, selected duration, matching clip toggles in the bottom strip, NVIDIA GPU switch, Persian language chip, pause and filler cards with the editable word list, and **Start scan** in both themes. |
| `cleanup-scanning` | One 12:34 clip 42% through transcription | Header progress, rule panel, transcript placeholder, big percentage, time left, the three-step list, **Stop scan**, and the "Not scanned yet" overlay on the cut strip. |
| `cleanup-review` | A synthetic Persian talk with fillers, a restart («از دِو، از دِولاپر»), English terms, Persian digits, 161 pauses and one kept filler | Right-to-left transcript lines with pause pills, struck-out fillers, unsure marks, the dashed kept mark and the outlined current mark; rule panel counts, unsure card, time saved, the current suggestion card, and the cut strip in both themes. |
| `cleanup-timeline` | The `cleanup-review` talk back in the editor, zoomed to the first 40 s, with a pause whose edges were dragged | The **Speech suggestions** chip, the review bar (title, summary with "edges adjusted", stepping, Listen, Hear it cut, Keep, Remove, Reset, Remove all, Full review), pause and filler bands on V1, the dashed kept band, the outlined current band and its two edge grips in both themes. |
| `m3-gallery` | Material 3 component gallery modeled on the video editor timeline design | M3 color roles, Roboto type scale, buttons, icon buttons, chips, switches, sliders, segmented button, select cards, radio items, text fields, linear progress, dialog, navigation rail, and floating toolbar, six media cards, timeline ruler, playhead, and clip lanes in both themes while migrating screens to `app::m3`. |
| `project-timeline` | One library source reused on V1 and V2, plus audio clips on A1 and A2 | Toolbar (play, timecode, undo/redo, split, delete, Snap (S) to close gaps on the main track, Smart guides (G) to snap dragged and resized clip edges to other clips with guide lines, zoom slider, Fit), track headers with hide/mute/lock and the track menu, timecode ruler with playhead handle, scrollbar, status line, library import/add controls, instance selection, movement within and across tracks, trim handles, selected track speed at 2x, video thumbnails over a waveform band of the selected audio track (decoded from `/tmp/scissors_project_fixture/video.mp4` when present), and project timeline in both themes. Check Ctrl+wheel and touchpad pinch zoom, horizontal or Shift+wheel panning, and Fit. Zoom must keep the visible start time fixed and leave output duration unchanged; moving and trimming clips must keep the view scale stable. |
| `preview-multitrack` | Video timeline with music and a muted voice track | Shared ruler, audio clip positions, add audio, mute and remove controls in both themes. |
| `preview-ready` | Workspace with a selected ready video source | M3 workspace navigation, media card library, floating playback controls, separate trim timeline, empty frame handling, and source video state. |
| `preview-crop` | Preview panel with crop mode enabled | Crop aspect bar, crop overlay geometry, crop handles, preview toolbar coexistence, and canvas framing while editing crop bounds. |
| `settings-audio-filters` | Audio tool with enabled filters | Compact source summary, expandable file and audio stream details, M3 filter controls, compressor strength, reset actions, and scrolling in both themes. |
| `settings-video-filters` | Video tool with enabled filters | Compact video header, expandable stream details, track speed, M3 filter controls, and scrolling in both themes. |
| `settings-images` | Image settings tab with a selected PNG source | Image output controls, custom image dimensions, image-source metadata, and non-video settings visibility. |
| `settings-metadata` | Metadata tab with source tags and output metadata drafts | Source metadata presentation, editable metadata fields, long value wrapping, and tag/value alignment. |
| `settings-presets` | Export dialog with an edited built-in preset, a custom preset, and a name draft | Grouped preset library, saving current options, custom preset deletion, and preset form spacing. |
| `workspace-empty` | Empty workspace | Welcome/import screen, empty project timeline, primary and secondary import actions, and first-run visual balance. |
| `workspace-audio` | Workspace with a selected audio source | Library card for audio media, audio metadata display, preview controls hidden for audio-only sources, and audio conversion defaults. |
| `workspace-image` | Workspace with a selected image source | Library card for image media, image metadata display, image preview state, and image conversion defaults. |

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
