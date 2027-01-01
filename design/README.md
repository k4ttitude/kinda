# Kinda screen designs

Static mockups for every Kinda screen. Each `NN-screen-state.html` is exactly 684×1216, the panel in portrait at 1:1. Open [index.html](index.html) to see them all at 40%.

`build.py` writes every HTML file. Run `python3 build.py`. The mockups load Inter and Literata from Google Fonts, so they need a network connection to render with the right fonts.

## Components

Every shared component is defined once: its look in [kinda.css](kinda.css), its markup in one helper in `build.py`. Screens are built from helpers only, so a component looks the same on every screen.

| Helper | Component |
|---|---|
| `strip`, `header`, `group`, `pager`, `homebar` | System strip, title bar, section heading (with optional chevron link), pager, home's last row |
| `row`, `rows`, `pick_rows`, `setting` | The one row in four heights (96, `tall` 120, `book` 108, `x3` 150); a pick-one list with a check slot; a row with an in-row control |
| `seg`, `toggle`, `tabs`, `bottom_tabs`, `slider` | Button group (3 options or fewer), toggle, tabs, a settings screen's tabs, slider (pull-down only) |
| `btn`, `actions`, `field`, `progress`, `status` | Buttons (primary or text), button rows, underlined input, progress bar, status word with optional check |
| `kv`, `stat`, `empty`, `note`, `preview` | Key and value list, big number with caption, empty state, note, preview box |
| `dialog`, `toast`, `menu`, `keyboard` | Overlays |
| `sheet`, `meaning`, `picked` | The dictionary's panel over the page, one numbered meaning, and the page with a word marked |
| `cover`, `heatmap`, `reader` | Content: covers in fixed size presets, the reading heatmap, the reader page |

`build.py` refuses to write the screens if a screen's own CSS names any class from `kinda.css`, or if an inline style holds anything but data (a size, a position, a content color, a font sample). A screen may only add layout for its own containers. To change how a component looks, change it in `kinda.css`, and every screen follows.

## Design system guideline

These rules came out of the review rounds with the owner on 2026-12-06. Each one says why.

### Refresh and gray
1. **Taps redraw their region, and UI text has gray edges.** A tap drives every pixel of the changed region with the tap table (`kinda_panel::waveform::TAP`, `Refresh::Partial`), not a black-and-white-only update, so a selection, a slider fill, a toggle knob or a pressed state may sit next to the gray edge pixels of anti-aliased text. Inter is baked with 16 gray levels (hinted, kerned). Shapes (fills, knobs, strokes) still switch between black and white only. Text that appears on a selected row is drawn in paper over black and blends to black. Text on a gray fill (a placeholder cover, a tinted panel) blends to that gray: in code, `Paint::on(ink, fill)`, because a plain color blends to white or black and leaves a halo.
2. **A screen's static chrome may be light gray.** A new screen is drawn with a grayscale update, and pixels that never change afterwards survive later fast refreshes. Separators, the header line, the tab baseline and the heatmap panel use light gray (`--stroke`, level 11; `--tint`, level 14). A separator stays drawn even next to a selected item, so selection never changes a gray pixel.
3. **The shapes of anything that appears over a screen are black and white only.** Pull-downs, dropdowns, dialogs, the reader menu and the keyboard appear with the tap update of rule 1, so their text has gray edges like any UI text. Their lines are 1 px black instead of light gray (1 px black reads light at 297 ppi). A dialog has a 2 px black frame. Nothing behind it is dimmed.
3a. **A looked-up word is white on black**, its gray edges too, with 4 px of black left and right unless a comma or a quote touches it. The owner chose this over an underline (2026-12-25). The mark and the dictionary's panel appear in one update and go in one. Closing drives the whole page (`Refresh::LookupClosed`), and darkens all its black: with only the region driven, the text the panel had covered was darker than the rest. After five closes on one page, further ones flash the full refresh until the page turns. The word itself comes back as dark as the rest.
4. **Content may use all 16 grays:** covers, images, anti-aliased reading text, the heatmap cells, the lock screen.

### Strokes and shapes

> **Not final.** The owner is not fully sure about the control style below (rules 5 to 10) and it may change later. The home screen is settled: the owner likes it.

