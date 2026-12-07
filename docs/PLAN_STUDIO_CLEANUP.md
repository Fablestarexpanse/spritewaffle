# Plan: a cleaner layout and the non-AI parts we are missing (written 2026-12-07)

Status: **proposed, not built.** Written by Claude (Fable 5.2) for Ronan.

Ronan's brief: take what SpriteWaffle is missing and the best parts of Game Asset Studio (GAS), **not the
AI-generation parts for now**, and make a plan. And clean up our layout: theirs looks cleaner, and we can
do a lot without copying it.

Sources: [COMPARE_GAMEASSETSTUDIO.md](COMPARE_GAMEASSETSTUDIO.md) (their code at `39879d6`), three of their
UI screenshots (`docs/evidence/slice19_studio_ux/`), and our running app at `1b5e462` looked at in the
browser at 1280 x 800 (Home, and the Facings, Animations and Export tabs of `human/body1_vest_cloak`).
Ids such as F6 or T7 point at [PLAN_PIXELLAB_GAPS.md](PLAN_PIXELLAB_GAPS.md).

Left out on purpose (they need a model): candidates per run, masked inpaint, pose control, UI-kit
generation, audio generation, LoRA work.

---

## Part A. Layout

### What makes theirs read as cleaner

Looked at, not copied. These are the reasons, in plain terms:

1. **Navigation and work are separate.** A narrow left rail holds where you can go. The rest of the
   screen is the thing you are working on.
2. **One stage.** A character has one large player, a compass to pick the direction and tabs to pick the
   action. Twelve clips fit above the fold.
3. **Inputs on the left, result on the right**, on every studio page.
4. **The project is always in view**: one strip with its name, size, camera and palette swatches.
5. **A library with counts.** Type tabs and state chips show how many of each there are.

It is also busy: long forms, many pills, small text. We should not take that.

### What ours does today (measured in the browser)

| # | Observation | Evidence |
|---|---|---|
| 1 | The job list takes about a third of the width at all times, also when you are deep in one job | 1280 px window: list 427 px, work area 853 px |
| 2 | A job is a wall of cards. Animations shows one card per clip, four to a row; this job has 40 | Export tab's content is 17,595 px tall in an 800 px window: 22 screens of scrolling |
| 3 | There is no single place to look. Every card is its own small preview with its own buttons | Animations tab: 40 previews, 40 *Edit timeline*, 40 *Details* |
| 4 | Tools for the whole job are scattered in one row with filters and toggles | *To check only, Fit to sprite, Fold all, Turntable…, Lighting maps, Shadows…, Align feet* sit side by side |
| 5 | Many features open as dialogs on top of the page | 27 `show…` dialog functions in `index.html` |
| 6 | The job's settings and the project's settings are two collapsed lines you have to open | *Job settings* and *Generate animations* are both folded by default |
| 7 | Export shows every atlas page at full size before anything else | Export tab |
| 8 | Home is centred lines of text above the recent work | Home |

### Proposals (our own design)

| # | Change | What it replaces | Size |
|---|---|---|---|
| A1 | **Stage and grid.** A job's Facings and Animations tabs get one large stage (plays the selected clip; drag to turn already exists) and, beside it, a compact grid: one row per action, one column per facing, each cell a small thumbnail with its state (ok, to check, missing, mirrored). Click a cell and it plays on the stage. Arrow keys move through the grid | The wall of cards. 40 clips become 5 rows of 8 cells | M |
| A2 | **Inspector.** A right-hand panel for the selected cell: its notes, QA reasons, *Re-roll*, *Edit timeline*, *Edit prompt*, takes. One set of buttons, not one per card | Per-card buttons and *Details* | M (with A1) |
| A3 | **Stage modes, not dialogs.** *Play, Turntable, Lit, Shadow, Onion* become toggle buttons on the stage. Whole-job tools (*Align feet, Lighting maps, Shadows*) go into one *Job tools* menu | Dialogs for Turntable, Lighting maps, Shadows; the mixed toolbar row | M |
| A4 | **The job list folds to a rail** when a job is open (thumbnails only, name on hover), with a pin to keep it wide. Jobs are grouped by type with a count. The choice is remembered | The fixed third of the screen | S-M |
| A5 | **One context line** under the header: project › job › step as a breadcrumb, then the size, the palette as swatches and the style, each a button that opens its setting | The folded *Job settings* summary; the *Job list* button | S |
| A6 | **One action bar per tab**, always in the same place: state on the left, the next step (*Approve*, *Continue to…*) as the one yellow button on the right, everything else as plain buttons | Buttons that move from tab to tab | S |
| A7 | **Export leads with a summary**: what was made (clips, colours, pages, file sizes), one clip playing, *Open folder*. Atlas pages become small thumbnails that enlarge on click | Full-size atlas pages first | S |
| A8 | **Library as home** for a project: a grid of crisp thumbnails with type tabs and state chips that show counts (*needs review 3*), search, and multi-select for later batch work | Centred text lines; the recent-work strip. Same as U5 | M |
| A9 | **One spacing and size scale** applied everywhere (card sizes, gaps, heading steps), then an Impeccable critique of the result | Drift between panels | S |

Rules for this work: one HTML file and no build step stay; deep links keep working; every theme and the
390 px phone width are checked; nothing a person can do today is removed, only moved.

---

## Part B. Non-AI parts we are missing

All of these are code only: no model, no download. Size: S a day or less, M a few days, L a week or more.

