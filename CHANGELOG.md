# Changelog

Each release on GitHub uses its section from this file as its notes.

## v0.1.1

- The lock screen's built-in art is now the Kinda logo, centered on white at 60% of the screen width. It shows when Power settings sets the lock screen to Art, or when there's no book cover or sleep image to show.
- One bad value in `/.kinda/device.json` no longer resets the other device settings. Kinda resets only that value and keeps the rest, so the next save doesn't write defaults over settings that were fine.
- A `device.json` over 4 KB is ignored, and Kinda starts with the default device settings.

## v0.1.0

The first release. Kinda reads EPUB and TXT books from the SD card, with layout, font and text-darkness settings, a library with list and grid views, a lock screen, and frontlight control.
