---
name: RDP Rust
description: A precision stealth Remote Desktop console on pure obsidian black with hairline structure and restrained signal accents.
colors:
  obsidian-canvas: "#09090b"
  obsidian-deep: "#07080b"
  carbon-card: "#111112"
  carbon-hover: "#18181a"
  site-card: "#0c0e13"
  site-secondary: "#141720"
  hairline-border: "rgba(255, 255, 255, 0.12)"
  ghost-border: "rgba(255, 255, 255, 0.08)"
  chalk-ink: "#f1f5f9"
  muted-ash: "#94a3b8"
  signal-sky: "#38bdf8"
  signal-sky-hover: "#7dd3fc"
  signal-sky-light: "#0284c7"
  signal-sky-ink: "#0f172a"
  forge-amber: "#ea7837"
  forge-amber-bright: "#ff7b29"
  forge-amber-hover: "#f5945c"
  emerald-telemetry: "#34d399"
  violet-group: "#a78bfa"
  alert-crimson: "#ef4444"
typography:
  display:
    fontFamily: "Geist Variable, Segoe UI, system-ui, sans-serif"
    fontSize: "3rem"
    fontWeight: 600
    lineHeight: 1.08
    letterSpacing: "-0.03em"
  headline:
    fontFamily: "Geist Variable, Segoe UI, system-ui, sans-serif"
    fontSize: "1.125rem"
    fontWeight: 600
    lineHeight: 1.35
    letterSpacing: "-0.01em"
  title:
    fontFamily: "Geist Variable, Segoe UI, system-ui, sans-serif"
    fontSize: "0.875rem"
    fontWeight: 600
    lineHeight: 1.4
  body:
    fontFamily: "Geist Variable, Segoe UI, system-ui, sans-serif"
    fontSize: "0.875rem"
    fontWeight: 400
    lineHeight: 1.5
  label:
    fontFamily: "Geist Variable, Segoe UI, system-ui, sans-serif"
    fontSize: "0.6875rem"
    fontWeight: 600
    lineHeight: 1.25
    letterSpacing: "0.06em"
  mono:
    fontFamily: "JetBrains Mono Variable, Cascadia Mono, Consolas, monospace"
    fontSize: "0.75rem"
    fontWeight: 400
    lineHeight: 1.4
rounded:
  xs: "4px"
  sm: "6px"
  md: "8px"
  lg: "10px"
  xl: "12px"
  pill: "9999px"
spacing:
  xs: "4px"
  sm: "8px"
  md: "12px"
  lg: "16px"
  xl: "20px"
  2xl: "32px"
components:
  button-primary:
    backgroundColor: "{colors.signal-sky}"
    textColor: "{colors.signal-sky-ink}"
    rounded: "{rounded.sm}"
    padding: "6px 12px"
    height: "32px"
  button-primary-hover:
    backgroundColor: "{colors.signal-sky-hover}"
    textColor: "{colors.signal-sky-ink}"
  button-secondary:
    backgroundColor: "{colors.carbon-card}"
    textColor: "{colors.chalk-ink}"
    rounded: "{rounded.sm}"
    padding: "6px 12px"
    height: "32px"
  input-field:
    backgroundColor: "{colors.obsidian-canvas}"
    textColor: "{colors.chalk-ink}"
    rounded: "{rounded.sm}"
    padding: "6px 10px"
    height: "32px"
  nav-item-active:
    backgroundColor: "rgba(56, 189, 248, 0.14)"
    textColor: "{colors.chalk-ink}"
    rounded: "{rounded.sm}"
    padding: "6px 10px"
    height: "32px"
  pc-card:
    backgroundColor: "{colors.carbon-card}"
    textColor: "{colors.chalk-ink}"
    rounded: "{rounded.md}"
    width: "208px"
  badge-chip:
    backgroundColor: "rgba(9, 9, 11, 0.84)"
    textColor: "{colors.chalk-ink}"
    rounded: "{rounded.xs}"
    padding: "2px 6px"
---

# Design System: RDP Rust

## Overview

**Creative North Star: "The Obsidian Console"**

RDP Rust is a precision stealth instrument built for people who live in terminals, multi-monitor workspaces, and remote desktops. Its visual world starts from pure neutral black (not soft navy or trendy blue-slate), so the interface recedes behind the user's computers, session previews, and technical metadata. Every control earns its pixels through razor-sharp hairline borders, disciplined typographic hierarchy, and immediate keyboard-first responsiveness.

Color is treated strictly as a signal rather than wallpaper. On dark obsidian surfaces, the active accent (Signal Sky in Dev and customizable themes, or Forge Amber in Release and on the marketing site) appears only where the user acts, focuses, or needs to notice state. Motion is short, cubic ease-out, and always respects the operating system's animation preference so the app feels instantaneous rather than theatrical.