5. **As few strokes as possible. Controls are never outlined.** Row dividers are 1 px dotted lines (1 on, 2 off). A text input is an underline only.
6. **Buttons: the primary action is filled black; every other button is text only.** No outlined buttons. Cancel is never the primary action, and a screen without one has no filled button: a list of networks is there for its rows, so "Look again" is text.
6a. **The button of an empty state sits right under its text** and is as wide as its label plus 32 px on each side (`03-home-no-book`, `14-fonts-offline`). This holds for waiting and failed screens too. A button at the foot takes the full width, and belongs to a screen with content (`05-book-details`, `17-transfer`). Where back is all there is to do, there's no button. Two screens are older than this rule and keep their way for now: USB drive has Stop at the foot, and home's "Open library" is 320 px wide. A panel over a page, like the dictionary's, isn't an empty state: its button takes the panel's width.
7. **Button groups have no outline.** Light vertical separators sit between the items. The chosen item is a black block that runs from separator to separator and is exactly as tall as them (48 px). Use a button group only for 3 options or fewer, laid out in 3 even columns in the control column, right-aligned (a 2-option group takes the right two columns). Anything with more options, or labels that don't fit a column, is a dropdown. Reason: groups line up in the same columns on every screen.
8. **Tabs** are labels on a light baseline; the active tab is bold with a black underline.
8a. **A settings screen with more than one page uses tabs at the bottom, never a pager.** Each tab has a name. The tabs sit where a list's pager sits, with the line above the labels. Reason: with a pager, a setting on page 3 took two extra taps and nothing said it was there. At the bottom the tabs keep one place on every screen, with or without a preview.
8b. **Settings show "Value >".** A setting that picks from a list or holds text is a row: label left, current value and a chevron right. Tapping it opens the setting's own screen: a list with a check mark for a choice (`13-settings-key`), or an underlined input for text. Button groups (3 options or fewer) and toggles stay in the row because they change with one tap.
8c. **A settings tab always fits its page.** Tabs and a pager never share the bottom of a screen. The rows have 972 px without a preview (10 rows), 720 px under Typography's preview (7 rows) and 698 px under the status bar's (7 rows). A setting that doesn't fit goes to another tab or to a screen of its own. A list that grows with the user's data (books, fonts, networks) keeps the pager, and its tabs, if any, stay at the top.
8d. **A key is one row with up to two lines:** its press, then "Hold: ..." under it. An action that isn't set is left out, and a key with neither shows "–". Every row stays 120 px tall, so setting an action moves nothing. Tapping the row opens the key's screen, with Press and Hold. HOME's press and POWER's hold are fixed, so they have no chevron there.
8e. **A number changes in its row.** The row shows the value with no chevron. Tapping the row puts - and + around the value, on one row at a time (`09-typography`, `09-typography-2`). Reason: with a screen for each number, changing four margins took 13 taps besides - and +. One row at a time keeps the page calm. Size is already chosen when Typography opens, because it is the value people change most. Holding - or + repeats the step.
8f. **Back from Typography returns to the book page** when the reader menu opened it, not to the menu. From Settings, back returns to Settings.
9. **Toggles have no On/Off text.** On is a black box with a white knob on the right. Off is the opposite: a white box with a 2 px black border and a black knob on the left. This is the one control with an outline. Knob radius 4 px.
10. **Sliders exist only in the frontlight pull-down.** Settings use "Value >" rows instead. A slider has no outline: a dotted line shows the full range and a black bar shows the value, with plain - and + icons.
11. **Corners are a small squircle** (continuous curvature, like Apple's): 12 px on controls and dialogs, 6 px on covers and small cells. In CSS this is `corner-shape: squircle`. The firmware draws corners from a precomputed superellipse mask with n = 4.

### Sizes and type
12. **Settings rows split 40/60:** the label takes 40% of the width inside the margins, the control 60%. **Controls look 60 px tall**; the row around them keeps the 80 px touch target. Rows are 96 px, library rows 108 px (8 per page).
13. **One UI typeface (Inter) in five sizes and two weights.** Values and text inputs use 30 px regular; the big number on a setting screen uses 56 px. Headings use sentence case.

### Navigation and controls
14. **Frontlight lives only in a pull-down** from the top edge (swipe down, or hold HOME), over any screen. It is not in the reader menu or in settings.
15. **Use icon-only items where the icon is clear and the set is small and fixed,** like the reader menu's bottom bar and header actions (search, view). Lists and settings keep text labels.
16. **Nothing animates or scrolls.** Lists are paged with a pager ("Page 1 of 27"). PREV, NEXT and the volume keys turn list pages. There is no focus cursor.
17. **Home shows only what matters.** Continue reading, the reading heatmap (tap it for Reading stats), recent library covers with "+N more", and a last row with Settings on the left and "..." on the right. "..." opens Files, a screen of its own with File browser and USB drive under a header with a back button, like Settings. The space above the last row is intended, to set it apart.
17a. **The dictionary's panel never hides what it explains.** It opens on the side of the word with more room, is as tall as the entry needs, and always leaves the word's line and one more line visible. Its edge sits between two text lines. A longer entry gets pages inside the panel, which keeps its height; PREV and NEXT turn those.
18. **Don't repeat information.** No book count next to "+210 more", no stats row when the heatmap already leads to stats, no On/Off next to a toggle.
19. **Progress bars draw only the read part.** No track, no outline, no end dot. A progress bar in the reader's status bar works the same way, unless its own Track setting is on.
20. **Icons come from Tabler.** Take a new icon from the same version (3.61.0) of the [Tabler set](https://tabler.io/icons), outline style. The filled style is only for the bolt and shift when it is on.

## Lock and boot screens

- **Current book** (`01-lock-book`, `01-lock-book-fit`): the cover fills the whole panel. The owner picks Crop (fill, cut the edges) or Fit (whole cover, letterboxed) under Settings, Power, like CrossPoint. A small panel sits over the cover near the bottom: read percent ("38%"), chapter title and page in chapter ("12/30"). Its background is a solid light gray; blur it if the firmware can afford it. No title, author or wake hint.
- **User image and built-in art** (`01-lock-image`, `01-lock-art`): to be decided. During implementation, draw a placeholder.
- **Boot** (`02-boot`): the wordmark and its font are settled. The icon may change later.

## Tokens

All values are in [tokens.css](tokens.css). Components are in [kinda.css](kinda.css). Icons are Tabler SVGs in `icons/`, on its 24-unit grid with 2-unit round strokes. The firmware draws them with gray edges, as it does text. The battery icons are drawn for Kinda after Tabler's, on a 30-unit grid with 2-unit strokes, so every straight line lands on whole pixels at 30 px. They show one bar for each quarter of charge begun, and none at 5% or less.

| Token | Value | Use |
|---|---|---|
| `--fs-xs` | 22 px | System strip, captions |
| `--fs-s` | 26 px | Secondary lines, labels, pager |
| `--fs-m` | 30 px | Rows, buttons, body UI text |
| `--fs-l` | 38 px | Screen titles, book titles, stat numbers |
| `--fs-xl` | 56 px | The big number on the stats screen |
| `--fw-regular`, `--fw-bold` | 400, 600 | The only two weights |
| `--sp-1` to `--sp-8` | 8, 16, 24, 32, 48, 64 px | Spacing on an 8 px grid |
| `--margin` | 32 px | Screen side margin |
| `--line` | 2 px | Input outlines, dialog frames |
| `--stroke`, `--tint` | level 11, level 14 | Light static chrome; heatmap panel |
| `--control` | 60 px | Visual height of inputs and buttons |
| `--divider` | 1 px dotted | Row dividers |
| `--radius`, `--radius-s` | 12 px, 6 px | Squircle corners |
| `--strip`, `--header`, `--footer` | 48, 96, 96 px | System strip, title bar, pager |
| `--read-size`, `--read-lh` | 32 px, 1.5 | Reader default; the user's range is 24 to 64 px |
| `--read-margin-*` | 52 top, 56 bottom, 40 sides | The body holds exactly 23 lines of 48 px |
| `--status-xs/s/m` | 20, 22, 26 px | Status bar text sizes small, medium, large |

## Which grays each element uses

| Element | Grays |
|---|---|
| System strip, header, rows, pager, buttons, selects, toggles, steppers, segments | `#000` and `#FFF` only |
| Row dividers | `#000` dots on `#FFF` (look like a light gray) |
| Dialogs, toasts, dropdowns, reader menu bars, keyboard | `#000` and `#FFF` only |
| Heatmap and week bars | `#000` and `#FFF` only: an outline means no reading, a small square means read, a filled square means the daily goal was met |
| Progress bars, level bars | `#000` and `#FFF` only |
| Book covers and thumbnails | Any of the 16 levels |
| Reader body text | Black glyphs with anti-aliased gray edges |
| Reader status bar | Text with gray edges, black progress bars of 2, 4 or 8 px, and level 11 for a bar's track |
| Ruled Lines | `#000` by default. Dark (level 6) or Light (level 11) uses a gray. Page turns draw grays, so none needs a full refresh |
| Lock screens and boot art | Any of the 16 levels |

## Fonts

Both are under the SIL Open Font License 1.1 and cover Vietnamese.

| Role | Family | Files to ship |
|---|---|---|
| UI | Inter 4.1 | `Inter-Regular.ttf`, `Inter-SemiBold.ttf` (static TTFs in the release zip from github.com/rsms/inter) |
| Reading default | Literata 3 | `Literata-Regular.ttf`, `Literata-SemiBold.ttf`, `Literata-Italic.ttf` (static TTFs from github.com/googlefonts/literata) |

The fonts screen also shows Bitter, EB Garamond, Merriweather, Noto Serif and Source Serif 4 as registry examples. All five are OFL and cover Vietnamese. The real list is in `tools/font_list.py`: a font there may lack Vietnamese, and its row then says "No Vietnamese".

## Screens

| File | What it shows |
|---|---|
| `00-controls` | Every control once: tabs, value row, button group, toggle on and off, buttons |
| `01-lock-book`, `01-lock-book-fit`, `01-lock-image`, `01-lock-art` | Lock screen: current book cover cropped or fitted, with read %, chapter and page; user image and built-in art are placeholders |
| `02-boot` | Boot mark, for a slow cold boot |
| `03-home`, `03-home-no-book` | Home: continue reading, 12-week heatmap and stats, library covers with "+210", stats and settings rows. Also the first run with nothing read |
| `03-files` | Files, opened from home's "...": File browser and USB drive under a header with a back button |
| `04-library-*` | List (default), cover grid, sort menu, folder menu, empty, no SD card, indexing |
| `05-book-details`, `05-book-details-delete` | Book details, delete confirmation |
| `06-reader-page`, `06-reader-ruled`, `06-reader-statusbar-hidden` | Reader page with status bars, with dashed Ruled Lines, with no status bar |
| `07-reader-menu`, `07-reader-goto` | Reader menu over the page (icon-only tools); go to by percent or chapter |
| `08-toc` | Contents, current chapter marked with a bar and "Reading" |
| `09-typography`, `09-typography-2`, `09-typography-3` | Typography panel with a preview, in three tabs: Style, Layout, Features. Settings, Reader defaults opens the same panel |
| `10-statusbar`, `10-statusbar-2` | Status bar settings with a live preview, a tab for the top bar and one for the bottom |
| `10-statusbar-slot`, `10-statusbar-add`, `10-statusbar-item`, `10-statusbar-width` | A slot's items in order; the items it can still take; one item, to move, remove or restyle; the most a progress bar takes of its slot |
| `11-ruled-lines` | Ruled Lines settings with a preview |
| `12-stats`, `12-stats-books` | Reading stats: today, goal, week chart, totals; per book |
| `13-settings*` | Settings home, display, date and time (`13-settings-datetime`), controls in two tabs, Touch and Keys (`13-settings-controls`, `-2`), one key's press and hold (`13-settings-controls-key`), the dictionary in use (`13-settings-dictionary`), a pick-one setting screen (`13-settings-key`), power, about |
| `14-fonts*` | Installed, get fonts with a download running, offline, download failed |
| `15-wifi*` | Networks, connected network, password entry, wrong password |
| `16-keyboard-*` | Keyboard: letters (library search), shift on, numbers and symbols. Keys are 63 px wide |
| `17-transfer`, `17-transfer-no-wifi` | File transfer with address, QR code and received files; Wi-Fi off |
| `18-frontlight` | Frontlight pull-down over the reader |
| `19-*` | Confirm dialog, toast, low battery, charging, SD card taken out while reading, SD card unreadable, error with retry |
| `20-usb-*` | USB drive, the SD card as a disk on a computer: waiting, connected, ejected, closing after a stop or an unplug, no card, card error |
| `21-dictionary-*` | A word held in the reader: found, with pages, with the panel at the top, not found with similar words, no dictionary, first lookup, SD card out |

## Notes for the firmware

- The system strip shows the Wi-Fi icon only while Kinda is on a network: during file transfer, and during a font's download once it's connected. Connecting, syncing and updating the clock take seconds and don't redraw. There is no icon for "off". The mockups are older: they show one on every screen.
- Connecting to Wi-Fi never changes the clock. `13-settings-datetime` has its own "Update over Wi-Fi", as text under Set, which its mockup doesn't show yet.
- The system strip shows the time at the moment the screen was drawn, and nothing while the clock is unset. A new minute alone doesn't redraw it: that would cost a panel update a minute on a menu. The reader's status bar does follow the minute.
- `13-settings-datetime` keeps - and + on all five values, not only on a chosen row (rule 8e), because they only mean something together, and only Set applies them.
- The sample data stays consistent within a screen and across home and stats: 214 books, 3 h 10 min this week, a 6-day streak. The reader page shows chapter 1 so it can use public-domain text, while home says chapter 22.
- The QR code on `17-transfer` is a placeholder pattern and does not scan. Draw a real one.
- The typography preview should draw 1-bit (no anti-aliasing) while the user steps a value, then refresh fully when the panel closes.
