# SpriteWaffle vs Game Asset Studio (written 2026-12-07)

Status: **comparison only, nothing built.** Written by Claude (Fable 5.2) for Ronan, in the same shape as
[PLAN_PIXELLAB_GAPS.md](PLAN_PIXELLAB_GAPS.md). Where a row is the same gap the PixelLab plan already
lists, its id is given (F1, T1, ...) so the two plans can be read together.

Game Asset Studio (GAS): https://github.com/JaySpiffy/GameAssetStudio, MIT, commit `39879d6` (2026-12-07).

## What was read, and what was not

| Side | Read | Not read |
|---|---|---|
| GAS | README; the full file list with sizes; the commit log; module docstrings and function lists of all 56 `studio_runtime` modules; the MCP tool names; the UI's views and headings; targeted reads of `directional_character.py`, `pixel_editor.py`, `lora_trainer.py`, `asset_qa.py`, and greps of `studio_ui/server.py` and `scripts/studio.py` | **Not installed, not run.** No output of theirs was judged. The 34 slice reports in `docs/`, the three skills, the workflows and most function bodies were not read. A row marked **name only** rests on a docstring or a function name |
| SpriteWaffle | The code at `6784bdb`, which I have been working in | Nothing new was run for this file |

**Correction to my first look:** I said 17 commits meant a thin project. That was wrong. The public history
was squashed at v1.0.0 on 2026-12-06; the code is large: a 534 KB server, 56 runtime modules of 200 to
2,700 lines, 72 test files with about 400 test functions.

## 1. How they differ at the root

