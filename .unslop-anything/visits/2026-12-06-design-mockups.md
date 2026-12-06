# Review: design/ mockups, 2026-12-06

Command: review (detector + manual pass against tells.md sections 1, 2, 4, 6, 7). Web, phone, dark-mode and zoom checks skipped: see the chart's Accepted list.

## Detector
`node detect.js design --platform web --json`, 55 files.
- invented-stat (61 hits): hard-coded numbers. These are sample data in static mockups; the firmware fills them live. Checked them for consistency instead (below).
- default-font (index.html): Inter is the owner's chosen UI font. Brand wins.

## Fixed
- Truthfulness: the week chart summed to 2 h 50 min while home said 3 h 10 min, and Thursday at 0 min broke the 6-day streak. Bars and heatmap now match: 42, 18, 35, 20, 51, 24 min, Sunday still ahead.
- Truthfulness: go-to dialog claimed "page 141 of 372" over a chapter 1 page. Now "38% is in chapter 22 of 61".
- States: added 15-wifi-wrong-password (the error path for joining a network).
- Layout: go-to step buttons and the symbol keyboard's third row overflowed the panel. Fixed.
- Copy: UI strings use straight quotes; book text keeps typographic quotes.

## Kept
- Three stat numbers on home: the owner asked for stats on the home screen.
- Centered empty states: short messages with one action, so centering does not slow reading.

## Not checked
- Real panel rendering of dotted dividers and squircle corners. Check on the device.