| # | Feature | Where the idea is from | SpriteWaffle today | Proposal | Size |
|---|---|---|---|---|---|
| B1 | **Directions for top-down rigid sprites** (ships, vehicles, turrets) | Neither tool has it; the Prospector job needs it | A prop has Anchor, Sprite stack, Export only | A *Directions* step for props: the approved sprite turned to 8, 16 or 32 headings by a rotation that keeps pixel edges crisp, a direction sheet, and the same manifest characters get. Measure the rotation on the Prospector first and show all headings | M |
| B2 | **Events and hurtboxes on the timeline** | GAS `animation_timeline.py` | Tags and frame timing; events only from attached effects; hitboxes in `export/sheet.py` | Named events on a frame (*footstep*, *hit*, *spawn*) and a hurtbox beside the hitbox, written into every engine export | S-M |
| B3 | **Import an animation sheet as clips** | GAS `sprite_sheet_ingest.py` | Imports a sheet of views (via SAM 3) and a tile sheet; not a sheet of animation frames | Give a sheet and its grid (or let it find the cells by transparency): the frames become a clip on the timeline, pixel-exact, no generation | M |
| B4 | **Loop seam view** | GAS animation player | Onion skin in the timeline | Last and first frame side by side with a flicker toggle, in the timeline | S |
| B5 | **Compare any two things** | GAS Compare view | A still against its earlier takes (T2) | Pick any two jobs, takes or clips: same whole-number zoom, side by side, flicker | S |
| B6 | **Check an export pack** | GAS `export_validator.py` | Freshness receipts | After export: every file the pack names exists, sizes and frame counts agree, per engine. A plain list of what is wrong. Also for agents | S-M |
| B7 | **Back up a project** | GAS `project_snapshots.py` | Archive per job; hand-made folders in `jobs/_backup` are measured but not made by the app | *Back up this project*: a dated copy of its jobs, style and palette with checksums, and *Restore* | S-M |
| B8 | **9-slice and UI export for art you already have** | GAS UI kit exporters (not the generator) | None | Bring a panel or button (imported, hand-drawn or an agent redraw), set the four margins on the picture, see it stretched, export with Godot and Unity border data | M |
| B9 | **A job contact sheet for agents** | GAS `get_job_contact_sheet` | Contact sheets per clip (`frames/contact.py`) | One picture of a whole job: every facing and one frame of every clip, labelled | S |
| B10 | **Playable test page** | GAS scene assembler; PixelLab F6 | Map painter only | In the browser: walk a character on a map with our collision shapes. Plain JS | M |
| B11 | **Quick motion check before the GPU** | GAS `fast_procedural` mode | Nothing for the asset itself | A one-second bob and step made by code from the approved facing, to check scale and foot line before minutes of video. Never exported | S-M |
| B12 | **Redraw follow-ups** | Our own open items | A redraw can only become a new job | Send a redraw into an existing job (as a take, or as one more tile of a set); clear the concept's background on a rough start | S-M |
| B13 | **More tile layouts from textures we already make** | GAS world kit; PixelLab F7 | Square top-down | Side-scroller set and isometric diamond built by code from a seamless texture. Only if a game needs them | M each |
| B14 | **Rigs for rigid things** | GAS modular rigs | None | Parts with pivots moved by code (a hatch opens, a turret turns, a thruster swings). Research: measure on the ship before building an editor | L |
| B15 | **Keep the audio H3 already makes** | GAS H3 backend | Not kept (**check** whether our workflow outputs it at all) | Save the track beside the clip and name it in the manifest | S |

---

## Suggested order

1. **Layout structure:** A1 + A2 (stage, grid, inspector), A3 (stage modes), A4 (rail). Stop and show.
2. **Layout finish:** A5, A6, A7, A9, then A8 (library). Impeccable critique; stop and show.
3. **The ship:** B1 (directions for props), B12 (redraw follow-ups), B11 (quick motion check).
4. **Small tools:** B4, B5, B2, B9, B7, B6.
5. **By game need:** B3, B8, B10, B13.
6. **Research:** B14, B15.

Layout comes first because B1, B4, B5 and B10 all need somewhere to live, and the stage gives them one.
If the ship matters more this week, swap steps 1 and 3; B1 can start on the present layout.

## How we will know it worked

- Baseline first: `.venv\Scripts\python -m pytest -q`, count and exit code noted.
- **Layout:** the Animations tab of `human/body1_vest_cloak` fits in at most two screens at 1280 x 800
  (today the Export tab alone is 22). Clicks from opening a job to re-rolling one chosen clip do not go
  up. Dialog functions drop from 27. Every deep link in the wiki still opens the same thing. All five
  themes at 1440 and 390 px. Impeccable critique at 30/40 or more (last: 27/40).
- **Nothing lost:** a list of every button and menu item on each tab before the change, ticked off after.
- **Features:** each reachable from UI, HTTP, CLI and MCP with a test per surface; new fields have
  defaults; existing jobs load and export the same bytes.
- **B1:** all headings of the Prospector shown side by side to Ronan; the palette of every heading is a
  subset of the approved sprite's; the 0, 90, 180 and 270 degree headings are exact copies.
- Each phase is its own commits and DECISIONS.md entries. Humans still approve everything.

## Questions for Ronan

1. Layout first, or the ship (B1) first?
2. A1 replaces the wall of clip cards with a grid of small cells and one large stage. Do you want the
   card wall kept as a second view, or gone?
3. A4 folds the job list to a rail when a job is open. Fine, or should it stay wide by default?
4. B8 (9-slice for UI art) and B10 (playable test page): does a current game need either?
5. B13 tile layouts: side-scroller, isometric, both or neither?
