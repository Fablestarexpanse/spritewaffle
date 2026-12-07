# Studio v2: layout, menus, a real pixel editor, and a desktop app (written 2026-12-07)

Status: **audit and plan only, nothing built.** Written by Claude (Fable 5.2) for Ronan, after his request
for a deep audit of our layout and tools beside Game Asset Studio, the best layout I can propose, the tools
a hand-pixel editor such as Aseprite has, and a move to Rust with a launcher.

Read with [PLAN_STUDIO_CLEANUP.md](PLAN_STUDIO_CLEANUP.md) (part A is built),
[COMPARE_GAMEASSETSTUDIO.md](COMPARE_GAMEASSETSTUDIO.md) (their features, G1-G14) and
[PLAN_PIXELLAB_GAPS.md](PLAN_PIXELLAB_GAPS.md).

## 0. The short version

1. **Layout.** Our pages are a document that scrolls; theirs is an app frame that stays put. Move to one
   frame for everything: a left rail for places, a top bar for project and search, and a workbench of
   canvas, inspector and a bottom strip. Part A of the clean-up already built the middle of this for
   Facings and Animations.
2. **Menus and flow.** 27 pop-up dialogs, a Tools menu that is a drawer of leftovers, and three places
   that hold settings. Turn dialogs into panes, give every asset a right-click menu, add a command
   palette, and make "what do you want to make" the first choice (generate, import, draw by hand, redraw
   from concept art).
3. **Pixel editor.** Ours is a pop-up with 8 tools that opens only on one animation frame. It needs to be
   a full workspace that opens on any picture or on a blank canvas, with layers, palette, selection
   tools, onion skin and the keys people know from Aseprite. A person and an agent should edit the same
   document with the same operations.
4. **Rust.** My recommendation is a Rust desktop shell and launcher now (Tauri), keeping the Python
   pipeline behind it, and **not** a rewrite of the pipeline. Section 6 gives the reasons and what a full
   rewrite would cost, so you can overrule it.

## 1. What was looked at, and what was not

| Side | Looked at | Not looked at |
|---|---|---|
| SpriteWaffle | The running app at `004b3b7` at 1024, 1440, 760 and 400 px; `index.html` (4,183 lines), `pixel_editor.js` (509), `timeline.js` (600), the header menus, every `show…` dialog function, the shortcut list | Tileset, texture and effect panes were not re-walked today |
| Game Asset Studio | Their published screenshots (`docs/evidence`, commit `39879d6`): Create hub, Asset Library, 4/8-direction studio, Refinement Workbench, pixel editor, activity drawer; the module and tool lists from the earlier comparison | Their app was not run. Nothing here is a claim about how it feels in use |
| Aseprite and similar | The feature set as I know it | Not re-read today. Treat section 5's list as a checklist to confirm, not as a quote |
| Rust options | Our own size and dependencies, measured today | No Rust code was written or built. Crate names in section 6 need checking before use |

Our size today: 20,627 lines of Python (core 10,288; export 1,889; ui server 1,746; cli 1,449; mcp 1,107;
pixel 841; prompts 825; stack 742; frames 679; comfy 337), one HTML file plus about 3,000 lines of
JavaScript modules, 115 HTTP routes, 60 MCP tools, 51 studio operations, 532 tests.

## 2. Audit of our layout

Findings are things seen in the app or the code, each with where.

