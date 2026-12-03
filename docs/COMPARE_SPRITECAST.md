# SpriteWaffle vs SpriteCast (read 2026-12-03)

SpriteCast 0.37 (F:\spritecast-main, MIT, github.com/Sunghwan0112/spritecast): a Claude Code plugin (one skill +
~40 Python scripts, 13k lines, a few HTML helper pages). Read from its README and SKILL.md only; not run.

## How they differ at the root

| | SpriteWaffle | SpriteCast |
|---|---|---|
| Drawing | local ComfyUI (H3 image/video), free per render | OpenAI Images API, paid per sheet (~$0.08-0.11), with a cost gate |
| Motion | H3 video clip, or flow/TARA from mannequin clips | a rigged 3D mannequin plays a 3D motion; the image model redraws every rendered frame |
| 3D | TRELLIS.2 local (stacks, 16+ views) | Tripo/Meshy paid models, or its 21 bundled mannequins (child to giant, dog) |
| Motions | 6 library clips (made here) | 86 bundled CC0 clips (Quaternius) + any Mixamo FBX |
| Interface | browser studio + HTTP + MCP + CLI, queue, approvals, takes | chat with Claude; scripts; HTML pages for frame fixing / touch-up / pixel edit |
| World | tilesets, terrain/edge/path sets, maps with layers and objects, textures, Tiled/LDtk/Godot | props at true scale from blocks, ground (meadow, puddles), sitting on props |
| Exports | PNG/aseprite/atlas/TexturePacker, Godot, Tiled, LDtk | Godot 4, Unity (C#), Phaser 3, Aseprite |

## What SpriteCast does that SpriteWaffle does not
1. **3D-guided frames:** every frame is a render of a posed 3D body, so proportions, leg order and camera can't drift. Our
   clips come from video and drift; our 3D route only does still views.
2. **A shadow per frame** baked from the 3D body; props lit by sun / grey day / a placed lamp; wind sway on trees.
3. **Held and thrown things** attached in 3D (sword, pistol, snowball), effects on a swing (water, fire, leaves), joining
   two moves into one (into a swing and back out).
4. **Sitting** on props, with the armrest in front worked out in 3D.
5. **Body types to scale:** 20 mannequins on one height chart, so a cast keeps relative heights.
6. **Named retro palettes** bundled: PICO-8, DB16/32, NES, Game Boy, Endesga 32/64, AAP-64, Sweetie 16...
7. **Phaser 3 and Unity** exports with a play-by-name helper.
8. **A cost/OK gate** before any paid step, and a free "try it" run from a bundled example.

## What SpriteWaffle does that SpriteCast does not
Local and free per render; a full browser studio with approvals, takes, queue and re-rolls; tiles, terrain, transitions,
textures and map painting with Tiled/LDtk export; effects library; paper-doll items and fitted variants with family
palettes; style sets; lighting (depth/normal) maps per frame; 16-32 views from a 3D model; HTTP + MCP for agents.

## Worth borrowing (value to Ronan, effort)
1. **Named retro palettes as presets** in the palette picker (small files; check each palette's licence first). S.
2. **GPU time estimate before a batch** ("8 facings x 5 actions: about 40 min"), the local version of their cost gate. S-M.
3. **Per-frame drop shadow** from the sprite (or from our depth map), exported as its own layer. M.
4. **Phaser 3 / Unity import helpers** next to the Godot export. M.
5. **Cast height chart:** one view of all characters to scale, warning when one is off. M.
6. **3D-guided animation:** a rigged mannequin's motion rendered with our mesh viewer and redrawn per frame by H3
   (like our 3D views, but moving). Biggest gain in consistency; needs a rig + skinning in the viewer and CC0
   mannequin/motion assets (download needs Ronan's OK). L.

## UI and flow, side by side

| | SpriteCast | SpriteWaffle |
|---|---|---|
| Where you work | in chat with Claude; it asks only for what is missing (size, facing, camera, style) | a browser studio: job list, then Anchor > Facings > Animations > Export tabs |
| Before spending | renders the free 3D guide, states the cost, waits for an OK | renders are free (local GPU); now an estimate of time and GPU renders before a batch |
| Approval | the person says yes to each paid step | Approve buttons on anchor, facings, views; takes keep every re-roll |
| Fixing by hand | single-purpose pages: touch-up (paint red = clear, green = restore from the drawing, blue = a prop's front piece; polygon tool), body proportions, pixel edit | timeline editor, pixel editor, frame repair, per-view prompt editor |
| Languages | five (EN, ES, PT-BR, KO, ZH, JA pages and docs) | English only |
| First run | "try SpriteCast": a free run on a bundled example | doctor command; no sample project |

Ideas from their flow (all built 2026-12-03, our own way):
- **Ask only for what is missing**: our New asset forms ask everything up front; a short guided "new character" path
  (describe -> anchor -> approve -> facings -> pick actions -> go) with defaults would suit a first-time user.
- **Restore-from-original brush** (their green paint): paint back pixels a cut-out removed, from the source frame.
- **A sample project** shipped with the repo so a new user can click through every tab before rendering anything.
- **Front piece for props** a character stands inside (arches, chairs): a second layer drawn over the character.

## Built 2026-12-03 (our own versions)
Palette presets (8 classic + 2 SpriteWaffle OKLCH ramp palettes); time estimate before batches and queue time
left; cast heights chart; floor shadows per frame from the sprite's own silhouette (own export sheet); Phaser 3
module and Unity direction component in the character export; a procedural 3D mannequin (adult / chibi; idle,
walk, run, jump, attack) that renders driving clips at any facing and camera for TARA / flow.
- Guided path: **Quick character…** (name, description, moves) and a guide strip with the one next step
  (core/guide.py; also MCP next_step, CLI next). Approvals stay the human's click.
- **Restore brush** in the pixel editor: paints back the frame as the pipeline made it.
- **Sample project**: examples/sample (a finished knight, 1.1 MB); home -> Open the sample.
- **Walk-through props**: back and front layers per rotation worked out from the 3D stack (pick where a character
  stands); SpriteCast paints its front pieces by hand.
