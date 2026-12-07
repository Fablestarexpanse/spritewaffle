# SpriteWaffle artwork

The supplied `SpriteWaffle_Full_Media_Kit.zip` contains the original Concept #5 artwork.
The archive SHA-256 is `65b2b2dc451e8aa7501974abbb0c60b6d24278bd90afdd445fa5536db8c84dc1`.
The 2048 px badge, original horizontal logo, and 1024 px app icon remain in the archive.

The app ships these supplied files under `spritewaffle/ui/static/brand/`.

| Runtime file | Media kit source | Use |
| --- | --- | --- |
| `app-icon-64.png`, `app-icon-128.png` | `02_App_Icons/app_icon_64x64.png`, `02_App_Icons/app_icon_128x128.png` | Header icon with a high-density variant |
| `badge.png` | `01_Logos/primary_badge_512_transparent.png` | About dialog |
| `mascot.png` | cut out of the approved anchor of the job `mascot/m1` (made on ComfyUI with `badge.png` as the style reference) | size cards: pixelized to each sprite height by `core/size_preview.py` |
| `horizontal-logo.png` | `01_Logos/horizontal_logo_650x220_transparent.png` | Welcome screen and README |
| `favicon.ico` | `02_App_Icons/favicon.ico` | Browser tab |
| `SpriteWaffle.ico` | `02_App_Icons/SpriteWaffle_windows.ico` | Windows shortcut and future installer icon |

The runtime artwork totals 596,685 bytes. The PNGs retain their original transparency and
aspect ratios. The official colours are fixed for the product name and independent of theme accents.

The [GitHub social preview](github-social-preview.png) is the supplied 1280 × 640 image.
GitHub manages that image in the repository's Social preview settings. [GitHub instructions](https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/customizing-your-repository/customizing-your-repositorys-social-media-preview)