| # | Finding | Where | Weight |
|---|---|---|---|
| L1 | **The page scrolls as one document.** Header, title, tabs, action bar and the pane all scroll away together. On Facings the inspector and the views leave the screen when you scroll to the takes | every job page | high |
| L2 | **Navigation lives in the header and is a mixed bag.** Job list, New asset, Project menu (6 items), Tools menu (5 unrelated items: clean up a picture, agent redraws, disk use, ComfyUI nodes, appearance), Help | header | high |
| L3 | **27 dialog functions.** Prompts, new action, profiles, palette, style, quick character, new asset, project, camera, turntable, style check, variant, fit on, prompt editor, progress, animation, library, shadows, sway, cast, ComfyUI nodes, disk use, queue, clean-up, help, shortcuts, redraws. Each covers the work it belongs to | `show…` functions | high |
| L4 | **Settings live in three places.** Job settings (now a button), the Project menu, and Profile sizes inside Job settings. The size, palette and style chips are a fourth way in | job page | medium |
| L5 | **The pixel editor is a pop-up reachable from one place.** Only the timeline's Edit pixels opens it. An anchor, a facing, a tile or a redraw cannot be touched by hand | `timeline.js:521` | high |
| L6 | **No right-click menus and little drag and drop.** One `dragover` handler for files. Cards in the library open on click and do nothing else | `index.html` | medium |
| L7 | **Eight keyboard shortcuts, none for drawing.** A, R, arrows, Space, E, ?, Esc. The editor has arrow keys and Enter only | `SHORTCUTS` | medium |
| L8 | **17 browser `prompt()` / `confirm()` boxes.** Names and sizes are asked in the browser's own box, which cannot be styled, validated or undone | `index.html` | medium |
| L9 | **No undo outside the pixel editor and the timeline order.** Takes are the safety net; there is no "undo the last thing I did" | app-wide | medium |
| L10 | **Nothing compares two things side by side** except a still with its takes | viewer | low |
| L11 | **Phone layout still wraps the header to 141 px** | 400 px wide | low |
| L12 | **Fixed today:** the first view sat 510 px down at 1024 px wide; now 355 | commit `004b3b7` | done |

What already works and should be kept: one approval per stage in the action bar; the stage, grid and
inspector on Facings and Animations; the library with type and state filters; whole-number zoom; the
spacing and corner tokens; the themes.

## 3. What Game Asset Studio's layout does, and what to take

| Their pattern | Seen in | Take it? |
|---|---|---|
| **Left rail** with Create, Library, Compare, Refine, Scenes, Projects, then one entry per studio | every screenshot | Yes. It is why their work starts near the top and ours did not |
| **Project bar** always visible: project name, style summary, palette swatches, Manage and Open Library | top of every page | Yes, as one line. Ours hides the project in a menu |
| **Create hub**: a prompt box and a card per kind of thing | Create hub | Partly. Keep our library as home, add the "what do you want to make" step with four ways in (section 4.3) |
| **Number tiles** on the library (creations, approval rate, pending review) | Asset Library | One of them: "waiting for you", which we already have. The rest is decoration |
| **Batch bar** on the library (select all, approve, reject, quality check, export pack) | Asset Library | Export and tag in bulk, yes. Approve in bulk, no: one look per approval is the rule |
| **Three columns above the fold**: form, player, QA and sheet | 4/8-direction studio | Already ours in a different order (compass, stage, inspector) |
| **Hotkey bar above the canvas** | Refinement Workbench | Yes, in the editor |
| **Tool tabs above the canvas, panel tabs on the right** (clean-up and colour, pixel and palette, AI edit and upscale, lighting) | Refinement Workbench | Yes: this is the shape of the editor in section 5 |
| **Before / after split** with a draggable line | pixel editor | Yes. Cheap, and good for redraws and re-rolls |
| **Activity drawer** for running work | activity drawer | Ours is the queue panel; dock it in the rail |
| **Simple / Advanced switch** | rail footer | No. Two versions of every page double the testing. Fold rare options instead, as we do |
| Blue-on-navy with glow and gradient cards | all | No. Ours is calmer and DESIGN.md already settles it |

## 4. The proposed layout

### 4.1 One frame

