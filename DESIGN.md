---
name: SpriteWaffle
description: Local tool that turns AI images and video into game-ready sprites, reviewed by eye at every step
colors:
  waffle-gold: "#ffcb42"
  gold-ink: "#22102e"
  lilac-link: "#dbb4ff"
  night-plum: "#130d1e"
  plum-panel: "#1d1429"
  plum-raised: "#281c37"
  plum-line: "#493956"
  pale-orchid-text: "#fbf4ff"
  dusk-muted: "#c1b2cc"
  brand-purple: "#542073"
  brand-deep: "#280b39"
  brand-cream: "#fff1d0"
  checker: "#8884"
  ground-grey: "#8a8f7a"
  ok-green: "#73d997"
  warn-amber: "#ffd077"
  bad-coral: "#ff938b"
  run-blue: "#92c7ff"
typography:
  title:
    fontFamily: "system-ui, -apple-system, Segoe UI, sans-serif"
    fontSize: "1.36rem"
    fontWeight: 650
    lineHeight: 1.3
  headline:
    fontFamily: "system-ui, -apple-system, Segoe UI, sans-serif"
    fontSize: "1.14rem"
    fontWeight: 650
    lineHeight: 1.3
  body:
    fontFamily: "system-ui, -apple-system, Segoe UI, sans-serif"
    fontSize: "1rem"
    fontWeight: 400
    lineHeight: 1.45
  label:
    fontFamily: "system-ui, -apple-system, Segoe UI, sans-serif"
    fontSize: ".86rem"
    fontWeight: 400
    lineHeight: 1.45
  wordmark:
    fontFamily: "system-ui, -apple-system, Segoe UI, sans-serif"
    fontSize: "1.25rem"
    fontWeight: 750
  welcome:
    fontFamily: "system-ui, -apple-system, Segoe UI, sans-serif"
    fontSize: "1.43rem"
  table:
    fontFamily: "system-ui, -apple-system, Segoe UI, sans-serif"
    fontSize: ".93rem"
  micro:
    fontFamily: "system-ui, -apple-system, Segoe UI, sans-serif"
    fontSize: ".79rem"
    fontWeight: 400
rounded:
  control: "6px"
  surface: "8px"
  dialog: "12px"
  pill: "99px"
  sprite: "4px"
spacing:
  s1: "4px"
  card: "8px"
  s3: "12px"
  s4: "16px"
  s5: "24px"
  space: "1rem"
components:
  button:
    backgroundColor: "{colors.plum-raised}"
    textColor: "{colors.pale-orchid-text}"
    rounded: "{rounded.control}"
    padding: ".43em .85em"
  button-primary:
    backgroundColor: "{colors.waffle-gold}"
    textColor: "{colors.gold-ink}"
    rounded: "{rounded.control}"
    padding: ".43em .85em"
  button-ghost:
    textColor: "{colors.dusk-muted}"
    rounded: "{rounded.control}"
    padding: ".43em .85em"
  section:
    backgroundColor: "{colors.plum-panel}"
    rounded: "{rounded.surface}"
    padding: "{spacing.space}"
  card:
    backgroundColor: "{colors.plum-raised}"
    rounded: "{rounded.surface}"
    padding: "{spacing.card}"
  pill:
    backgroundColor: "{colors.plum-raised}"
    textColor: "{colors.pale-orchid-text}"
    rounded: "{rounded.pill}"
    padding: "3px 10px"
  input:
    backgroundColor: "{colors.night-plum}"
    textColor: "{colors.pale-orchid-text}"
    rounded: "{rounded.control}"
    padding: ".43em .6em"
---

# Design System: SpriteWaffle

## Overview

**Creative North Star: "The Light Table"**

SpriteWaffle is a review desk for sprites. Everything around the artwork is a dark, quiet plum workbench, and the artwork sits on a transparency checkerboard at whole-number zoom, the way a pixel artist would look at it. The interface exists to put a sprite in front of a person, let them judge it, and give them one obvious next action: approve, re-roll, or continue.

The look is binding (PRODUCT.md, Ronan, 2026-12-04): the SpriteWaffle name and waffle logo, the dark purple UI with yellow primary buttons, and the Appearance themes. Work refines inside it. Density is that of a tool, not a page: a 14 px body, compact controls, many small labels, and generous space reserved for the sprites themselves.

