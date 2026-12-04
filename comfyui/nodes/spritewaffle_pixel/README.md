# SpriteWaffle pixel nodes for ComfyUI

The SpriteWaffle pixelizer as ComfyUI nodes (category **SpriteWaffle**):

- **SpriteWaffle Pixelize (AI to real pixel art)**: IMAGE batch in; real-size pixels, MASK (1 = transparent),
  an upscaled preview on a checker, and JSON info (grid, palette). One grid and one palette for the whole batch.
  Background: green key, plain border colour, a MASK input, or none. Palette: fit N colours or a preset
  (PICO-8, Game Boy, DB16, Sweetie 16, ENDESGA 32, C64, ZX, CGA, SpriteWaffle Fantasy/Dungeon).
- **SpriteWaffle Remove Background**: green key or border colour, IMAGE + MASK out.
- **SpriteWaffle Save Sprite (with alpha)**: PNG per frame with transparency, plus a strip.

Install from SpriteWaffle (it copies this folder and the pixelizer into custom_nodes), then restart ComfyUI:

    spritewaffle comfy-nodes install --comfy "<your ComfyUI folder>"

Needs only what ComfyUI already has (numpy, OpenCV, Pillow, torch).

`example_workflow_api.json`: Load Image → Pixelize → Save Sprite + preview (API format; queue it or load it
with a node that reads API JSON). Change `your_render.png` to an image in ComfyUI's input folder.