```
+------+---------------------------------------------------------------+
| logo | Project: Amber Sands v   [ Search or run a command  Ctrl+K ]  | ComfyUI . Queue 2
+------+---------------------------------------------------------------+
| Home | human / body1_vest_cloak   Anchor > Facings > Animations > Export   [Settings] [?]
| New  +-----------+---------------------------------------+-----------+
| Draw | LIST      | STAGE                                 | INSPECTOR |
| Tiles| compass,  | the selected picture or clip, large,  | name,     |
| Proj | clip grid,| whole-number zoom, modes above it     | state,    |
| ---- | or frames |                                       | actions,  |
| Queue|           |                                       | takes     |
| Help +-----------+---------------------------------------+-----------+
|      | STRIP: takes, frames or the timeline of what is selected      |
+------+---------------------------------------------------------------+
| approved . 8 views                         Un-approve  [ Continue ]  |
+----------------------------------------------------------------------+
```

- **Rail (left, 56 px, grows to 200 px with labels).** Home (library), New, Draw (the editor), Tiles and
  maps, Project, then Queue and Help at the foot. The job list we have now becomes the rail's second
  column when pinned, as it is today.
- **Top bar.** Project switcher, one search-and-command box, ComfyUI and queue state. Nothing else.
- **Job bar.** Name, then the stages as a path you can click, then Settings and Help. One row.
- **Workbench.** List, stage, inspector, and a strip along the bottom. Each region scrolls on its own;
  the frame never scrolls. The same four regions serve every stage:

| Stage | List | Stage | Inspector | Strip |
|---|---|---|---|---|
| Anchor | sources: import, generate, redraw, draw | the anchor | description, style, seed | takes |
| Facings | compass | view beside the anchor | re-roll, prompt, drift | takes of that view |
| Animations | clip grid | clip, with Play / Onion / Spin / Shadow | QA, timeline, re-render | frames of that clip |
| Export | targets | atlas preview | options, receipts | files |
| Editor | tools | canvas | layers, palette | frames and tags |

- **Action bar (bottom).** The stage's state and its one yellow button, always in the same corner.

### 4.2 Menus

| Today | Becomes |
|---|---|
| Tools > Clean up a picture | Draw > open any picture; the clean-up tools are editor panels |
| Tools > Agent redraws | Draw > "Redraws" list; also on each Anchor (built today) |
| Tools > Disk use, ComfyUI nodes | Settings page, sections Storage and ComfyUI |
| Tools > Appearance | Settings page, section Appearance |
| Project menu (style, palette, references, motions, cast) | Project page with those five as tabs |
| Job settings, Profile sizes, Prompts, Camera | One Settings panel for the job, docked in the inspector |
| 17 browser prompt / confirm boxes | Our own small dialog with validation; destructive ones keep a confirm |
| Nothing | Right-click on a card, view, clip, frame or take: open, edit pixels, duplicate, make a variant, compare with, export, archive |
| Nothing | Ctrl+K: jump to a job or run any action by name |

### 4.3 Flow

- **Start:** New asks one question, "How do you want to start?" with four cards: **Generate** from a
  description, **Import** a picture or sheet, **Draw** by hand on a blank canvas, **Redraw** from concept
  art with your agent. The type and size come second. Today Draw does not exist and Redraw is in a menu.
- **Every picture has the same three verbs:** re-roll (AI), edit (by hand), redraw (agent). They sit in
  the inspector in that order.
- **Compare:** pick two takes, two jobs or before and after, shown with a split line.
- **Undo:** one app-wide list of the last 20 changes that wrote a file, each undone by restoring the
  take it stashed. We already keep the takes; this is a list on top of them.

## 5. The pixel editor a sprite tool needs

Ours today: pencil, eraser, line, rectangle outline, fill, picker, rectangular select, restore; move and
flip a selection; mirror drawing; ghost of a neighbouring frame; pixel grid; zoom to 32x; undo and redo.
It is a dialog, it edits one frame of a clip, and it has no palette panel, no layers and no pan.

Sizes: S = a day or less, M = a few days, L = a week or more.

### E1. The floor: a workspace, not a pop-up