**Key Characteristics:**
- Dark plum surfaces in three tonal steps; depth comes from tone, not shadow.
- One warm gold accent, used only for the primary action of a screen.
- Sprites always crisp: `image-rendering: pixelated`, whole-number zoom, checkerboard behind.
- State is spoken in words and colour together (ok / check / re-roll, Pass / Warning / Fail).
- Five themes (purple, slate, forest, light, OLED), density and preview-background settings, all from the same tokens.

## Colors

A restrained plum night palette with a single gold voice and four state colours.

### Primary
- **Waffle Gold**: the primary action on a screen (Approve, Continue, Export, Quick character…), the brand's yellow button. Its text is **Gold Ink**.

### Secondary
- **Lilac Link**: links, focus rings, the selected job ring, the selected view or clip on a review stage, text selection tint.

### Neutral
- **Night Plum**: the page and the inside of inputs; also the default sprite preview background.
- **Plum Panel**: sections, header, sidebar, menus, toasts.
- **Plum Raised**: cards, buttons, pills, badges: anything that sits on a panel.
- **Plum Line**: every 1 px border and divider.
- **Pale Orchid Text** and **Dusk Muted**: body text and secondary text (hints, metadata, placeholders mixed toward the background).
- **Brand Purple**, **Brand Deep** and **Brand Cream**: the wordmark only (frame, fill and letters).
- **Checker**: the transparency checkerboard behind sprites (16 px squares over the preview colour).
- **Ground Grey**: the neutral floor under the shadow and wind-sway previews, so a shadow reads the same in every theme.

The other four themes (slate, forest, light, OLED) and the preview backgrounds (dark, light, neutral) redefine the same token names; only the purple values are listed above.

### State
- **OK Green** (approved, pass, done, drift ok), **Warn Amber** (review, queued, warning, drift check), **Bad Coral** (fail, errors, drift re-roll), **Run Blue** (running).

### Named Rules
**The One Gold Rule.** At most one Waffle Gold button is visible per screen region; the header's New asset… is a normal button so a step's own primary stands out.

**The Word-and-Colour Rule.** A state colour never carries meaning alone: drift says ok / check / re-roll, QA chips say Pass / Warning / Fail, the sidebar says "needs review: facings".

## Typography

**Body Font:** the system UI stack (system-ui, -apple-system, Segoe UI, sans-serif). One family for everything.

**Character:** native and unobtrusive; the type steps aside for the sprites. Hierarchy comes from size steps and weight, never a second family.

### Hierarchy
- **Title** (650, about 19 px): the job name at the top of a job.
- **Headline** (650, 1.14rem / 16 px, balanced wrap): section headings, which often carry a badge, counts and the section's buttons on the same line.
- **Body** (400, 1rem / 14 px, 1.45): controls and running text. The root is 87.5%, so 1rem is 14 px.
- **Label** (400, .86rem / 12 px): hints, muted notes, field captions, QA reasons, pills. Hints wrap "pretty".
- **Wordmark** (750, 1.25rem): the SpriteWaffle name in the header. **Welcome** (1.43rem): the home screen heading. **Table** (.93rem): rows in data tables.
- **Micro** (400, .79rem / 11 px): badges, chips, sidebar metadata. Nothing smaller.
- **Section caption** (h3: .86rem, uppercase, .6px tracking, muted): small group titles inside a section.

## Layout

A header bar, a resizable job-browser sidebar, and a scrolling main pane. Inside a job, step tabs (Anchor, Facings, Animations, Export; props: Anchor, Sprite stack, Export) lead to a pane of stacked sections.

Review screens put a strip of small views or clips beside one big **stage** that shows the selected one at whole-number zoom (Facings: the selected view next to S, the anchor; Animations: the selected clip playing). The stage is sticky and appears only when the pane is at least 900 px wide (a container query); narrower, clicks open the image viewer or the clip details instead.

