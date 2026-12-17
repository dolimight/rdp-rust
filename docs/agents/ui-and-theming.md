# UI, Styling, Theming & Animations

## Launcher Shell & Screen Flow (`crates/app/src/launcher.rs`)

- **Unified two-column shell:** Every screen (`Home`, `Editor`, `Settings`, `Updates`) renders inside the same custom titlebar + persistent left sidebar (`204px`) + right workspace pane. Never tear down the sidebar when navigating between views.
- **Consistent screen anatomy:**
  - `workspace_header(...)` at the top (optional leading back button, `text_lg` semibold title, `text_xs` muted subtitle, right-aligned action buttons).
  - Elevated `section_card(...)` containers for forms, settings, and status blocks.
- **Close on connect:** Launching a session from a saved computer card/row, Quick Connect, or Editor calls `window.remove_window()` once `spawn_session` succeeds.
- **Initial screen selection:** `Screen::Updates` if an update result needs display (`updates.visible`), `Screen::Editor` if invoked with a `.rdp` file (`/edit`), otherwise `Screen::Home`.
- **Keyboard shortcuts on Home:** Arrow keys move card/row selection, `Enter` connects, `Ctrl+F` focuses search, `Ctrl+N` opens Add PC, `Escape` closes Quick Connect or clears search.

## Pure-Black Theme & Surface Tokens

- **Keep dark mode pure neutral black — no blue-slate cast.** `UiPalette::current(cx)` derives `canvas`, `sidebar`, `inset`, `border`, `fg`, and `muted` directly from `cx.theme()` (pure black `#09090B` / neutral zinc) with subtle neutral elevation for cards (`#111112`, hover `#18181A`) so GPUI `Input` / `Select` controls blend seamlessly.
- **Accent theme system (`crates/app/src/theme.rs`):**
  - Presets: `auto` (Blue in Dev, Rust Orange in Release), `blue`, `orange`, `emerald`, `violet`, `neutral`.
  - Persisted in `%APPDATA%\rdp-rust[-dev]\theme.json`, supporting optional custom `#RRGGBB` overrides (`accent`, `accent_hover`, `accent_active`, `on_accent`, `logo_outer_*`, `logo_inner_*`).
  - `theme::apply(Some(window), cx)` synchronizes GPUI's `primary`, `ring`, `progress_bar`, `tab_active`, and `title::bar` SVG logo.
  - Direct2D session chrome (`paint.rs`, `panel.rs`, `bar.rs`) also reads `crate::theme::current(dark)` — never hardcode orange or blue accent hexes in D2D code.

## GPUI 0.3 & `gpui-component` 1.0 Gotchas

- **Icons:** Register Lucide icon names in `gpui_kit_assets::icon_assets!(DialogIcons, [...])` in `launcher.rs` and render with `gpui_component::Icon::default().path("icons/<kebab-name>.svg")`. Verify the `.svg` exists in `gpui-kit-assets` before adding.
- **Images:** Import `gpui::StyledImage as _` to use `.object_fit(ObjectFit::Cover)`. GPUI natively decodes `ImageFormat::Bmp` and `ImageFormat::Svg`.
- **ElementId keys:** `ElementId` accepts `(&str, u64)` or `(&str, usize)`, **not** 3-tuples. Combine `(nav_seq, index)` into a single `u64` (e.g. `(self.nav_seq << 16) | index as u64`).
- **Hover-only child actions:** Mark the parent card `.group(card_group)` and attach `.opacity(0.0).group_hover(card_group, |s| s.opacity(1.0))` on the action bar; call `cx.stop_propagation()` inside child button click handlers so card click/double-click does not fire.
- **Input search bar:** `Input::new(&state).prefix(...).cleanable(true)` adds an inline icon and clear button.

## Animations (`crates/app/src/motion.rs`)

- Always gate animations behind `motion::enabled()` (reads Windows `SPI_GETCLIENTAREAANIMATION`).
- Use `reveal(id, distance, ms)`, `reveal_staggered(id, index, distance, base_ms, step_ms)` (capped at 8 steps so large libraries stay snappy), or `slide_in_x(id, distance, ms)`.
- Increment `self.nav_seq` on screen/filter/view switches so transition animations replay cleanly.

## Direct2D Session Chrome (`bar.rs`, `paint.rs`, `panel.rs`)

- Full-screen connection bar (`bar.rs`) anchors to the primary monitor work area, supports pin/minimize/restore/close, network pill, **Ctrl+Alt+Del**, **Screenshot**, **Smart Sizing**, and **Reconnect**, plus a non-activating (`WS_EX_NOACTIVATE`) D2D tooltip window rendered on button hover.
- Unit tests in `bar.rs` verify tooltip coverage and screen-bounds clamping for every toolbar action.

## Tests to Keep Passing

- `launcher::tests::every_key_has_one_control` — each `.rdp` key appears on at most one `Control` in `PAGES`.
- `launcher::tests::defaults_are_among_the_choices` — every `Control::Choice` default exists in its options slice.
- `theme::tests::*`, `motion::tests::*`, `bar::tests::*`.