| # | Item | Size |
|---|---|---|
| E1.1 | Editor as a full workspace in the frame of 4.1. Opens on an anchor, a facing, a frame, a tile, a redraw, any PNG, or a new blank canvas of a size you choose | M |
| E1.2 | Pan (Space-drag, middle button), zoom on the wheel around the pointer, fit, 1x preview window | S |
| E1.3 | Foreground and background colour, swap (X), palette panel locked to the job's palette with add, sort and load (.hex, .gpl, .pal), colour picker with Alt | M |
| E1.4 | Pencil with pixel-perfect strokes and brush size, eraser, line, rectangle and ellipse (outline and filled), fill (touching or whole frame), picker | M |
| E1.5 | Selections: rectangle, lasso, magic wand; move, copy, cut, paste, flip, rotate by 90, nudge with arrows | M |
| E1.6 | Mirror drawing across, down and both; tiled mode for tiles (draw wraps at the edges) | S |
| E1.7 | Frames along the bottom with durations, tags and onion skin before and after (the timeline we have, docked) | M |
| E1.8 | Aseprite's keys: B pencil, E eraser, G fill, L line, U shape, M select, W wand, I picker, V move, H hand, Z zoom, [ ] brush size, X swap, Ctrl+Z / Y | S |
| E1.9 | A draw-by-hand job type: the saved drawing is the anchor (or the tile sheet), waiting for approval like any other | S |

### E2. What makes it an editor people stay in

| # | Item | Size |
|---|---|---|
| E2.1 | Layers: add, hide, lock, opacity, reorder, merge; the saved picture is the flattened result, so nothing downstream changes | L |
| E2.2 | Reference layer: the anchor, the concept art or the AI take underneath at any opacity, never exported | S |
| E2.3 | Replace colour, shift hue and brightness, outline (outside or inside, 1 px), remove stray pixels | M |
| E2.4 | Shading ink: paint along a colour ramp, lighter or darker by one step | M |
| E2.5 | Dither brushes and a dithered gradient between two palette colours | M |
| E2.6 | Alpha lock, custom brush from a selection, canvas resize and trim | S each |
| E2.7 | Pivot, hitbox and hurtbox drawn on the canvas (we export hitboxes already) | M |
| E2.8 | Before / after split against the take it replaces | S |
| E2.9 | Read and write `.aseprite` files, and "Open in Aseprite" with a watch on the file so an outside save comes back | M-L |

### E3. Later

Tilemap layers, linked cels, masked AI inpaint from a selection (G2 / F1), pose doll (G4 / F2).

### One document for people and agents

The agent redraw tool already has an operation list: rows, set, line, rect, fill, replace, mirror, clear,
with undo. The editor should use **the same operations and the same undo list**. Then a person can fix
three pixels in an agent's drawing, an agent can finish a person's sketch, and every edit is one entry in
one history. This is the thing neither Aseprite nor Game Asset Studio has.

Storage, to stay additive: an edited picture keeps its layers beside it (`<name>.layers/` with one PNG per
layer and a small JSON). The flattened PNG is still written where the pipeline expects it. Jobs with no
layers folder load exactly as now.

## 6. Rust, and a launcher

### What a native app gives that a web page cannot

| Gain | Why it matters here |
|---|---|
| A launcher: one icon starts the app, finds or starts ComfyUI, shows what is missing | Today: a terminal, a venv, a port, a browser tab |
| Real windows and menus: several windows, a native menu bar, the editor beside the job | A second monitor for the editor |
| Native file dialogs, drag a sprite out to Unity or Explorer, drop files anywhere | Today paths are typed or uploaded |
| Watch folders: an export folder Unity re-imports; an Aseprite file saved outside comes back in | Open question 4 in the comparison |
| File types: double-click a job or a `.aseprite` file | |
| Tray, notifications when a long render ends, global shortcuts | A render takes minutes |
| One installer and updates, no Python to install | The biggest barrier for anyone but us |

### Three ways to get there