Spacing follows `--space` (1rem, 0.7rem compact, 1.35rem spacious): sections pad and separate by it; every gap is one step of a five-step scale (`--s1` 4 px, `--s2` 8 px, `--s3` 12 px, `--s4` 16 px, `--s5` 24 px): 4 px inside a control, 8 px inside a card and between controls, 12 px between cards, 16 and 24 px between groups. Corners are tokens too: `--radius-xs` 4 px (sprite previews, chips), `--radius-sm` 6 px (controls), `--radius` 8 px (sections, cards), `--radius-lg` 12 px (dialogs).

Under 760 px the sidebar stacks above the main pane, the header fits on two rows (Appearance moves into the Project menu), step tabs scroll sideways, and wide tables scroll inside their dialog. No page scrolls sideways at 375 px.

## Elevation & Depth

Flat, tonal layering: Night Plum page, Plum Panel sections, Plum Raised cards. The only shadow is the soft lift under floating things (menus, toasts, dialogs: `0 8px 30px #0006`).

**The Tone-Not-Shadow Rule.** A surface is raised by moving one tonal step lighter and adding a Plum Line border, never by a shadow.

## Shapes

Gently rounded throughout: 6 px on controls and inputs, 8 px on sections and cards, 12 px on dialogs, fully round pills and badges, and 4 px on sprite previews so the checkerboard keeps a crisp edge.

## Components

### Buttons
- **Shape:** gently rounded (6px), padding from `--control-pad` (.43em by default) by .85em.
- **Default:** Plum Raised with a Plum Line border; hover lifts the border to Dusk Muted.
- **Primary:** Waffle Gold fill, Gold Ink text, 600 weight. One per screen region.
- **Ghost:** transparent, Dusk Muted text, for secondary tools (Turntable…, Details, Edit prompt…).
- **Danger:** turns Bad Coral on hover. **Disabled:** 40% opacity and says why in its title.
- **Focus:** a 2 px Lilac Link ring, offset 2 px.

### Badges and chips
- **Badge:** a round pill in Plum Raised with a border tinted from its state colour (approved/done/pass green, review/queued amber, fail coral, running blue).
- **Chip:** a small 4px-rounded label for modes and tags.

### Cards / Containers
- **Section:** Plum Panel, 8px corners, Plum Line border, padded by `--space`; the unit of every pane.
- **Card:** Plum Raised, 8px corners, 8 px padding; a sprite preview on top, a label row, then actions. The selected card gets a Lilac Link border.

### Inputs / Fields
- **Style:** Night Plum fill, Plum Line border, 6px corners; placeholders from Dusk Muted (plain Dusk Muted on the light theme).
- **Labels:** persistent captions above the control (`.field`), never placeholder-only.

### Navigation
- **Step tabs:** text tabs with a numbered or ticked circle; the current one gets a Lilac Link underline.
- **Job browser:** search and Needs attention always visible; sort, type, style and grouping fold into Filters, which says how many are on. The open job has a full 1 px Lilac Link ring.

### Sprite preview (signature)
Every sprite is shown with `image-rendering: pixelated` on the theme's preview background (a checkerboard by default), at the largest whole-number zoom its box allows (fitPix), so no pixel is drawn wider than its neighbour.

### Review stage (signature)
The big preview beside a strip of views or clips: the selected facing beside S at the same box size, or the selected clip playing at whole-number zoom, with a one-line caption (facing, drift word, frames).

### Toasts
Bottom-right; success fades after 3.5 s, errors stay until closed (at most four).

## Do's and Don'ts

### Do:
- **Do** show sprites at whole-number zoom with `image-rendering: pixelated` on the preview background.
- **Do** keep one Waffle Gold primary per screen region; everything else is a default or ghost button.
- **Do** pair every state colour with a word.
- **Do** say what a destructive or GPU-costly action replaces and keeps before it runs.
- **Do** build every colour from the tokens so the five themes keep working.

### Don't:
- **Don't** replace the name, waffle logo, dark purple look, yellow primary buttons or the Appearance themes (binding).
- **Don't** smooth or fractionally scale pixel art (no 1.5x previews, no bilinear).
- **Don't** put a bar down one side of a box to mark selection; use a full ring or a tint.
- **Don't** use shadows to raise surfaces; step the tone instead.
- **Don't** add a second type family.