| | SpriteWaffle | Game Asset Studio |
|---|---|---|
| Shape | **A pipeline.** One job walks anchor → facings → animations → export | **A set of studios.** Create hub with a card per studio (characters, animations, worlds, UI kits, VFX, audio, items), plus Library, Projects, Scenes, Workbench and Compare views |
| Install | A Python venv beside your own ComfyUI | Docker Compose: ComfyUI, studio UI and an audio server as three containers; a CPU-only mode that points at a remote ComfyUI |
| Models | MiniMax H3 image and video, SAM 3, TRELLIS.2, Qwen3-VL | Qwen-Image and Qwen-Image-Edit for stills, BiRefNet for cut-outs, Wan 2.2 for video; H3 is an optional backend |
| Who approves | A person, at every gate (AGENTS.md hard rule) | Review states pending / approved / rejected, and **an agent can set them** (`set_review_status`, `recommend_asset_review`) |
| Checking | People look; no automatic mistake checker (Ronan's ruling) | A large deterministic QA module (palette and edge similarity, stray islands, readability at game scale, identity drift, animation checks) plus optional VLM QA; grades feed the review |
| Without a GPU | Everything after generation works | Procedural fallbacks: `anim_mode` defaults to `fast_procedural` in `create_directional_kit` (a still moved by code), and audio has CC0 procedural engines |
| Agent surface | 60 MCP tools, many operations folded into `studio` | 126 single-purpose MCP tools in a stdlib-only server that calls the HTTP API |
| Tests | 83 files, 523 tests, no GPU | 72 files, about 400 tests |

## 2. What GAS has that SpriteWaffle does not

Size: S = a day or less, M = a few days, L = a week or more. "Seen" says how sure the row is.

| # | Feature | In GAS | Seen | SpriteWaffle today | Worth taking? | Size |
|---|---|---|---|---|---|---|
| G1 | **Several candidates to pick from** | "4-Up Candidate Variation Stage" in the UI; `reroll_or_promote` | heading and tool name | One take per run | Yes. Same as PixelLab T1 | S-M |
| G2 | **Masked AI inpaint** | `ai_inpaint.py`, 1,500 lines: Qwen-Image-Edit, then the result is composited back through the mask bit-exactly, with a preview / apply / discard step | docstring, tool names | No mask; whole-image variant only | Yes. Same as PixelLab F1, and their preview-then-apply flow is the right shape | M |
| G3 | **UI kits and a HUD layout builder** | `ui_kit.py` (2,600 lines), 9-slice synthesis, 5-state buttons, presets, exporters for Godot and Unity; a drag-and-drop layout builder | docstrings | None | UI kit yes (PixelLab F5). The layout builder is a second product; park it | M / L |
| G4 | **Pose control** | `pose_control.py`: OpenPose skeleton maps, depth mannequins, pose sequences; a Qwen ControlNet patch in `scripts/studio.py`; Wan Fun-Control / VACE used when those weights are installed; a "2D keypoint pose doll" in the UI | docstring, greps | 3D mannequin driving clips; no pose authoring | Same as PixelLab F2. Needs a measured test first; their route needs ControlNet weights we do not have | L |
| G5 | **Bone rigs and layered equipment** | `modular_character.py`, `animation_rig.py`, `skinned_mesh.py`: slice a sprite onto a skeleton, animate by forward kinematics, equipment slots, transitions | docstrings | Paper-doll items fitted on a base body; no skeleton | Maybe. It animates **without a GPU** and would suit rigid things (ships, turrets, doors). Not for pixel characters, where bone rotation smears pixels | L |
| G6 | **Audio** | A separate audio server: SFX, voice, music, with QA and Godot export; audio cues on the animation timeline | file list, docstrings | None. H3 clips already carry an audio track that we drop | Small first step only: keep the H3 audio beside the clip. A full audio studio is a question for Ronan | S / L |
| G7 | **Timeline events** | `animation_timeline.py`: events, frame timing, audio cues, hitboxes and hurtboxes in one timeline | docstring | Frame timing and timeline editor; hitboxes exist in `export/sheet.py`; no events or hurtboxes | Yes: named events on frames (footstep, hit, spawn effect) are cheap and every engine wants them | S-M |
| G8 | **More tile kinds** | Isometric and side-scroller autotile atlases, parallax backdrops with horizontal wrap | docstring | Square top-down only | Same as PixelLab F7. Depends on the games in hand | M each |
| G9 | **Scene assembler** | `scene_assembler.py` (2,300 lines): place assets in a scene, export a playable Godot 4 demo | docstring | Map painter; no playable test | Same need as PixelLab F6. Theirs exports to Godot; a browser test page is lighter and engine-neutral | M |
| G10 | **Godot live sync** | A Godot editor plugin that pulls changed files by SHA-256 | file list | Exports to a folder | Ronan's game is in Unity. A watched export folder Unity re-imports would do the same job. Question for Ronan | M |
| G11 | **Any ComfyUI video workflow** | `video_workflow_adapters.py` (2,700 lines): Wan, H3, LTX, or a workflow JSON you supply, with FPS probing | docstring | H3 templates only | Not now. It is a hedge against one model; revisit if H3 is ever a problem | M |
| G12 | **Project snapshots** | Whole-project backup with checksums and restore; 20-step undo across edits | docstrings | Takes per file, archive and restore per job | Yes, small: a dated zip of one project's jobs and style | S-M |
| G13 | **Style LoRA dataset export** | `lora_trainer.py` lists LoRAs and **exports a training dataset** from approved assets. It does not train | function list | None | Only if Ronan says yes to PixelLab question 3 (a pixel LoRA test) | S |
| G14 | **A quick animation before the GPU one** | `fast_procedural` mode: a still moved by code, as a stand-in clip | constant and signature | Mannequin clips; nothing for the asset itself | Maybe: a 1-second bob / squash preview to check scale and foot line before queueing minutes of video | S-M |
| G15 | **Progress you can see** | Stage stepper, overall percent, ETA countdown, completion toast (commit of 2026-12-06) | commit message | Progress on the card and queue pill (built as U9) | Already level | - |

Not found in GAS (searched by name): top-down vehicle rotation, sprite stacks, 3D views (their roadmap has
a TRELLIS.2 baker, unbuilt), anything like redrawing a piece of concept art side by side.

## 3. What SpriteWaffle has that GAS does not appear to

| Area | SpriteWaffle | GAS |
|---|---|---|
| Agent redraw from concept art | `redraw`: crop, fixed palette, ops, side-by-side, into a job | `apply_pixel_art_edit` lets an agent run pixel ops on an existing asset; no concept-crop workflow |
| 3D-derived views | TRELLIS.2 mesh, 16 to 32 views, sprite stacks, depth and normal maps from geometry | Roadmap only |
| Pixelizer | Finds the pixel grid already in a picture, then fits a palette | Downsamples to a size you give (per-cell k-centroid) and quantizes in OKLab; no grid detection found by name |
| Human gates | Enforced on anchor, facings, views, motions | Agent-settable review states |
| Motion transfer | TARA and flow transfer from a driving clip, a motion library with approval | Not found (searched for motion transfer, TARA, optical flow, driving clip) |
| Terrain | Corner, blob, edge and path sets, transitions between two textures, slopes and one-way collision | 4-bit and 47-tile blob, isometric, side-scroller; transitions not checked |
| Install weight | A venv | Three Docker containers, 35 to 110 GB of weights by preset |

## 4. UI and layout notes

- **Entry by studio.** Their home is a grid of studio cards; ours is a type picker plus a job list. Ours
  already skips the second type grid (1b7bd77). No change needed.
- **Compare is its own view.** They have a top-level "Side-by-Side Asset Comparison". We compare a still
  with its earlier takes (T2). Comparing two different jobs side by side is a small addition (S).
- **One workbench for every asset kind.** Refine, pixel editor, inpaint, upscale, lighting preview and
  history sit in one tabbed workbench that opens on any asset. Ours are spread over the job's tabs and
  dialogs. Worth a look when the pixel editor becomes a full pane (PixelLab T7).
- **Loop seam inspector** on the animation player (heading only; how it works was not read). A view of
  the last and first frame together would be small and useful for us (S).
- **Parallax stage tester:** only matters if G8 is taken.

## 5. Agent surface

| | SpriteWaffle | GAS | Note |
|---|---|---|---|
| Tool count | 60 | 126 | More is not better for small models; PixelLab A4 already asks for a measured test |
| Server | Imports the package | Stdlib only, talks HTTP | Theirs runs anywhere Python does, with no install. Ours needs the venv |
| Waiting | `wait_for(task_ids)` | `wait_for_job` | Level |
| Seeing results | `status(include_images)`, `tile_image`, `redraw_view` | `get_job_contact_sheet`, `render_animation_review` | A contact sheet of a whole job in one image is a good idea (S) |
| Suggesting before generating | None | `suggest_ui_style`, `suggest_world_kit`, `suggest_vfx_kit` | Brief synthesis; low value for us |
| Validating an export | Freshness receipts | `validate_export_pack` checks the pack's references per engine | Worth a look: an agent can confirm a pack is loadable (S-M) |

## 6. Not worth copying

- The Docker stack and the model presets: against "a venv beside your ComfyUI".
- Agents approving assets: against the hard rule.
- The automatic QA grades as a gate: Ronan ruled for human review over automatic checks. Their
  deterministic checks could still be shown as plain notes, never as a verdict. Question 2 below.
- 126 single-purpose tools: wait for the measurement in PixelLab A4.
- TangoFlux (non-commercial) and other weights with restricted licences.

## 7. Suggested order (merged with the PixelLab plan)

1. **Small and certain:** G1 candidates (= T1), G7 timeline events, loop seam inspector, job contact sheet
   for agents, keep the H3 audio track with the clip (first step of G6).
2. **The shared big one:** G2 masked inpaint (= F1), using their preview / apply / discard flow.
3. **Needed for the ship right now, and in neither tool:** top-down vehicle directions (pixel-clean
   rotation to 8 / 16 / 32 headings, thruster frames, direction sheet). On hold at Ronan's word.
4. **By game need:** G3 UI kit (= F5), G8 tile kinds (= F7), G9 playable test (= F6), G12 snapshots.
5. **Research first:** G4 pose control (= F2), G5 bone rigs for rigid things, G14 quick procedural preview,
   G13 LoRA dataset.

## 8. Questions for Ronan

1. **H3 licence.** Their README says the MiniMax H3 Community License excludes the EU, UK, US and South
   Korea without separate authorization from MiniMax. I have not read the licence itself. SpriteWaffle
   depends on H3 for stills and video, so this is worth checking for where you are and how you ship.
2. Deterministic checks (stray pixels, palette drift, foot slide) shown as notes beside a take, never as
   a pass or fail: wanted, or still no?
3. Audio: keep it out of SpriteWaffle, or at least keep the track H3 already makes?
4. Engine sync: your game is in Unity. Is a watched export folder useful, or is exporting by hand fine?
5. Bone rigs for rigid assets (ships, turrets): worth a measured test, given they need no GPU?

## Sources (read 2026-12-07)

- https://github.com/JaySpiffy/GameAssetStudio at `39879d6`: README.md, LICENSE, the file tree, the commit
  log, `studio_runtime/*.py` (docstrings and function lists), `studio_mcp/server.py` (tool names),
  `studio_ui/index.html` (views and headings), `studio_ui/server.py` and `scripts/studio.py` (greps).
- SpriteWaffle at `6784bdb`.
