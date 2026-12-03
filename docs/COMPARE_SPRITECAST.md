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