**Key Characteristics:**
- Pure neutral obsidian dark surfaces with zero blue-slate wash on the desktop app.
- Hairline-flat geometry with tight tonal elevation steps rather than heavy drop shadows.
- Accent-as-signal discipline: customizable theme presets (`auto`, `blue`, `orange`, `emerald`, `violet`, `neutral`) plus custom `theme.json` overrides.
- Monospace telemetry and hostnames paired with crisp sans-serif UI labels.
- Unified two-column shell across Home, Computer Editor, Settings & Security, and Updates.

## Colors

A pure neutral obsidian base anchored by hairline borders and punctuated by a single active signal accent per channel or user theme.

### Primary
- **Signal Sky** (`#38bdf8` dark / `#0284c7` light, hover `#7dd3fc`, ink `#0f172a`): Default primary accent in Dev builds and the Blue theme preset. Used for primary action buttons (`+ Add PC`, `Save & Connect`), active sidebar selection borders and soft fills (`14%` opacity), selected computer card outlines, progress bars, and titlebar `DEV` badges.
- **Forge Amber** (`#ea7837` desktop / `#ff7b29` marketing site, hover `#f5945c`): Default primary accent in Release builds (`auto` preset) and on `rdp-rust.wjochman.dev` hero/download CTAs and brand artwork.

### Secondary
- **Emerald Telemetry** (`#34d399`): Positive connection quality, live health indicators, and Home Lab / secondary group dots.
- **Violet Group** (`#a78bfa`): Categorical server group indicator dot and subtle preview header tint (`#1a1326` → `#09090b`).
- **Alert Crimson** (`#ef4444`): Destructive actions (`Delete`, close button hover `#e81123`), inline validation banners, and error icons.

### Neutral
- **Obsidian Canvas** (`#09090b` desktop / `#07080b` site): Primary window backdrop, sidebar rail, inset rows, and input fields.
- **Carbon Card** (`#111112` desktop / `#0c0e13` site): Elevated container surface for saved computer cards, editor identity/settings cards, and settings/updates section cards.
- **Carbon Hover** (`#18181a` desktop / `#141720` site): Tactile hover lift for interactive cards, list rows, and secondary surfaces.
- **Chalk Ink** (`#f1f5f9` desktop / `#f3f5f8` site): Primary foreground text, active nav labels, and headings.
- **Muted Ash** (`#94a3b8` desktop / `#a6adb9` site): Subtitles, hostnames, timestamps, sidebar section labels, and inactive icons.
- **Hairline Border** (`rgba(255, 255, 255, 0.12)` strong / `rgba(255, 255, 255, 0.08)` subtle): Structural 1px dividers separating the titlebar, sidebar, cards, and inputs.

### Named Rules
**The Pure Obsidian Rule.** Desktop dark-mode surfaces stay strictly neutral charcoal-black (`#09090b` -> `#111112` -> `#18181a`). Never introduce blue-gray slate backgrounds (`#0e1117`, `#1e293b`) behind inputs or cards, as they clash with GPUI's native black controls.

**The Accent-as-Signal Rule.** Reserve the active theme accent for at most ~10% of any viewport: primary CTAs, active navigation indicators, selected card outlines, focus rings, and progress fills. Never flood entire cards or sidebars with solid accent color.

**The One-Source Theme Rule.** Every accented element in both GPUI (`launcher.rs`, `dialog.rs`) and Direct2D (`paint.rs`, `panel.rs`, `bar.rs`) reads from `crate::theme::current(dark)`. Never hardcode orange or blue hex literals directly in UI components.

## Typography

**Display Font:** Geist Variable (site) / Segoe UI Variable & Segoe UI (Windows desktop fallback)
**Body Font:** Geist Variable / Segoe UI (with system-ui sans-serif fallback)
**Label/Mono Font:** JetBrains Mono Variable (site) / Cascadia Mono & Consolas (Windows desktop fallback)

**Character:** Clean geometric sans-serif paired with crisp tabular monospace. Sans-serif carries navigation, section titles, and controls; monospace is reserved exclusively for technical identifiers: hostnames, `host:port` addresses, SHA-256 certificate fingerprints, file paths, and live latency/throughput telemetry.

### Hierarchy
- **Display** (600, `48px` / `3rem`, `1.08` line-height, `-0.03em` tracking): Marketing site hero headline only.
- **Headline** (600, `18px` / `1.125rem`, `1.35` line-height): Workspace screen titles (`Saved Computers`, `Add Computer`, `Settings & Security`, `Updates`) and modal dialog headings.
- **Title** (600, `14px` / `0.875rem`, `1.4` line-height): Computer card names, section card headings, and active navigation labels.
- **Body** (400, `14px` / `0.875rem`, `1.5` line-height): Form labels, switches, descriptions, and update status copy.
- **Mono** (400, `12px` / `0.75rem`, `1.4` line-height): Computer addresses (`studio.corp.local:3389`), SHA-256 pins, `theme.json` paths, and CLI snippets.
- **Label** (600, `10px–11px`, `1.25` line-height, `+0.06em` tracking, uppercase for sidebar section headers): `LIBRARY` / `GROUPS` headers, `DEV` badge, feature chips (`Multi-Mon`, `Gateway`), and relative timestamps (`2m ago`).

