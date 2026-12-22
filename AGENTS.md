# Agent notes

## UI: use the Solid design system

The GPUI interface follows Solid, a neutral look with one accent. Its components and tokens keep
Material 3 names (`app::m3`, `ColorScheme` roles). **New UI and any UI you touch should use these
tokens and components.**

| Use | Instead of |
| --- | --- |
| `crate::material` tokens (`ColorScheme` roles, `typography::*`, `shape::*`, `spacing::*`, `motion::*`) | `theme::ThemePalette`, `theme::RADIUS_*`, `theme::TEXT_*` |
| `app::m3` components (`Button`, `IconButton`, `Toggle`, `Chip`, `Switch`, checkbox, `Slider`, `SegmentedButton`, `Select`, menus, `PresetItem`, `TextField`, `LinearProgress`, `Dialog`/`scrim`, `Toast`, `Disclosure`) | one-off styled `div`s |
| `material::Symbol` (Solid glyphs and Material Symbols) | `assets::ICON_*` Hugeicons |
| `M3Text::m3_type(typography::ROLE)` (Inter; Roboto Mono for FFmpeg output) | `text_size(theme::ui_rem(theme::TEXT_*))` |

### Where things live

- `scissors-app/src/material/`: tokens only, no GPUI rendering. `color.rs` holds the dark and light
  neutral schemes and derives a scheme from a custom accent.
- `scissors-app/src/app/m3/`: GPUI components built on those tokens. Read the module doc in
  `m3/mod.rs` first.
- `scissors-app/assets/icons/material/`: bundled SVGs. To add one, follow the header comment in
  `material/icons.rs`.

### Look

- Controls are 40px high with an 8px corner on a neutral fill. Panels and dialogs have a 14px corner.
- No outlines, and no shadows except under menus. Depth comes from `surface_container*` roles.
- The accent marks the main action and whatever is selected. Use it for nothing else.
- Things that must be told apart (such as speech suggestions) differ by pattern or shape, not color.
- Write labels in sentence case, and say what happens in plain words.

### Rules

- Read colors from `ColorScheme` roles and pair every fill with its `on_*` role. Never hardcode
  colors; `cargo xtask ci` rejects color literals under `scissors-app/src/app/`.
- Pass lengths through `theme::ui_rem(...)` so they follow the user's UI scale.
- Components use builders that end in `.build(scheme, window, cx)` and return a
  `Stateful<Div>`; attach `.on_click(cx.listener(...))` to it. Multi-target components take
  `.on_select(cx.listener(|this, index: &usize, window, cx| ...))`.
- Icon-only controls need an accessible label (`IconButton::new(id, symbol, "Label")`).
- If a component you need doesn't exist yet, add it to `app::m3` following the existing files: a
  pure, unit-tested `*_colors` function plus a builder.
- Known gaps: GPUI has no letter spacing, `overflow_hidden` clips to a rectangle (round the inner
  shape too), a panel inside a column with `min_w`/`max_w` must be absolutely positioned to get the
  limited width, `m3::Slider` draws state only (the caller handles input), and `m3::TextField`
  draws decoration only (pass `input::m3_text_input` as its editable child).

### Verifying UI changes

```bash
SCISSORS_GPUI_VISUAL_FIXTURE=m3-gallery SCISSORS_VISUAL_THEME=dark cargo xtask run
SCISSORS_GPUI_VISUAL_FIXTURE=m3-gallery SCISSORS_VISUAL_THEME=light cargo xtask run
cargo test -p scissors-app --lib -- material:: m3::
cargo xtask ci   # the full gate: fmt, tests, clippy -D warnings, theme literal audit
```

Add new components to the gallery (`app/m3/gallery.rs`) so they can be reviewed in both
themes. See `CONTRIBUTING_VISUAL_FIXTURES.md` for the other fixtures.
