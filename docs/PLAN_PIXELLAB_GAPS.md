# Plan: SpriteWaffle vs PixelLab, gaps and improvements (written 2026-12-05)

Status: **proposed, not built. Second review done 2026-12-05 (section 0R), except the in-app walkthrough.**
This file is the only change; no code, job or DECISIONS.md line was touched.
Written by Claude (chat session) for Ronan to hand to the foreman. Same shape as
[COMPARE_SPRITECAST.md](COMPARE_SPRITECAST.md).

Ronan's brief: compare SpriteWaffle to PixelLab in features **and** layout, and list not only missing
features but **tool, UI and function improvements**. He also asked that this be **reviewed a second time
at hand-off** in case the first pass missed something. Section 0 is that review; do it before building.

## What was read, and what was not

| Side | Read | Not read |
|---|---|---|
| PixelLab | Home page and pricing, `llms.txt`, `llms-full.txt` (all 106k characters), docs "Ways to use PixelLab", the docs tool index, the tool options pages, the MCP page (about 70 of its tool names), one docs screenshot of the Aseprite plugin menu | **The app itself.** Character Creator, Map Workshop, Simple Creator and the Pixelorama editor sit behind sign-in, so their real layout was not seen. Not run. The per-tool docs pages, API v2 reference, full MCP docs and YouTube tutorials were not read. |
| SpriteWaffle | README, PRODUCT.md, DESIGN.md, AGENTS.md, CHANGELOG (Unreleased), wiki Roadmap and Interfaces, BACKLOG, AUDIT_UX_WORKFLOWS, the second Impeccable critique (27/40), the three docs screenshots, and greps of `spritewaffle/` at commit `3e1407b` (plus the uncommitted mascot size-preview work) | The running app (not opened). `index.html` was grepped, not read end to end. Rows marked **check** rest on a grep that found nothing, which is weaker than reading the code. |

Sources are listed at the end.

---

## 0. Second review at hand-off (required before any build)

The first pass could not get into PixelLab's app and only grepped SpriteWaffle's UI. Whoever picks this up
does the steps below first. A different agent or model from the one that will build is better: fresh eyes.

1. **Re-read PixelLab**, starting with what the first pass skipped:
   - each page under `https://www.pixellab.ai/docs/tools/` (the docs sidebar lists about 45 tools),
   - `https://api.pixellab.ai/mcp/docs` and `https://api.pixellab.ai/v2/llms.txt` (full tool and endpoint lists),
   - the tutorials named on the home page: Character States, Object Creator, Generate Tilesets,
     Create Interior Maps (Map Workshop), Create an RPG UI Set, Custom Sprite Animation, Animate with Text.
2. **See the real app if Ronan is at the desk.** PixelLab has a free trial (40 fast generations, no card).
   Signing in is Ronan's step, not the agent's. With him signed in, walk Character Creator, Map Workshop,
   Simple Creator and the Pixelorama editor. For each: a screenshot, the panel layout, and the number of
   clicks from "nothing" to "a sprite I can export". Put the screenshots in `docs/screenshots/pixellab/`
   (reference only; do not ship them in the wheel).
3. **Re-check every "SpriteWaffle today" cell** against the code at the current HEAD, **check** rows first.
   Open the running app and try the thing; a grep is not proof.
4. **Look for what is missing from this file.** Ask for each PixelLab screen: what does it do in fewer
   clicks, what does it show that we hide, what can it undo that we cannot, what does it let you tune
   that we fix in a prompt? Weight tool, UI and function improvements the same as new features.
5. **Mark up this file:** add a `Review` column or a dated section; mark each row *confirmed*,
   *corrected* (say how) or *added*. Sign it with the reviewer (model) and date.
6. **Bring the revised order to Ronan.** Flag every item that needs a download, a new model or a new
   dependency. Build only what he approves. Nothing here overrides AGENTS.md.

---

## 0R. Second review (2026-12-05, Claude Opus 5.5, `claude-opus-5-5`)

Reviewer: a separate session from the one that wrote sections 1 to 9. Read only; nothing built, nothing
committed. Verdicts: **confirmed** (the cell holds), **corrected** (the cell was wrong or incomplete; says how),
**added** (a new row). Where this section and the tables below disagree, this section wins.

### What this review read

| Step | Done | Gaps |
|---|---|---|
| 1. PixelLab pages | All 44 per-tool pages and 8 option pages (via the `/docs/` sidebar; `/docs/tools/` itself is a 404). `https://api.pixellab.ai/mcp/docs` and `https://api.pixellab.ai/v2/llms.txt`. The map-tiles guide, and the Create Tileset, Create UI elements and Animate with text pages that stand in for three tutorials | The MCP docs page came back partly elided: about 75 tools read with parameters, but the first ~10 and some middle ones were not. `/docs/options/outline`, `/shading`, `/details`, `/dithering` not fetched (value lists below come from the MCP parameter enums). Four tutorials (Character States, Object Creator, Create an RPG UI Set, Custom Sprite Animation) were not found as pages; they are probably video cards in the part of the home page that did not load. The v2 OpenAPI spec (parameters) was not fetched |
| 2. In-app walkthrough | **Not done.** Needs Ronan signed in | Still to do: Character Creator, Map Workshop, Simple Creator, Pixelorama editor; screenshots, panel layout, clicks to export |
| 3. SpriteWaffle cells | Every **check** row read in code at `3e1407b` (greps plus reading the spans named below). Other rows spot-checked the same way. Then (2026-12-06) the app was opened on a scratch server (port 8799, `SPRITEWAFFLE_JOBS` and `SPRITEWAFFLE_HOME` in a temp folder, sample knight; nothing queued) for T7 and U2 | The sample has no tileset, so U12 and N8 were checked in code only |
| 4. Missed gaps | Rows N1 to N8 below | Walkthrough-only gaps (clicks, layout) wait for step 2 |

**One finding that changes the framing:** none of PixelLab's tool pages mention undo, redo or history. Their
editors lean on Aseprite / Pixelorama for that. Our takes (`core/takes.py`: every overwrite stashed, *use this
one* restores) plus pixel-editor undo/redo are **ahead**, not behind. Section 1's "what it can undo" angle
mostly favours us; the remaining gap is U10 (un-approve).

### Row verdicts