| | A. Rust shell, Python stays | B. Rust shell and Rust editor, Python stays | C. Everything in Rust |
|---|---|---|---|
| What is written in Rust | Launcher, windows, menus, dialogs, folder watching, process control (Tauri 2) | A plus the pixel editor's document, tools and file formats as a Rust library the UI calls | The 20,627 lines of pipeline, the server, the CLI and the MCP server as well |
| What happens to the UI | The existing HTML runs inside the app window | Same, editor canvas driven from Rust | Rewritten too, or kept as a web view |
| What happens to the 532 tests | Kept | Kept, plus Rust tests for the editor | Rewritten |
| Risk | Low: nothing measured changes | Medium: one new, well-bounded part | High: every measured behaviour in DECISIONS.md (pixelizer, keying, QA, drift) has to be re-measured |
| My size guess | 1 to 2 weeks | A plus 3 to 5 weeks | Months, with no new feature at the end |
| Gets the launcher | Yes | Yes | Yes |
| Gets the editor | In the web view | Natively fast, shareable with the CLI and agents | Yes |

### Recommendation

**A now, then B for the editor. Not C.**

- The slow work is in ComfyUI, which is a separate program in either case. A Rust pipeline would not make
  a render one second faster.
- The pipeline leans on NumPy, Pillow and OpenCV (optical flow, keying, palette fitting). Their Rust
  counterparts exist but behave differently in the details, and our thresholds were measured against
  these.
- Everything you listed as "actually useful" comes from the shell, not from the language of the pipeline.
- The editor is the one part where Rust earns its place: a document model with layers, undo and file
  formats that the app, the CLI and the agent tools all share.
- Python can be bundled inside the installer, so the user never sees it.

If you still want C, the honest order is: A first (so there is a working app throughout), then move one
module at a time behind the same HTTP routes, starting with `pixel` and `frames`, with the Python tests
run against the Rust module before the Python one is deleted.

**Constraints the launcher must respect:** it attaches to a ComfyUI that is already running and never
stops one it did not start (Stability Matrix's stays up); it does not take port 8765 if something else
holds it; it adds no network service.

## 7. Order of work

| Phase | What | Depends on | Size |
|---|---|---|---|
| V1 | The frame of 4.1: rail, top bar, job bar, workbench regions that scroll on their own, bottom action bar. Dialogs for Settings and Project become pages | nothing | L |
| V2 | New with four ways to start; right-click menus; Ctrl+K; our own prompt box instead of the browser's | V1 | M |
| V3 | Editor floor E1 as a workspace, with the draw-by-hand job type | V1 | L |
| V4 | Desktop shell and launcher (option A) | nothing; can run beside V1-V3 | M-L |
| V5 | Editor E2: layers, reference layer, colour tools, shading, before / after | V3 | L |
| V6 | Shared operations for people and agents; `.aseprite` in and out; watch folders | V3, V4 | M-L |
| V7 | Editor core in Rust (option B), if V3-V5 show the web canvas is the limit | V4, V5 | L |

Each phase ends with a real run shown to you and a commit, as before.

## 8. Questions for Ronan

1. **Rust:** A then B as recommended, or the full rewrite C? **Answered 2026-12-07: C, the full rewrite.**
   He also asked for a mockup before any Rust code (`samples/mockups/studio_v2.html`, not in the repo) and
   for ComfyUI to run inside the app, as in the PromptWaffle rework: a place in the rail that shows
   ComfyUI's own page, opened on the workflow a step runs, with save-for-this-step and a way back to the
   stock workflow. The launcher rule is unchanged: attach to a running ComfyUI, never stop one we did not start.
2. **First phase:** the frame (V1), the editor (V3) or the launcher (V4)? They can go in any order; V1
   first makes the other two easier to place.
3. **Left rail:** agreed? It replaces the header menus, and the job list stays as the pinned second column.
4. **Editor keys:** follow Aseprite's keys exactly, so habits carry over?
5. **Aseprite files:** do you own Aseprite and want round-trips with it, or is our own editor the goal?
6. **Layers:** needed from the first editor release, or after the tools (E1 then E2)?
7. **Bulk approve in the library:** I left it out to keep one look per approval. Still right?