### Named Rules
**The Monospace Identifier Rule.** Every machine address, port, certificate fingerprint, and filesystem path renders in the monospace stack so visually ambiguous characters (`0`/`O`, `1`/`l`, `:`) remain effortless to verify at a glance.

**The No Em Dash Rule.** Never use em dashes (U+2014) in UI copy, tooltips, website copy, or documentation. Use colons, commas, periods, or plain hyphens (`-`) instead.

## Layout

- **Desktop App Shell (`900×620px` default, `700×480px` minimum):** Three-region fixed structure: `36px` custom native-drag titlebar on top, persistent `204px` left navigation sidebar, and a fluid right workspace pane (`20px` outer padding, `14px–16px` vertical rhythm).
- **Saved Computers Grid:** Responsive wrapping card grid (`208px` card width, `12px` gap) that fits 3 columns cleanly at default width and expands smoothly when resized or maximized. List view switches to full-width horizontal rows (`8px` gap) with aligned columns for icon/thumbnail, name + address, username (`110px`), last used (`62px`), and compact action buttons.
- **Section-Card Stacking:** Editor, Settings & Security, and Updates stack full-width elevated section cards (`16px` internal padding, `14px` vertical gap) inside a dedicated scroll container beneath a pinned workspace header.
- **Marketing Site (`site/`):** Centered max-width container (`1120px–1200px`) over a subtle `40px × 40px` hairline grid texture (`rgba(226, 232, 240, 0.032)`), collapsing cleanly from multi-column desktop showcases to single-column mobile stacks at `640px` and `768px`.

## Elevation & Depth

RDP Rust is **hairline-flat with tight tonal steps**. At rest, surfaces establish hierarchy through 1px borders (`rgba(255, 255, 255, 0.08)`–`0.12`) and subtle luminance steps (`#09090b` canvas → `#111112` card → `#18181a` hover) rather than heavy drop shadows. Shadows appear only on true floating system overlays (the full-screen Direct2D connection toolbar, hover tooltips, and floating status toasts) where elevation separates transient chrome from a live remote desktop canvas.

### Named Rules
**The Hairline-Over-Shadow Rule.** Inside the launcher window, convey separation with 1px borders and tight neutral luminance steps (`#09090b` → `#111112` → `#18181a`). Reserve drop shadows exclusively for floating overlays over active remote desktop sessions or transient toasts.

## Shapes

- **Window & Major Containers:** Gently curved corners (`8px` radius for computer cards and section cards; `10px–12px` for empty-state cards and Windows 11 rounded frames).
- **Controls & Inputs:** Crisp small radii (`6px` for buttons, inputs, sidebar nav items, and segmented toggles; `4px–5px` for inline feature badges and card hover icon buttons).
- **Indicators & Counters:** Full pills (`9999px`) for sidebar computer counts, group status dots (`8px`), and version/channel status badges.
- **Borders:** Uniform `1px` crisp strokes everywhere; selected states promote the border color to the active accent (`100%` opacity on cards, `45%` opacity on sidebar items and Quick Connect).

## Components

Tactile, restrained, and immediately legible: every interactive control reveals its state cleanly on hover and focus without bouncing or visual clutter.

### Buttons
- **Shape:** Crisp small curve (`6px` radius), `32px` standard height (`24px` for compact card/row actions).
- **Primary:** Solid active accent fill (`#38bdf8` dark / `#0284c7` light in Blue; `#ea7837` in Rust Orange) with high-contrast foreground ink (`#0f172a` dark / `#ffffff` light), semibold `12px–13px` label, `6px 12px` padding.
- **Hover / Focus:** Lightens fill on hover (`#7dd3fc` / `#f5945c`); keyboard focus draws an accent ring.
- **Secondary / Ghost:** Carbon card fill (`#111112`) with 1px hairline border (`rgba(255, 255, 255, 0.12)`) for secondary actions (`Quick`, `Save`, `Edit`); transparent fill with `rgba(255, 255, 255, 0.06)` hover for icon-only ghost buttons (`✕`, `Trash`).

### Chips
- **Style:** Translucent obsidian pill (`rgba(9, 9, 11, 0.84)`) with 1px `rgba(255, 255, 255, 0.14)` border, `4px` radius, `10px` semibold Chalk Ink text (`Multi-Mon`, `Gateway`, `VMConnect`, `Smart Size`, `UDP`).
- **State:** Up to 2 chips anchored bottom-left inside computer card previews over a subtle bottom dark gradient scrim so they stay legible over bright desktop thumbnails.