| Row | Verdict | How / evidence |
|---|---|---|
| F1 inpaint | confirmed, + detail | No mask anywhere. PixelLab's `inpaint_image` takes either a painted mask or a **rectangle** (`mask_x/y/width/height`) with `crop_to_mask` on by default. Build the rectangle first (one drag on the viewer), painted mask second: cheaper UI, same backend |
| F2 pose | confirmed, + detail | PixelLab: *Estimate skeleton* from the reference, edit keypoints, then *Freeze 1, generate 2* frames (recommended), or *Re-pose* one frame. The mannequin route in the table needs no new model; a skeleton estimated from the picture would (see approval list) |
| F3 in-betweens | **corrected** | The generator **exists**: `generate.bridge` (`core/generate.py:565`, a 1 s FL2VA clip, middle frame kept; or `method='image'`), reachable from CLI `spritewaffle bridge` and queue stage `bridge` (`core/queue.py:113`). It has **no UI control, no HTTP route of its own and no MCP tool**, which breaks the AGENTS.md parity rule. Work is wiring, not generation: a *Fill between* button on two selected timeline frames + HTTP + MCP. One frame per run (PixelLab gives a fixed 2 or 14). Size drops to **S-M** and it moves to Phase A/B |
| F4 object states | confirmed | `core/map_objects.py`: a state is a name plus an atlas tile id; the art comes from the tileset atlas, made by hand. PixelLab's `create_object_state(object_id, edit_description)` is exactly the proposal |
| F5 UI assets | confirmed, + detail | PixelLab Pro returns a grid of elements, `update_ui_asset` takes `split_boxes` and `nine_slice`, and `create_ui_states` makes up to 16 states (hover, pressed…) per element. Add states to the proposal |
| F6 test scene | confirmed | Nothing in docs beyond the home-page demo |
| F7 tile kinds | confirmed | No sidescroller, isometric or hex tile generation in `spritewaffle/`; "isometric" exists only as a character camera (`prompts/builder.py:37`, `iso_2to1`). PixelLab: sidescroller tileset = 16 tiles with platform thickness; *Create tiles (Pro)* adds hex, pointy hex, octagon, an 18-piece path set and a building kit (floor, walls 1 to 3 high, doorways, stairs). Do sidescroller first |
| F8 rooms | confirmed | `create_room(theme, doors[1..8], view top-down/isometric/oblique, tile_size 16..64, pieces)` |
| F9 portraits | **corrected (weaker evidence)** | No portrait tool in the 44 tool pages or the part of the MCP docs that loaded; the claim rests on the home page only. Keep in Phase E as a question for Ronan, not a gap we have confirmed |
| F10 fonts | **corrected (weaker evidence)** | Same: no `create_font` seen in tool pages or the readable MCP docs. Park unless Ronan asks |
| F11 many references | confirmed, + why | `MAX_STYLE_SET = 3` because `facing_multiref` has three picture slots (`core/generate.py:88`). PixelLab's 64 references at 32 px are packed as an 8×8 grid, which is the contact-sheet proposal |
| T1 candidates | confirmed | `generate.anchor()` has no count (`core/generate.py:123`). PixelLab's Pro image tools return **4 to 64 candidates per call** by canvas size; their standard tools return one |
| T2 compare takes | confirmed | `core/takes.py` lists and restores; no side-by-side view |
| T3 look controls | confirmed, stronger | Outline and shading are fixed inside the style sentences (`prompts/builder.py:35-37`: "bold dark outline, flat cel shading"). PixelLab enums to copy: outline *single color black / single color / selective / lineless*; shading *flat / basic / medium / detailed / highly detailed*; detail *low / medium / highly detailed*. Each wording still needs a measured run |
| T4 negative | **corrected: drop as specified** | `negative` is a template parameter (`comfy/templates.py:24`) that no caller passes. In the H3 image templates the sampler's negative is a `ConditioningZeroOut` and `cfg` is **1** at 6 steps (`templates/anchor_still.json` nodes 33/34; same wiring in `bridge_frame`, `facing_multiref`, `transition_pose`). At cfg 1 a negative prompt has no effect, and raising cfg slows every still and changes the look. If an *Avoid…* field is wanted, it has to be words in the positive prompt, and that needs a measured run. Otherwise drop T4 |
| T5 from a sketch | confirmed, + detail | PixelLab's strength scale: 0 to 300 rough colour guide, 300 to 400 rough shapes, 400 to 600 variations, 600 to 900 small edits (MCP `init_image_strength` 1 to 999, default 150). Our two-choice version (keep shapes / keep colours) stays the simpler start |
| T6 body type | confirmed | PixelLab presets: bipedal realistic, bipedal semi-chibi, quadrupedal tiny |
| T7 pixel editor | **corrected** | The **job palette is already shown as swatches** (`ui/static/pixel_editor.js:64`, filled at `:389`), and the canvas can be driven from the keyboard (arrows, Enter/Space). Undo/redo exist. Remove "job palette as swatches" from the proposal; the rest stands. Seen in the app: *Edit pixels* does open as a second dialog on top of the timeline dialog, and the timeline already has an **Onion skin** tick (the editor itself does not) |
| T8 symmetry | **corrected** | No symmetric *generation*, but an **asymmetry check** exists (`frames/layout.py:200`, warnings at `core/generate.py:429` and `core/stages.py:568`). Better proposal: a *Make symmetric* fix offered where that warning already fires, plus the tick on generation. Note facings already mirror E/W by policy |
| T9 drop / paste | confirmed | No `drop`, `dragover`, `paste` or `clipboardData` handler in `ui/static/` |
| T10 clean-up tools | confirmed, + detail | PixelLab's *Unzoom* takes 256 to 2048 px input and reduces colours in the same step; they also have *Correct pixel art*. Ours exist inside the pipeline only |
| T11 more actions | confirmed | Mannequin actions are `idle, walk, run, jump, attack` (`core/mannequin.py:18`). PixelLab templates seen include breathing-idle, taking-punch, running-slide, fireball |
| U1 shortcuts | confirmed | The only document key handler is Escape (`ui/static/index.html:3101`). PixelLab's own shortcuts are few (Quick Rotate *D*, skeleton edit *Ctrl+Space+E*), so this is about our critique more than parity |
| U2 drag to spin | **corrected** | The **sprite-stack viewer already rotates by drag** (`ui/static/index.html:2718`), so drop "the same control for sprite stacks". Seen in the app: Facings is a compass grid with an empty centre cell ("compass view"); clicking a view shows it large beside the anchor; no drag. The work is Facings and Export only. PixelLab Quick Rotate: drag left/right to rotate, up/down to tilt, snaps to 45°, Shift for free |
| U3, U4, U5 | confirmed | No change |
| U6 tags | confirmed | No tags or favourites on jobs or projects (`core/job.py`, `core/project.py`) |
| U7 batch | confirmed | — |
| U8 export payoff | confirmed | Export shows a "Last export" count line (`index.html:2491`); no atlas picture, playing clip, *Open folder* or *Copy path* |
| U9 progress | confirmed | ETA lives in the queue pill (`index.html:1036`) and as an estimate before animating (`:2164`), not on the card being rendered |
| U10 un-approve | confirmed | No un-approve in `core/` or the UI; re-rolling is the only way back |
| U11 help | confirmed | No link to the wiki from the app. PixelLab: `search_knowledge(query, limit)` |
| U12 map transitions | confirmed (code) | The terrain painter only counts them: "N missing transitions" (`ui/static/tileset_terrain.js:243`). *Make transition…* exists, but on a texture job (`ui/static/texture.js:64`), not in the painter |
| U13, U14 | not re-checked | Left as written |
| A1 job handles | **corrected** | `animate`, `stack` and `texture` already return task ids. **`animate_all` returns only a count** (`mcp_server.py:522`): fix that. `status(wait_seconds)` waits on one job only; cancel exists as studio operation `cancel-task`. PixelLab's shape to copy: `wait_for_jobs(timeout_seconds 5..540, min_finished)`, `list_jobs(include_recent)` |
| A2 see the result | **corrected** | `status(include_images=True)` already returns the stack rotation sheet too. `tileset`, `tilemap` and `texture` return no picture. PixelLab returns pictures by default (`get_object(include_preview=True)`, `view_map`, `edit_map(show=True)`) |
| A3 help search | confirmed | Plain text search over `docs/wiki/` is enough; no embedding model |
| A4 tool names | **corrected** | The MCP server has **50 tools**, not 32 (`mcp_server.py`), and `studio` wraps 34 HTTP operations (`studio.py:9`). The measurement with a small model still stands |
| A5 library queries | confirmed | — |

### Added rows (gaps the first pass missed)

| # | Gap | PixelLab | SpriteWaffle today | Proposal | Size |
|---|---|---|---|---|---|
| N1 | **Edit a whole animation from one instruction** | *Edit animation (Pro)* applies one text instruction to 2 to 16 frames; *Transfer outfit* puts an outfit on 2 to 15 frames | Make a variant of the anchor, then re-animate | Research: H3 edit per frame with the edited anchor as a shared reference, measured for flicker against the re-animate route. Only worth it if it beats re-animating on time | M-L + runs |
| N2 | **Re-run with these settings** | *Load previous settings* (seed and parameters from a .json) on several tools | The seed is shown on each take (`index.html:759`) and there is a Seed field, but nothing refills the form from a take | *Use these settings* on a take: refill description, seed, style and references, then queue. Fewer clicks for "the one before was better, try near it" | S |
| N3 | **Rectangle mask before painted mask** (part of F1) | `mask_x/y/width/height`, `crop_to_mask` default on | — | See F1 verdict | — |
| N4 | **Object from one direction to eight** | `expand_object_to_8_directions`, `create_1_direction_object` | Props go through anchor → facings / sprite stack | Level; no work. Listed so the builder does not re-open it |
| N5 | **Price / time before running** | `get_pro_flash_capabilities` (free cost check) | `estimate_animate`, `queue_eta` | Level; no work |
| N6 | **Sound effects and music** | MCP `create_sound_effect(prompt, seconds 0.5..30)`, music tools | None | Out of scope (needs an audio model). Added to section 6 unless Ronan wants it |
| N7 | **MCP results carry a picture by default** | `include_preview` defaults to true | `include_images` defaults to false | Part of A2: default to a small preview where the result is an image, capped in size |
| N8 | **Live shape preview before queueing** | *Create Tileset* shows a live tile-layout preview while the roundness / raggedness / transition dials move | The *Terrain transition* dialog has roughness and seed fields and no preview (`ui/static/texture.js:112-141`); you see the shape only after the tileset is made | A CPU-only preview of the mask shape in that dialog, redrawn as the dials move (no GPU) | S |

