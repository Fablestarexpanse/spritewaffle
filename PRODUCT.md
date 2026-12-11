# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

Two audiences, weighted equally (Ronan, 2026-12-04):
- Ronan, the owner, making his own games (Just One More Tank: pixel-art tank interiors, sprite stacks in 3D
  rooms; a Myth-style directional billboard test).
- Indie game developers in general who run ComfyUI locally and want game-ready sprites without drawing every
  frame. The repository is public.

Their job: turn AI images and video into sprites a game engine can use (characters, creatures, props, items,
effects, tiles, textures), reviewing and approving each step by eye.

## Product Purpose

SpriteWaffle turns local AI output (ComfyUI: MiniMax H3, SAM 3, TRELLIS.2, Qwen3-VL) into game-ready sprites:
anchor image, directional views, animations, pixelization, QA, and engine exports (.aseprite, atlases,
Godot/Tiled/LDtk/Unity/Phaser helpers). Success: a clip that imports into an engine and plays right, with
consistent palette, size and foot point across every view and action.

## Positioning

Local by default: everything runs on the user's machine and ComfyUI is the only external dependency. The one
exception is a remote model provider for the in-app agent (OpenRouter or the like, on the user's own account),
used only after the user adds it and switches it on; no other third-party services are added. A human approves every anchor, facing, view and motion; the tool never approves on its own
judgement, and Ronan prefers human review and re-rolls over automatic AI checkers.

## Operating Context

- A FastAPI app with one HTML file (no build step) on localhost:8765, plus a worker queue; the same features are
  reachable from the HTTP API, the MCP server (for agents) and the CLI, and must stay in step.
- Long GPU jobs (minutes per clip) run in the queue while the user reviews other work.
- Work is organised as jobs (`jobs/<character>/<job_id>/`) moving through steps: anchor, facings, animations,
  export (props: anchor, sprite stack, export; textures and tilesets have their own panes).
- Output goes into game engines; checked in Unity 6000.6, Godot 4, Tiled and LDtk.

## Capabilities and Constraints

- Additive and backward compatible: existing jobs must keep loading.
- No heavy defaults (LoRAs, new big models) without a measured improvement; prompt and threshold changes are
  measured and logged in DECISIONS.md.
- Pixel and smooth (non-pixel) styles both exist; pixel art must keep its exact palette.
- Terms used in the UI: anchor, facing, view, clip, action, take, re-roll, approve, sprite stack, profile.

## Brand Commitments

The current look is binding (Ronan, 2026-12-04): the SpriteWaffle name, the waffle logo, the dark purple UI with
yellow primary buttons, and the Appearance themes. Refine within them; do not replace them.

## Evidence on Hand

- Wiki and guides: docs/wiki/ (Home, Guide, Workflows, Interfaces, Architecture, Roadmap).
- Decisions with measured numbers: DECISIONS.md.
- A sample knight job (`spritewaffle sample`) for trying every tool without rendering.
- No user testimonials, usage numbers or third-party reviews exist; do not invent any.

## Product Principles

1. Seeing the pixels comes first: sprites are shown crisp at true size, with previews and animation playback
   given priority over chrome (Ronan, 2026-12-04).
2. The human decides: approve, re-roll and review stay one click away; nothing is approved automatically.
3. Every UI feature is also reachable from the HTTP API, MCP and CLI.
4. Local and honest: no external services, and the UI states what a step did and what it refused.