### Cards / Containers
- **Corner Style:** Gently curved (`8px` radius).
- **Background:** Carbon Card (`#111112`) at rest; lifts to Carbon Hover (`#18181a`) on hover.
- **Shadow Strategy:** Flat at rest per The Hairline-Over-Shadow Rule.
- **Border:** `1px` hairline (`rgba(255, 255, 255, 0.12)`); shifts to accent border on hover and full accent (`#38bdf8` / `#ea7837`) when selected.
- **Internal Padding:** `16px` (`p_4`) for section cards; `0px` top preview + `10px 12px` body padding for Saved Computer cards.

### Inputs / Fields
- **Style:** Pure obsidian inset (`#09090b`), `1px` hairline border, `6px` radius, `32px` height. Search input carries an inline `14px` muted magnifying-glass prefix and a built-in clear button when non-empty.
- **Focus:** Border promotes to the active accent color with a subtle focus ring.
- **Error / Disabled:** Validation errors surface in a dedicated crimson-tinted banner (`rgba(239, 68, 68, 0.12)` fill, `rgba(239, 68, 68, 0.35)` border, `#ef4444` text) rather than shaking inputs; disabled gateway/drive controls dim cleanly.

### Navigation
- **Persistent Left Sidebar (`204px`):** Fixed pure-black rail separated by a `1px` right border. Uppercase `10px` muted section headers (`LIBRARY`, `GROUPS`), `32px`-tall nav rows with `14px` icon or `8px` group dot and right-aligned pill count.
- **States:** Default muted text (`#94a3b8`); hover fills `rgba(255, 255, 255, 0.05)` with Chalk Ink text; active row fills soft accent (`14%` opacity) with accent border (`45%` opacity), accent icon, and solid-accent count pill.

### Saved Computer Card (Signature Component)
- **`208px` wide card** split into a `94px` visual preview header and a compact metadata body (semibold name, monospace `host:port`, muted user + relative timestamp).
- **Preview Header:** Renders either a full-bleed `320×180` BMP thumbnail captured on the previous disconnect (with a bottom dark scrim for badge contrast) or a deep obsidian gradient tinted subtly by group color with a stylized miniature monitor graphic.
- **Hover Actions:** Top-right floating icon strip (`Play`, `Edit`, `Duplicate`, `Delete`, `24×24px` translucent obsidian buttons) stays hidden at rest (`opacity: 0`) and reveals smoothly on card hover or selection. Double-clicking anywhere on the card launches the session immediately and closes the launcher.

### Full-Screen Session Toolbar (Signature Component)
- Direct2D floating pill anchored to any screen edge (default top-center of the primary monitor), collapsible to the app logo, with pin toggle, live latency/throughput network popover, **Ctrl+Alt+Del**, **Screenshot**, **Smart Sizing**, **Reconnect**, minimize/restore/close controls, and non-activating (`WS_EX_NOACTIVATE`) themed hover tooltips clamped inside monitor bounds.

## Do's and Don'ts

### Do:
- **Do** keep desktop dark-mode backgrounds pure neutral black (`#09090b` canvas, `#111112` cards, `#18181a` hover) so GPUI inputs and dialogs blend seamlessly.
- **Do** keep the persistent `204px` left sidebar mounted across Home, Computer Editor, Settings & Security, and Updates so every screen shares one cohesive navigation flow.
- **Do** reveal secondary card actions (`Play`, `Edit`, `Duplicate`, `Delete`) only on hover or selection so the computer grid stays calm and scannable at rest.
- **Do** route all accent colors through `crate::theme::current(dark)` and gate all UI transitions behind `motion::enabled()` (`SPI_GETCLIENTAREAANIMATION`), capping staggered card animations at 8 items.
- **Do** format every hostname, IP, port, SHA-256 fingerprint, and file path in monospace.

### Don't:
- **Don't** tint the desktop dark theme with blue-slate backgrounds (`#0e1117`, `#181d27`) or drop heavy shadows onto flat launcher cards.
- **Don't** hardcode orange (`#ea7837`) or blue (`#38bdf8`) hex values inside GPUI views or Direct2D paint routines outside `theme.rs`.
- **Don't** leave the launcher window open after the user connects to a computer; close it immediately once the session process spawns.
- **Don't** use em dashes (U+2014) in UI strings, website copy, or docs; use colons, commas, periods, or plain hyphens (`-`).
- **Don't** show raw Windows error codes or stack traces in dialogs; keep copy concise and action-oriented.
- **Don't** animate session framebuffers or block the RDP transport thread with UI transitions.