### Revised order

Changes from section 7: F3 moves up (the generator exists, only wiring is missing); T4 is dropped unless a
measured run says otherwise; A1/A2 shrink to the real gaps; N2 joins Phase A.

1. **Phase A, quick wins, no GPU:** U1 shortcuts, T9 drop/paste, U10 un-approve, N2 re-run settings,
   T2 compare takes, U8 export payoff, U9 progress, U11 help (+ A3), U13 badges, U6 tags,
   A1 (`animate_all` ids, `wait_for` across jobs), A2 + N7 (pictures from `tileset` / `tilemap` / `texture`).
2. **Phase B, sharper tools:** F3 *Fill between* wired to UI + HTTP + MCP, T1 candidates, T7 pixel editor
   (minus swatches), U3 Tools menu with T10, U2 drag to spin (Facings and Export only), T3 look controls (runs), T6 body type,
   T8 *Make symmetric* on the asymmetry warning, N8 transition shape preview.
3. **Phase C, the big three:** F1 masked inpaint (rectangle first), F6 playable test scene, U5 gallery + U7 batch.
4. **Phase D, more asset kinds:** F4 object states, F5 UI assets with states and 9-slice, F7 sidescroller
   tiles (then isometric), U4 quick sprite, U12 map transitions on demand.
5. **Phase E, research (measure first):** F2 pose authoring (mannequin route), T5 from a sketch, F11 many
   references, T11 more actions, N1 edit a whole animation, A4 tool names with a small model, F8 rooms,
   T4 only if Ronan wants a measured cfg test. F9 portraits and F10 fonts only if Ronan asks.

### Needs Ronan's approval (download, new model, new dependency or a policy call)

| Item | What it would need | Avoidable? |
|---|---|---|
| F2 pose, if the skeleton is estimated from the picture | A pose-estimation ComfyUI node pack and its weights (for example DWPose / OpenPose) | Yes: the mannequin route in the F2 row needs nothing new. Approve only if that route fails its measurement |
| Section 9 q3, pixel-sprite LoRA | A LoRA download and a measured A/B (AGENTS.md: no LoRA without a proven gain) | It is the question itself |
| F10 fonts as .ttf | A font-writing Python library | Yes: bitmap font (PNG + `.fnt`) needs nothing |
| N6 sound and music | An audio generation model | Not proposed |
| T4 at cfg above 1 | No download, but slower stills and a changed look on every anchor | Drop T4 instead |
| U14 phone review on the LAN | No download; opens the server beyond `127.0.0.1` (security call) | Ronan decides |
| F7 seamless edges | The seamless-tiling ComfyUI nodes are **already approved** (2026-11-26); no new ask unless another pack is needed | — |

Everything else in Phases A to D runs on what is installed (H3, SAM 3, TRELLIS.2, Qwen3-VL, our pixelizer,
plain JS in the one HTML file).

### Build log (Ronan approved starting Phase A, 2026-12-06)

NEXT: (2026-12-06, afternoon) Built and committed on main, not pushed, since the overnight run: the UI
audit's top five (`ac41a8a`), clean-up tools on any picture without a job (U3/T10, `0194599`), pixel editor
tools (T7: line, rectangle, mirror, move selection, flip, neighbour ghost), and the rest of the UI audit's
small findings (see the last build-log entry for what was left out and why). Un-archive is built too. Not built: U13, T8 (mirror brush
covers it), N8, N2 full refill, T2 crop compare, T1, Phases C to E, and the rest of
`docs/UI_AUDIT_2026-12-06.md` below its top five. Waiting on Ronan: pick what to build next; look at the Fill
between result (`docs/img/fill_between_check.png`: frame 003, the new frame, frame 004) and say whether the
pose is good enough; try the editor tools with a real mouse; the PixelLab in-app walkthrough still needs him
signed in. Build-log entries below still belong in DECISIONS.md once the other session's edit to it is
committed.

DECISIONS.md has another session's uncommitted edits, so the entries live here until that is committed;
move them across then.

- **U1 keyboard shortcuts: built and committed** (`ui/static/index.html`, test in `tests/test_ui.py`).
  A approve, R re-roll, ← → previous/next view or clip, Space pause/play previews, E edit timeline, ? shows
  the list. Each key clicks a control already on the page, so it can do no more than that button.
  What now refuses: keys do nothing while typing in a field, while any dialog is open, with Ctrl/Alt/Meta,
  or on key repeat (arrows excepted); **R will not re-roll an approved anchor** (it says to use the button).
  Real run on a scratch server with the sample knight: arrows stepped NW → N → NE → N; a key sent to the
  search box and one sent with the shortcuts dialog open changed nothing; Space froze and resumed the idle
  preview; E opened "S · idle timeline"; R reached the selected view's Re-roll (click handler stubbed, so no
  GPU job was queued). A was not exercised live (the sample's steps are already approved).
  Tests: 485 passed before the change, 486 after (one new test), exit code 0.
  Known limit: on Animations the arrows follow keyboard focus; after a mouse click elsewhere they start again
  from the first selected clip.

- **T9 drop or paste an image: built and committed** (`ui/static/index.html`, test in `tests/test_ui.py`).
  A dropped or pasted picture goes to the control that already takes a file where you are: on Anchor, the
  import file input; in the reference library, the *Add image* form; anywhere else, *New asset* with the
  name filled from the file name, and the picture queued as that job's anchor import. No new server route.
  What now refuses: anything but PNG / JPEG / WebP, empty files and files over 16 MiB; a drop while another
  panel is open ("Close this panel first"); a drop with no project picked. Pasting on an Anchor that
  already has a picture still asks before replacing it. The imported picture lands in **review**, never
  approved. Tilesets, textures and effects ignore the picture (they do not start with an anchor). Text
  pastes are untouched, and a dropped file no longer makes the browser leave the app.
  Real run on a scratch server: dropping "Drop Test.png" on Home opened New asset named `drop_test`; Create
  made the job and the picture appeared on Anchor in review; a paste on that Anchor raised the replace
  prompt; a paste in the reference library opened the form with the file set; a `.txt` drop was refused.
  Events were synthetic (script-made drop and paste), not a real mouse drag or Ctrl+V.
  Tests: 487 passed, exit code 0 (one new test).

- **N2 re-run with a take's settings: seed only, built and committed** (`ui/static/index.html`, test in
  `tests/test_ui.py`). Each earlier **anchor** take with a seed gets a *Use seed* button. It fills the Seed
  field and puts the cursor in the description; nothing is queued and nothing is replaced.
  **Smaller than the plan row.** The server sends the UI only a take's seed (`ui/server.py:399`), and
  `server.py` is still held by another session. The take does record the full prompt and the project
  reference ids (`core/generate.py:49-59`), but not the description as typed. Still to do once `server.py`
  is free: send the take's prompt and reference ids too, and refill style references from them.
  Facings takes get no button: Facings has no Seed field, and the same seed with the same prompt would only
  redraw the same picture (which *Use this* already restores).
  Real run on a scratch server: a take with seed 417 (written by hand into the scratch job's take index, as
  the scratch jobs had no generated take) showed *Use seed*; clicking it set Seed to 417, focused the
  description and left the queue at 0.
  Tests: 488 passed, exit code 0 (one new test).

- **T2 compare takes: built and committed** (`ui/static/index.html`, test in `tests/test_ui.py`).
  *Compare with current…* in the "earlier takes" list of the anchor and of each facing opens the current
  picture beside a take at one shared zoom. Left/right (keys or buttons) step through the takes; *Flicker*
  swaps the two in place twice a second; *Use this take* is the list's own restore, so it still asks first.
  Comparing only looks: no request is sent. Clips get no button (takes of a clip have no still).
  **Zoom caveat:** the zoom is a whole number only when the picture fits at 1× or more. The stills here are
  1024 px green-screen masters, so on a 1440 px window both showed at 540 px (about 0.53×), equal but not
  whole-number. Comparing the cropped sprite instead needs the server to send a same-box crop of each take.
  Real run on a scratch server (sample knight, two takes written by hand for NE from the N and E pictures):
  the two pictures sat side by side at 540 px each; arrows stepped take 1 → 2 → 1 and the *Use this take*
  target followed; Flicker alternated "Current" and "Take 1 of 2" in one place; Close, Escape and *Use this
  take* (prompt declined) each closed it and gave the dialog its normal width back.
  Tests: 489 passed, exit code 0 (one new test).

