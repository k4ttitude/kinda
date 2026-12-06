# Chart

Stack: static HTML and CSS mockups in `design/`, written by `design/build.py`. The product is Rust firmware (`kinda-ui` on embedded-graphics).
Platforms: one e-paper panel, Metalio E-Ink 4 Plus, 684×1216 portrait, about 297 ppi, touch plus physical keys. Not a web site or phone app.
Visits: on

## Top tasks
1. Open the current book and read (home, then reader page).
2. Find another book (library list).
3. Adjust the reading view (reader menu, typography, frontlight).

## Users and context
One reader, the owner, often in bed or on a train, one hand on the device.

## Brand
- Color: none. Interactive UI is pure black #000 on white #FFF. Grays only on covers, images, anti-aliased reading text and the lock screen.
- Type: Inter (UI), Literata (reading). Both OFL with Vietnamese.
- Keep: square-ish corners (12 px squircle), 1 px dotted dividers, 4 px dialog frames, inverted fill for selected and pressed.
- Style: none

## Accepted
- Fixed size: every screen is exactly 684×1216. No responsive widths, no zoom, no 375/768/1280/1920 checks. Panel hardware, owner, 2026-12-06.
- No dark mode: e-paper has one appearance. Owner, 2026-12-06.
- No hover and no focus ring: touch and keys only, no pointer. Owner, 2026-12-06.
- No gray in interactive UI: fast refresh is black and white only, so menus, lists, buttons and dialogs use no gray fills, lines or text. Panel hardware, 2026-12-06.
- No animation or scrolling: lists are paged. Panel hardware, 2026-12-06.
- Divs for controls and no ARIA: these are drawing references for firmware, not a web app.
- Fonts from Google Fonts: mockup convenience; firmware ships TTFs from the SD card.

## Off limits
- Anything outside `design/`.