- **U9 progress where you are looking: built and committed** (`ui/static/index.html`, test in
  `tests/test_ui.py`). The open job shows one line above its pane for each of its running tasks ("Working
  on action · attack · E", a bar, "about 20 s left"), and the clip card being rendered shows the same bar
  and says "Rendering" instead of "Queued". The estimate is this machine's usual time for that stage
  (`queue.typical`, already in the status poll), so no new request and no server change.
  What it will not claim: the bar stops at 97 % and says "taking longer than usual" past the usual time;
  a stage with no usual time shows an indeterminate bar and the seconds so far; another job's render is
  not shown on this job.
  Limits: the bar is time against the usual time, not real sampler progress from ComfyUI. Facing re-rolls
  show on the line above the pane only, not on the one card, because the status poll does not say which
  facing a `facings` task is drawing. It moves once per status poll (2.5 s).
  Real run on a scratch server: **no real render was queued.** A made-up running task (action attack E,
  started 40 s earlier, usual 60 s) drew the line and the card bar at 0.667 with "about 20 s left"; a task
  far past its usual time said "taking longer than usual"; an unknown stage showed "40 s so far"; a task
  of another job did not appear. It still needs watching once on a real render.
  Tests: 490 passed, exit code 0 (one new test).

- **A1 job handles for agents: built and committed** (`mcp_server.py`, tests in `tests/test_mcp.py`,
  row in `docs/wiki/Interfaces.md`). `animate_all` now also returns `task_ids` (the `tasks` count is kept,
  so nothing that read it breaks). New MCP tool `wait_for(task_ids, timeout_seconds=240)`: blocks until
  every listed task is done, failed or cancelled, or the timeout passes (capped at 900 s); the ids may
  belong to different jobs. Returns `finished`, `waited_seconds`, and each task's job, stage, status and
  error. MCP tools: 50 → 51.
  What now refuses: an empty id list; an id that is not a queue id (a path such as `../job` is refused
  before any file is read, since the queue builds a file name from the id); an unknown id.
  Waiting approves nothing. No HTTP or CLI twin: those already have `/api/queue` and `worker --once`.
  Real run on the scratch jobs with a real worker: two CPU-only `qa` tasks on two jobs came back
  `finished: false` (both queued) at timeout 0, then `finished: true` after 3.0 s with one `done` and one
  `failed` carrying its error (that clip did not exist, on purpose). Not run from a real agent client.
  Tests: 493 passed, exit code 0 (three new). One test failed on the first full run: the wiki must name
  every MCP tool in backticks (`tests/test_studio.py`), and the new row wrote it as a call; fixed.

- **A2 let the agent see tile work: built and committed** (`core/tilemap.py`, `mcp_server.py`, tests in
  `tests/test_tilemap.py`, row in `docs/wiki/Interfaces.md`). New `tilemap.render(job, map_id)`: the saved
  map as one RGBA picture at 1× (terrain, extra layers, each object's active state tile). New MCP tool
  `tile_image(character, job_id, kind, map_id, max_size)`: `kind='tileset'` the imported sheet, `'map'`
  the rendered map, `'texture'` a texture job's first tile repeated 3 × 3 so seams show. MCP tools 51 → 52.
  **Different from the plan row:** it is one new tool, not picture returns added to `tileset` / `tilemap` /
  `texture`. Those return a dict, and mixing a picture in would change what existing callers get back.
  `project_reference_image` set the same pattern. N7 (pictures by default) is therefore not done.
  What refuses: `kind='map'` without `map_id`; an unknown kind; a job that is not a tileset; a texture
  job with no tile yet. Layers or objects placed on an older tile sheet are **not drawn** (their ids would
  point at other tiles), where export refuses outright. Unresolved cells are transparent. The picture is
  shrunk to `max_size` (64 to 2048) and never enlarged. Looking writes nothing.
  No map renderer existed before: the browser paints maps on a canvas. No HTTP or CLI twin was added.
  Real run through the MCP server on a hand-made scratch tileset (4 tiles of 16 px) with a 6 × 4 map: the
  sheet came back 64 × 16 and the map 96 × 64; viewed at 6×, grass, water, the two flowers and the chest sat
  in the right cells and the grass/water border, which has no transition tile, was transparent. Ronan's
  real jobs have no saved map or texture tile, so none was rendered; `kind='texture'` ran in the test only.
  Tests: 495 passed, exit code 0 (two new); an object assertion was added to one of them afterwards and
  that file re-run alone (9 passed).

- **U10 Un-approve (2026-12-06): built and committed.** `generate.unapprove` puts an approved stage back to
  review and deletes nothing; it returns `built_from_it` (later stages and a clip count) so the person knows
  what to look at again. Reachable as `POST …/unapprove`, CLI `unapprove`, MCP `unapprove`, studio
  `unapprove-stage`, and an Un-approve button on Anchor, Facings and extra views. Refuses a stage that is not
  approved. Checked in the page on the scratch knight job (Anchor: button, toast, Approve button back).
  Not done: no button on the ortho views step; the Facings and views buttons were seen but not clicked.
  `server.py` was staged without the other session's size-preview lines (scratchpad `stage_server.py`).

- **U6 Tags on jobs (2026-12-06): built and committed.** Free tags stored as `tags` in `job.json`
  (`project.set_tags`: lower-cased, trimmed, de-duplicated; at most 12 tags of 32 letters; commas, quotes,
  slashes and angle brackets refused). `/api/jobs` rows carry them; Job settings has a Tags field; the sidebar
  shows them as chips and its search matches them. Also `POST …/tags`, CLI `tags`, MCP `tags`, studio
  `set-job-tags`. Checked in the page on the scratch knight job (set, de-duplicated, found by search).
  Not done: no star button (a favourite is just a tag you type), no tag filter menu, no tags on projects,
  and A5 (one library query by type, tag, state) is still open.

- **U11 Help in the app, with A3 for agents (2026-12-06): built and committed (same commit as U8).**
  `core/help.py` lists, reads and searches the Markdown pages in `docs/wiki`. Project → Help opens the
  Guide; Help beside a job's tabs opens the Workflows section for that tab. Pages render inside the dialog
  (small Markdown renderer in the page, links between pages stay in the dialog), with a search box. Also
  `GET /api/help`, `GET /api/help/{page}`, CLI `docs`, MCP `help`, studio `help` and `help-page`. Refuses a
  page name that is not a wiki file (404). Checked in the page: Export tab opened at "Engines", search for
  "palette" listed sections and opened one. Search is all-words substring matching, so "foot sliding" finds
  nothing; an install without `docs/wiki` gets a toast instead of help. Not done: a "?" by each section heading.
- **U8 Export payoff (2026-12-06): built and committed (same commit as U11).** After an export the Export tab
  shows the first atlas page and one processed clip playing, and the Files line has Open folder and Copy path.
  `POST …/open_folder` opens only the job's own `06_export` (the job folder if that is missing) in the file
  manager of the machine the app runs on; a path in the request is ignored. Studio `open-job-folder`; no CLI or
  MCP tool, since it acts on the desktop. Checked on the scratch knight job after a real export (4 animations):
  both pictures showed, Copy path gave a backslash path. Open folder was not clicked for real (tests stub it).
  Not done: the item, effect, tileset and texture export panes have no preview or buttons.
- **U13 Badge wording (2026-12-06): not built.** The plan cites critique items F10 and F13, and that critique
  is not in the repo. Folded into the UI audit instead of guessing.

- **F3 Fill between (2026-12-06): built and committed.** `frame_repair.fill_between` takes a timeline frame
  and the one after it (the first after the last), finds both retained masters, renders the existing
  `generate.bridge` clip between them, pixelizes the middle frame with the first frame's recorded recipe and
  inserts it after that frame as a timeline insertion (Undo order removes it; no source frame changes).
  Queue stage `fill` (GPU, typical 30 s); timeline button "Fill between…" (asks first, then the frame appears
  when rendered); CLI `fill-between`; MCP `fill_between`; HTTP `run` with stage `fill`.
  Refuses: an unknown or inserted frame, a frame with no retained master, two frames from one source frame.
  **Measured, one real run** on a scratch copy of `human/body1_leather_vest`, E walk, between 003 and 004,
  seed 7: 800 px bridge still, inserted as `insert-1` at 104 px, same palette, scale and foot line as its
  neighbours. The pose is a full wide stride, larger than the step between the two frames: the 1 s clip
  walks on and its middle frame is not a strict in-between. Picture:
  `docs/img/fill_between_check.png` (003, new, 004). For Ronan to judge; a shorter clip (`seconds`) may give a
  closer in-between but needs its own measured runs. The timeline button itself was not clicked in the page.

- **U2 Drag to spin on Facings (2026-12-06): built and committed.** Dragging sideways on the big facing on
  the Facings stage steps through the facings (36 px per step, same ring as the arrow keys); the click that
  ends a drag does not open the enlarged view. It only selects. Checked with synthetic pointer events on a
  scratch copy of a real job (NW → N → NE → E, back to NE). Not tried with a real mouse or touch. Not done:
  nothing on Export, which has no per-facing viewer to turn.
- **T8 Make symmetric (2026-12-06): not built, on purpose.** The asymmetry warning is about mirrored facings
  swapping a bag or weapon; its stated remedy is to untick mirroring. Mirroring half of an approved anchor
  onto the other half would rewrite approved art. Recommendation in the UI audit: a mirror brush in the
  pixel editor instead.
- **T7 pixel editor tools, U3 Tools menu with T10, N8, N2 full refill, T2 crop compare, T1 and Phases C to E
  (2026-12-06): not built this session.** Left for after Ronan has read the UI audit, which changes where
  several of them should live.

- **UI audit (2026-12-06): written, `docs/UI_AUDIT_2026-12-06.md`.** Walked home, header, queue, the Project
  menu's dialogs, New asset, a real job's four tabs, the timeline, the pixel editor, a tileset job, Help and
  Facings at phone width on the scratch server. Not opened: effect, prop, texture and item workspaces.
  Two small fixes made while there: the job Help button moved to the right of the tab row, and the Help
  search example changed to one that finds something.

- **UI audit top five (2026-12-07): built and committed.** (1) Animations: Generate animations is now above
  the clips, each action folds (Fold all / Open all), and "To check only" shows just the clips QA flagged.
  (2) The header's sidebar toggle is "Job list", outlined while the list shows and marked "(hidden)" when not.
  (3) The Project menu keeps project things (switch, style guide, palette, references, motion library, cast
  heights); Disk use and ComfyUI nodes moved to a new Tools menu; Help is a header button. (4) Queue rows read
  "QA check · drop_test · S nope" with a one-line plain reason; stage name, arguments and the raw error are
  behind Details; Clear failed asks first. (5) "Fit to sprite" on Animations crops each card and the stage to
  the artwork (one box per action so a row keeps one scale); a view only, on by default, remembered per
  browser, Chromium only (`object-view-box`). Checked in the page on the scratch copy of
  `human/body1_leather_vest`: 40 cards cropped, stage at whole 7x, 11 cards with "To check only", fold and
  reopen, one menu open at a time, queue wording. Not done: fit to sprite in the timeline (its onion-skin
  ghosts are backgrounds and would no longer line up) and in the pixel editor; Motion library stayed under
  Project because a test pins it there; Firefox and Safari keep the whole cell.

#### Clean-up tools on any picture, no job (U3 / T10) (2026-12-06)

Built: `spritewaffle/core/cleanup_tools.py` with four tools on one picture: `remove_background` (the keyer),
`pixelize` (the pixelizer), `reduce_colours` (the palette fitter, same size, background not keyed), `resize`
(whole steps 2 to 8 either way, nearest neighbour). Reachable from Tools → Clean up a picture (choose, drop or
paste; before and after; "Use result as the picture" chains tools; Download PNG), `POST /api/tools/cleanup`,
CLI `cleanup TOOL SOURCE DEST`, MCP `cleanup_image`, studio `clean-up-image`. No job is made and the server
stores nothing.

Refuses: an unknown tool; colours outside 2 to 64 or an unknown palette name; a scale that is not a whole step
or a shrink that does not divide both sides; a result over 4096 px; pixelize on a picture with no pixel grid
unless a sprite height is given (it used to return the picture unchanged, which read as "did nothing");
remove background on a picture that is already transparent; CLI/MCP writing over the source or to a non-PNG.

Checked in the page on the scratch server: a 2048 px picture pixelized to 108 px with 14 colours, and with the
gameboy palette to 4; remove background; resize 4×; chaining through "Use result". Tests: 505 passed.
Not checked: the Download link was seen with its data, not clicked.

#### Pixel editor tools (T7) (2026-12-06)

Built in `spritewaffle/ui/static/pixel_editor.js` (page only; saving still goes through the existing `paint`
operation, so HTTP, CLI and MCP are unchanged):

- **Line** and **Rectangle** (outline): drag from one end to the other with a live preview; with the keyboard,
  Enter sets the first corner, arrows move, Enter again finishes, Escape cancels.
- **Mirror**: every drawn pixel is also drawn across the frame's centre column (pencil, eraser, restore, line,
  rectangle). This is the answer to T8 "make symmetric" without rewriting an approved anchor.
- **Move selection**: four arrow buttons move the selected pixels one pixel; what they leave becomes
  transparent, clear pixels do not overwrite. Refuses at the edge of the frame with a message.
- **Flip ↔**: mirrors the selection, or the whole frame when nothing is selected.
- **Ghost**: shows the previous or next frame of the clip at 40% over the canvas (`timeline.js` passes the
  neighbours' URLs; the field is hidden when the editor is opened without neighbours).
- Undo entries now keep each pixel's value before and after, because one edit can write many colours
  (move, flip, mirrored restore). Undo and redo of a move also put the selection box back.

Checked in the page on the scratch copy of `human/body1_leather_vest`, E walk frame 000, with synthetic
pointer and key events (tests: 506 passed): mirrored line 2..12 gave 22 pixels on both sides; undo and redo; rectangle outline
with an empty middle; move right then undo (box follows); edge refusal; whole-frame flip; ghost image at the
canvas size; keyboard line; save went to replacement history. Not checked: a real mouse or pen.
Not built: move by dragging, fill for shapes, a ghost of both neighbours at once, mirror top-to-bottom.

#### UI audit: the rest of the findings (2026-12-06)

Built from `docs/UI_AUDIT_2026-12-06.md`, below its top five. Page only unless said.

- **Home**: the nine "New …" buttons are gone (one "New asset…" beside Quick character); "Recent work" shows
  the last 12 jobs with picture, type, steps done and "needs review". Home now redraws when the job list
  loads (before, "Waiting for you" could stay empty until the next poll).
- **Sidebar**: tags look like tags (outlined, `#`), and Filters has a tag picker once a job has a tag. A
  tileset job has a thumbnail (its first sheet; `server.py` `thumb`).
- **Header**: Appearance moved into the Tools menu on every screen size (the phone-only copy is removed).
- **New asset**: a "What is it?" line that becomes the description on Anchor (the API already took
  `description`); the Create button stays in view at the bottom of the dialog.
- **Anchor**: once approved, Import and Generate fold under "Replace this anchor…". On a variant the lower
  button now reads "Draw from the description alone" (it ignores the variant's change; `core/queue.py`
  `anchor`), and the small item picture has a tooltip.
- **Facings**: "Re-draw sheet" / "Re-generate all" moved down to a labelled Options row, away from
  Un-approve and Continue. Before anything is drawn it stays in the heading as the main button.
- **Animations**: Turntable, Lighting maps, Shadows and Align feet are real buttons labelled "Whole job".
- **Timeline**: dialog up to 88rem wide, frame column wider (12 frames of a 104 px clip fit at 1440 px; 13
  still scroll); buttons grouped Add / Order / Undo-Redo; "From a PNG…" in Add opens the file chooser;
  the Fill between button reads "Rendering after 003…" until the frame arrives.
- **Pixel editor**: wider dialog, taller canvas, opens at 4× instead of 3× for a 104 px frame at 900 px.
- **Export**: options split into "What" and "Atlas"; a thin atlas is shown enlarged (up to 4×) in a scroll box.
- **Job settings**: the closed heading shows size and style; the archive question says where the job goes.
- **Tileset**: heading is "Tileset" (was "Tile sheet" twice); the section row stays in view and marks the
  section on screen.
- **Help**: search falls back to any-word matches when no section has every word (`core/help.py`).
- **Reference library**: the empty state says what a reference is and where it is used.

Found on the way: my first tileset thumbnail picked up its own cache file and failed on the second call
(a 500 on `/api/jobs`); fixed and tested before commit.

Checked in the page on the scratch server at 1440 × 900: every item above except the Fill between label
(needs a render) and the reference empty state. Tests: 509 passed.

Not built, and why:
- Un-archive: there is no route for it anywhere (the audit wrongly said Disk use had one). Needs
  UI + HTTP + CLI + MCP; the confirmation now says to move the folder back by hand.
- Palette section moved out of Animations; "Insert PNG after" / "Replace frame" moved beside the other
  insert buttons (a shortcut was added instead); item, effect, tileset and texture export previews.
- Jump clips' "height changes" warning: a threshold change, needs a measured run first.
- The green square on a variant's Anchor: it is the fitted item's picture on its key colour; whether to
  show it cut out is Ronan's call.
- Tileset real tabs, U12 missing-transition pairs, T1 candidates, U7 batch actions, N8, F6: each its own job.
- Motion library stays in the Project menu (a test pins it there).

#### Un-archive (2026-12-06)

Archiving a job had no way back except moving the folder by hand. Built `storage.restore_archived`
(`core/storage.py`), reachable from Tools → Disk use → Archived jobs → Restore, `POST /api/storage/restore`,
CLI `unarchive CHAR/JOB`, MCP `unarchive_job`, studio `restore-archived-job`. The archive question on Job
settings now points at it.

Refuses: an id that is not `character/job` or points outside `_archive`; an archived job that does not exist;
a restore when a job with that name is already in the job list (the archived copy is left untouched).

Checked in the page on the scratch server: archived the throwaway `audit_probe` job, it left the list,
Restore in Disk use brought it back and the archived table emptied.

#### Export previews for the other asset types (2026-12-06)

The character export showed its atlas, a playing clip, Open folder and Copy path; item, effect, tileset and
texture exports showed only a file list. Three shared helpers in `index.html` (`exportFolderRow`,
`bindExportFolder`, `exportPictures`) now serve every type. Page only; no route changed.

- **Item**: the exported front and back pictures, enlarged by whole steps, plus the folder row.
- **Effect**: already showed its preview and flipbook sheet; gets the folder row.
- **Texture**: the exported PNGs (up to four) above the file list, plus the folder row.
- **Tileset**: the folder row, shown once something is exported (the sheet is already drawn on the page).

Checked in the page on the scratch server with copies of `slash/v1` (effect) and `leather_vest/v1` (item,
exported there: 39 × 48 shown at 3×) and the scratch tileset (row appears after Export tileset).
Not checked: texture (no texture job to copy; covered by the string test only), and the Open folder click.
Prop (sprite stack) jobs use the character Export tab; their stack views have no preview there yet.

#### Palette moved from Animations to Job settings (2026-12-06)

The palette applies to every facing and action of a job but sat at the bottom of the Animations tab. It is
now a block in Job settings (`paletteSettings`, `bindPalette` in `index.html`), reachable from every tab,
for pixel-style jobs whose type has an Animations step. Same controls and ids (Rebuild, preset, load from
file, use project palette, Apply to clips); no route changed. The closed Job settings heading shows the
colour count and "some clips differ" when clips are out of step. Animations keeps a one-line warning in that
case with a button that opens Job settings at the palette.

Checked in the page on the scratch knight: no palette controls on Animations, 16 swatches and 11 presets in
Job settings, Rebuild from facings ran ("Palette updated") and the settings stayed open; the warning then
read "4 clips use other colours". Not clicked: Apply to clips (it queues a re-pixelize).

### Still to do before building

- Step 2, the in-app walkthrough with Ronan signed in (clicks, layout, screenshots to `docs/screenshots/pixellab/`).
- T8: the asymmetry warning is visible on the sample knight's Facings tab ("anchor is asymmetric… mirrored
  facings will flip that detail"), which is where a *Make symmetric* button would go.
- If exact PixelLab parameter ranges matter for a row being built, read `https://api.pixellab.ai/v2/openapi.json`
  and the four `/docs/options/` value pages.

---

## 1. How they differ at the root

| | SpriteWaffle | PixelLab |
|---|---|---|
| Where it runs | Local: FastAPI + one HTML file on `127.0.0.1:8765`, ComfyUI on the 4090 | Cloud service; browser, Aseprite plugin, API, remote MCP |
| Cost | Free per render | Subscription: free trial, then $12 / $24 / $50 a month with monthly generation limits |
| Models | General models steered by prompts and code (H3 image/video, SAM 3, TRELLIS.2, Qwen3-VL) plus our pixelizer | Their own pixel-art models (PixFlux, BitForge, "Pro" tools) |
| Speed | Minutes per clip, queued | Fast; paid tiers run 10 to 20 background jobs at once |
| Shape of the app | **A pipeline.** One app; job browser on the left; each job walks anchor → facings → animations → export; a person approves each step | **A toolbox.** Several separate surfaces (Simple Creator, Character Creator, Map Workshop, Pixelorama editor, Aseprite plugin). In the editors you sit on a canvas, pick a tool from a menu grouped by verb (Create image, Edit, Rotate, Animate, Map, Inpaint) and fill in a short form |
| Unit of work | A job with takes, QA, manifest, freshness checks | A generation on a canvas or layer; a library of characters, objects and images |
| Strength | Consistency across many assets; engine-ready exports (Unity, Godot, Tiled, LDtk, Phaser, .aseprite); depth/normal maps, shadows, collision; 16 to 32 views; sprite stacks | One-off speed; touching up part of an image; pose control; breadth of asset kinds (UI, fonts, portraits, rooms, iso and hex tiles) |

**What that means for this plan:** PixelLab's lead is mostly in *small, quick, local edits* and *breadth*.
SpriteWaffle's lead is *depth and control*. The cheap wins are the ones that make our existing depth
quicker to drive (sections 3 and 4), not the big new asset types (section 2).

---

## 2. Features PixelLab has that SpriteWaffle does not

Size: S = a day or less, M = a few days, L = a week or more / research. "Local route" is a suggestion
that stays inside the hard rules (ComfyUI only, additive, measured); the builder may find a better one.

| # | Feature | PixelLab | SpriteWaffle today | Local route | Size |
|---|---|---|---|---|---|
| F1 | **Masked inpaint / edit a region** | Paint black on an Inpainting layer; only that area changes; also text edits of a whole image. Works in Inpaint, Style, Map, Rotate and Animation tools | Hand pixel editor, Restore brush, and *Make a variant* (H3 image edit of the whole image). No mask | Paint a mask in the viewer (or click an object with SAM 3) → H3 image edit on the 2048 px master → composite **only** the masked area back → re-pixelize with the job palette → saved as a new take. Start with anchor and one facing; tiles later | M |
| F2 | **Pose control** (animate with skeleton, re-pose, pose to image) | Skeleton templates or a posed skeleton drive the frames | H3 video, custom action text, 6 library driving clips, 3D mannequin clips, flow / TARA transfer. No way to *author* a pose | A pose editor that poses the existing 3D mannequin at a few keyframes → mannequin driving clip → the TARA / flow transfer we already have. Measure first with one hand-made 4-keyframe clip before building any editor | L |
| F3 | **In-betweens** (interpolate two keyframes; edit 2 to 16 frames at once) | Interpolation and Edit animation (Pro) | Timeline editor, frame repair; an FL2VA template exists but is used for loops, not offered on the timeline (**check**) | Timeline: select two frames → *Fill between* → FL2VA → the new frames arrive as a take to accept or discard | M |
| F4 | **Object states and object animation** (chest open/closed, lamp lit/unlit, animated props) | `create_map_object`, object states, `animate_object`, 1-direction and 8-direction objects | Props: anchor → sprite stack → export, plus wind sway. Map objects have named states, but the art for each state is brought in by hand (**check**) | Prop job gets a *States* list: each state is an H3 image edit of the approved anchor ("same chest, lid open"), same palette; optional short clip between two states; exported with the state names the map-object system already uses | M |
| F5 | **UI assets** (buttons, bars, panels, icons) | Create UI elements, `create_ui_asset(elements=[...])` | None | New asset type `ui`: generate a sheet on green → key → pixelize to the project palette → slice into named elements → 9-slice margin editor → export with Godot StyleBoxTexture and Unity sprite borders | M |
| F6 | **Playable test scene** | Home page demo: walk, attack and jump a generated character on a generated tileset, top-down or side-on | None; previews are per clip | *Try it* page: pick a character and a map → a canvas where arrow keys walk it in 4/8 directions with our collision shapes, attached effects on attack, shadows on. Plain JS, no dependency. Shows foot point, scale and palette clashes that single previews hide | M |
| F7 | **More tile kinds** | Top-down, **sidescroller**, **isometric**, hex, octagon tiles; path tiles; building kit | Square top-down: corner, blob, edge and path sets, collision incl. slopes and one-way platforms. No sidescroller or isometric tile generation (**check**) | Sidescroller set: ground top, fill, underside, platform ends, built from one texture plus a top-surface lip. Isometric: diamond-masked tile from a 2:1 texture. Each its own small plan | M each |
| F8 | **Rooms and map-aware objects** | `create_room(doors=[...])`, `cut_out_room_furniture`, map object generated against a background image, *extend map* | Maps are painted from tiles; objects are placed from an atlas | (a) *Generate an object for this spot*: a crop of the map goes in as the style reference. (b) Room image → SAM 3 cuts furniture out into prop jobs. (b) is experimental | M / L |
| F9 | **Portraits** | Portrait from a character, mood variants, talking GIF, lip sync | None | Portrait from the approved anchor (H3 image edit: head and shoulders, same palette), a few mood variants. Lip sync is out of scope | M |
| F10 | **Pixel fonts** | `create_font` returns a .ttf | None | Glyph sheet → slice → bitmap font (PNG + `.fnt`), which engines load directly. A .ttf needs a font library (a new dependency), so skip it. Low priority unless Ronan wants it | M |
| F11 | **Style from many references** | Up to 64 style images at 32 px, 16 at 64 px, 4 at 128 px | Style sets of 2 or 3 references | Pack N small approved sprites into one contact sheet used as a single reference. Needs a measured A/B before it is offered | S + run |

Already level or ahead, so **no work**: 4/8-direction characters (we go to 32 views), terrain transitions,
seamless textures, normal maps, palette reduction, paper-doll items and outfits, effects, MCP + API.

---

## 3. Tool and function improvements (making existing tools better)

| # | Improvement | What PixelLab does | SpriteWaffle today | Proposal | Size |
|---|---|---|---|---|---|
| T1 | **Several candidates per run** | Cheap, fast generations invite picking from a few | One take per run; re-roll keeps earlier takes | *Count* (1 to 4) on Anchor and on a single-view re-roll; results shown as a pick grid; the time estimate we already have is shown before queueing | S-M |
| T2 | **Compare takes** | Layers and frames sit side by side on a canvas | "Earlier takes" list with *use this one* | A/B view: two takes at the same whole-number zoom, side by side, with a flicker toggle; arrow keys to step through takes | S |
| T3 | **Look controls as fields** | Outline (black / single colour / selective / lineless), shading (flat to highly detailed), detail (low / medium / high) are dropdowns | Four art styles plus free-text art direction | The same three dropdowns on the style guide and New asset, feeding the prompt builder; saved in the project style. Each wording needs a measured run (Prompting-Lessons) | S + runs |
| T4 | **Negative description** | A field on most tools | No user-facing field (**check** `comfy/templates.py`: one mention of "negative") | Optional *Avoid…* field per job and per re-roll, if the H3 workflows accept one. If they do not, say so in the plan and drop it | S |
| T5 | **Start from a rough image** | Init image with a strength dial (rough colour guide → small changes to a nearly finished piece) | Import an image as the anchor as-is, or use it as a style reference | *From a sketch*: a rough drawing plus a description → H3 image edit → a finished anchor for review. One strength-like choice (keep shapes / keep colours only). Measure on 3 sketches | M + runs |
| T6 | **Body type at creation** | Character type presets (realistic biped, semi-chibi, tiny quadruped…) | Size mannequins in New asset; adult and chibi mannequins; body plans only in 3D views | A *Proportions* row beside the size mannequins (chibi / semi-chibi / realistic) that sets the anchor wording and picks the matching mannequin for driving clips | S-M |
| T7 | **Pixel editor tools** | Full Pixelorama / Aseprite toolset around the AI tools | Pencil, eraser, restore, fill, pick colour, select; undo/redo; it opens as a dialog on top of the timeline dialog; the screenshot shows two colour swatches, source not confirmed (**check**) | Add line, rectangle, move selection, flip H/V, copy and paste between frames, mirror drawing, replace colour, the **job palette as swatches** if it is not already, onion skin inside the editor, *apply to all frames*. Make it a full pane instead of a dialog over a dialog | M |
| T8 | **Force symmetry** | An option on generation | None for generation (**check**) | *Symmetric* tick for front-facing anchors, items, UI pieces and tiles: mirror the cleaner half after pixelizing | S |
| T9 | **Drop or paste an image** | Canvas tools take pasted and dropped images | File chooser or a typed path; no drop or paste handlers found | Drop a PNG on Home → *New asset from this image*; paste from the clipboard on Anchor and in the reference library | S |
| T10 | **Standalone clean-up tools** | Image to pixel art, Unzoom (recover the true grid of upscaled pixel art), Correct pixel art, Reduce colours, Remove background, each a tool on its own | All of this exists inside the pipeline (`pixel/grid.py`, `cleanup.py`, `quantize.py`, `chroma.py`) and as ComfyUI nodes, but only as part of a job | A *Tools* menu (see U3) exposing them on any dropped image, with before/after and a download; also CLI and MCP | S-M |
| T11 | **More one-click actions** | Templates incl. walk, run, idle, attack, thrust, cast spell | Presets: idle, walk, run, attack, jump (animals: idle, walk, run, pounce, sit, sleep) plus a free-text custom action | Add measured presets for hurt, die, cast, thrust, shoot, pick up. Each needs a real run and a motion-library entry | M + runs |

---

## 4. UI and workflow improvements

| # | Improvement | Why (PixelLab or our own audit) | Proposal | Size |
|---|---|---|---|---|
| U1 | **Keyboard shortcuts** | Their editors are shortcut-driven (Quick Rotate is one key). Our critique scores this 1 of 4 (F11): only Escape works | A approve, R re-roll, ← → previous/next view or take, Space play/pause, E edit pixels, ? shows the sheet. Never fire while typing in a field | S |
| U2 | **Drag to spin** | "Drag or swipe to spin" on their home page; Quick Rotate snaps every 45° | On Facings and Export: drag across the big sprite to step through 8 / 16 / 24 / 32 views; the same control for sprite stacks. Also fills the empty compass centre (F19) | S |
| U3 | **A Tools menu for one-off jobs** | Their whole product is entered by verb; ours only by asset | Header menu *Tools*: Pixelize an image, Reduce colours, Remove background, Slice a sheet, Make seamless, Lighting map from an image. No job needed; result downloads or becomes a job with one click | S-M |
| U4 | **Quick sprite** | Their Simple Creator is one box → one image, usable on a phone | Beside *Quick character…*: one description + a size → one pixelized sprite (icon, item, 1-direction prop), saved as a light job. Good for bulk icons | S-M |
| U5 | **Gallery view of a project** | Their library lists characters, objects and images with tags | A grid of large crisp thumbnails (idle plays on hover) as an alternative to the sidebar list; filter by type, tag, state; multi-select. Needed for the hundreds-of-assets goal | M |
| U6 | **Tags and favourites on jobs** | `update_character_tags`, `list_objects(tags=[...])` | Free tags on a job, shown in the browser and gallery, searchable; also from CLI/MCP | S |
| U7 | **Batch across jobs** | Paid tiers queue 10 to 20 jobs at once | From the gallery: add an action to every selected character, re-export all, re-pixelize all to a new palette, with one time estimate for the lot | M |
| U8 | **Export payoff** | Their creator has a built-in animation preview and sheet export | Critique F16: after Export show the atlas page and one playing clip, *Open folder* and *Copy path* | S |
| U9 | **Progress where you are looking** | Critique heuristic 1: GPU progress only in the queue pill | A progress bar on the card being rendered, with the estimate | S |
| U10 | **Undo an approval** | Critique heuristic 3 | *Un-approve* on anchor, facings and views, with a note of what it makes stale | S |
| U11 | **Help from inside the app** | They have "Ask AI" in docs and `search_help` over MCP. Critique F17: no route to the wiki | *Help* in the Project menu opening the wiki guide for the current tab; a "?" by each section heading | S |
| U12 | **Generate what the map is missing** | Map Workshop makes tilesets on demand while you draw | In the map painter, where two terrains meet with no transition set: offer *Make this transition* inline (queued) instead of only flagging it | M |
| U13 | **Badge wording and prompt visibility** | Critique F10, F13 | Type tags as neutral outlines, one vocabulary for state; first line of an edited prompt in the tooltip, edited prompts flagged | S |
| U14 | **Review from a phone** (question for Ronan) | Their Character Creator and Simple Creator work on phones; our layout already fits 390 px | The server binds `127.0.0.1` only, so a phone cannot reach it. A LAN option is a security decision, not a UI one: Ronan decides. If yes: off by default, a token, and a review-only screen (approve / re-roll / next) | S-M |

---

## 5. Agent (MCP / CLI) improvements

| # | Improvement | PixelLab | SpriteWaffle today | Proposal | Size |
|---|---|---|---|---|---|
| A1 | **Job handles** | Every creation tool returns a job id; `get_*`, `wait_for_jobs`, `list_jobs`, `cancel_job` | `generate` returns its task ids; `status(wait_seconds=…)` waits on one job; queue operations go through `studio` | Add `wait_for(task_ids, timeout)` that blocks on tasks across several jobs, and confirm the other queueing tools (`animate`, `texture`, `stack`…) return ids the same way (**check**) | S |
| A2 | **Let the agent see the result** | `view_map(id)` | `status(include_images=…)` returns thumbnails; `tilemap` returns map data only, no picture | A rendered map image from `tilemap`, and image returns on `tileset`, `texture` and `stack` where missing (**check** those three), at a size cap | S |
| A3 | **Help search** | `search_help` | The skill file and wiki, read by hand | `help(query)` over `docs/wiki/` so an agent stops guessing parameters | S |
| A4 | **Tool names for small models** | Roughly 70+ single-purpose tools (`create_character`, `animate_character`, `export_asset`) | 32 tools, with many operations folded into `studio` | Measure with one of the local Hermes models: does it call `studio` operations correctly? If it stumbles, add thin single-purpose aliases for the most used ones; keep `studio` as is | S + run |
| A5 | **Library queries** | `list_characters`, `list_objects(tags)`, `add_to_project` | `projects`, `status` | Filter by type, tag, state and project in one call (pairs with U6) | S |

---

## 6. Not worth copying

- Cloud hosting, accounts, generation credits, a deploy sandbox: against local-only.
- The Aseprite / Pixelorama plugins: Ronan's rule is no third-party apps; T7 is our answer.
- Lip sync and talking GIFs: far from current games.
- Sound effects and music (added in review, N6): would need an audio model.
- Their trained pixel models cannot be copied. The nearest local answer is a pixel-sprite LoRA, which the
  rules allow only with a measured improvement. It is a question for Ronan (section 9), not a task.

---

## 7. Suggested order

Small things that speed up what already exists come first; new asset types last.

1. **Phase A, quick UI wins (all S):** U1 shortcuts, U2 drag to spin, T9 drop/paste, T2 compare takes,
   U8 export payoff, U9 progress, U10 un-approve, U11 help, U13 badges, U6 tags.
2. **Phase B, sharper tools:** T1 candidates, T7 pixel editor, U3 Tools menu with T10, T3 look controls,
   T6 body type, T8 symmetry, T4 negative (if the workflows allow it), A1 to A3.
3. **Phase C, the big three features:** F1 masked inpaint, F6 playable test scene, U5 gallery with U7 batch.
4. **Phase D, more kinds of asset:** F4 object states, F3 in-betweens, F5 UI assets, F7 tiles, U4 quick
   sprite, U12 map transitions on demand.
5. **Phase E, research (measure before building):** F2 pose authoring, T5 from a sketch, F11 many
   references, T11 more actions, A4 tool names, F8 rooms, F9 portraits, F10 fonts.

Each phase is its own commit series and its own DECISIONS.md entries. Stop after each phase for Ronan.

## 8. Test plan

- Baseline first: `.venv\Scripts\python -m pytest -q` and note the count and exit code.
- **Additive:** every new field has a default; the sample knight (`spritewaffle sample`) and every job in
  `jobs/` still open and export the same bytes as before. Add a test for that per phase.
- **Parity:** each new function reachable from UI, HTTP, CLI and MCP, with one test per surface.
- **Measured:** anything that changes a prompt, a threshold or a default gets a real run, with numbers and
  the date in DECISIONS.md. No new model, LoRA or download without Ronan's OK.
- **Approvals unchanged:** nothing here approves on its own. Candidates (T1) and inpaint (F1) produce
  takes for review.
- **UI:** re-run the Impeccable critique after Phase A; the target is heuristic 7 at 3 or more and a total
  of 30/40 or more. Check all five themes at 1440 and 390 px, and that shortcuts do nothing while a field
  has focus.
- **F1 inpaint acceptance:** pixels outside the mask are byte-identical after the edit; the palette gains
  no colour unless the user allowed extra colours.
- **F6 test scene acceptance:** the character's foot point stays on the tile grid at every facing; collision
  shapes stop it; the page works with ComfyUI offline.

## 9. Questions for Ronan

1. Isometric tiles (F7): does any current game need them, or only top-down and side-on?
2. Phone review over the LAN (U14): wanted, given it means opening the server beyond `127.0.0.1`?
3. A pixel-sprite LoRA to close the model gap: worth a measured test, or stay prompt-only?
4. Fonts (F10) and portraits (F9): useful for a current game, or park them?
5. Is the Phase A list the right first batch, or should F1 inpaint jump the queue?

## Suggested NEXT line

DECISIONS.md line 1 currently tracks the uncommitted mascot size-preview work, so it was left alone.
Once that is committed, the foreman can set:

`NEXT: (date) PixelLab comparison: do the second review in docs/PLAN_PIXELLAB_GAPS.md section 0, mark up the tables, take the revised order to Ronan. Nothing built yet.`

## Sources (read 2026-12-05)

- https://www.pixellab.ai/ (features, pricing tiers, tutorial list)
- https://www.pixellab.ai/llms.txt and https://www.pixellab.ai/llms-full.txt (tool list, limits, options)
- https://www.pixellab.ai/docs/ways-to-use-pixellab (the surfaces; MCP connection)
- https://www.pixellab.ai/docs/getting-started (init images, inpainting; Aseprite plugin screenshot)
- https://www.pixellab.ai/mcp (MCP tool names and async jobs)
- https://pixellab.ai/select-interface (the list of surfaces, incl. Map Workshop)
- SpriteWaffle repo at `3e1407b`: README.md, PRODUCT.md, DESIGN.md, AGENTS.md, CHANGELOG.md,
  docs/wiki/Roadmap.md, docs/wiki/Interfaces.md, docs/BACKLOG.md, docs/AUDIT_UX_WORKFLOWS.md,
  `.impeccable/critique/2026-12-04T08-56-25Z…md`, docs/screenshots/, and greps of `spritewaffle/`.

Added by the second review (read 2026-12-05):

- https://www.pixellab.ai/docs/ and the 44 pages under https://www.pixellab.ai/docs/tools/ it links to;
  https://www.pixellab.ai/docs/options/ general, init-image, inpainting, guidance, character, color, camera, projection
- https://www.pixellab.ai/docs/guides/map-tiles
- https://api.pixellab.ai/mcp/docs (partly elided) and https://api.pixellab.ai/v2/llms.txt
- SpriteWaffle at `3e1407b`: `core/generate.py`, `core/queue.py`, `core/map_objects.py`, `core/takes.py`,
  `core/mannequin.py`, `comfy/templates.py`, `templates/*.json`, `prompts/builder.py`, `mcp_server.py`,
  `studio.py`, `ui/static/index.html`, `ui/static/pixel_editor.js`, `frames/layout.py`.
