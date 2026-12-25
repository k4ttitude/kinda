<p align="center"><img src="design/logo/kinda-art.svg" alt="Kinda" width="360"></p>

<br/>

<div align="center">

Open-source e-reader firmware for the Metalio E-Ink 4 Plus, written in Rust.

<b>Kinda is built for reading. It turns pages quickly, renders text well, and keeps the interface minimal.</b>

[Download](../../releases) • [Install](#install) • [Simulator](#run-the-simulator) • [For developers](#for-developers)

</div>

> Kinda is in early development. The roadmap below lists the features still to come.

## Main features

- **Reading.** Kinda opens EPUB 2/3 and TXT books. It has a table of contents, goes to a chapter or a percent, and saves progress per book.
- **Text rendering.** Kinda anti-aliases text through the panel's gray waveforms, with adjustable darkness, weight and hinting.
- **Layout options.** Settings cover the font, size (24 to 64 px), line spacing, left or justified alignment, paragraph spacing, first-line indent, and each of the four margins.
- **Hyphenation.** Kinda hyphenates English books. One setting turns it off.
- **Custom fonts.** Any TTF or OTF font copied to `/.kinda/fonts/` on the SD card is available for reading. EPUBs can also use their own embedded fonts. Text shaping handles Vietnamese and other accented scripts.
- **Ruled Lines.** Kinda can draw a solid, dashed or dotted line under each line of text, like notebook paper.
- **Status bars.** The top and bottom bars each have a left, center and right slot. A slot can show the clock, book, chapter, page, progress, battery or time left.
- **Reading stats.** Kinda counts time and pages per day and per book, with a streak and a daily goal.
- **Dictionary.** Hold a word to see its definition in a panel over the page. Kinda reads StarDict dictionaries from the SD card, finds the plain form of common English endings, and offers similar words when there is no match. Settings, Reader defaults picks the dictionary or turns it off.
- **Library.** The library lists every book on the SD card as a list or a cover grid, with book details.
- **Lock screen.** While the device sleeps, the screen shows the current book's cover, an image from `/.kinda/sleep/`, or built-in art.
- **Controls.** Kinda responds to tap, long-press and swipe, and to every hardware key. Touch areas and most keys can be set, each with its own action for a press and a hold. A short press of POWER can have one too.
- **Frontlight.** The warm and cool light are adjustable on the device.
- **USB drive.** Files, USB drive shows the SD card as a disk on a computer over the USB cable. Kinda restarts when the computer ejects it. While it is a disk, flashing and the log don't work.
- **Data on the SD card.** Kinda stores settings and reading progress in `/.kinda/`, so reflashing the firmware keeps them.

## Performance

A page turn takes about 0.4 s, measured on the device. Kinda draws the next page while the current one is being read, so a turn inside a chapter only waits for the panel. A full refresh, which clears the panel, takes about 0.65 s and runs every 6 pages by default.

## Roadmap

- Focus reading
- A file browser on the device
- Wi-Fi: font downloads, book upload from a browser, and network time
- Reading progress sync with KOReader-compatible servers, including self-hosted ones

## Install

Requirements: a USB-C cable and [espflash](https://github.com/esp-rs/espflash/releases) 4.7 or newer. On Linux, the serial port needs write access, as [Flash the device](#flash-the-device) explains.

1. Download `kinda-fw-<version>.bin` and its `.sha256` file from the [Releases](../../releases) page.
2. Check the download:

   ```bash
   shasum -a 256 -c kinda-fw-<version>.bin.sha256
   ```

3. Connect the device over USB and write the image:

   ```bash
   espflash write-bin --chip esp32s31 0x0 kinda-fw-<version>.bin
   ```

4. espflash restarts the device when it finishes, and Kinda starts.

Installing replaces the firmware on the device and the settings it keeps in its own memory. The way back to the firmware it had before is a copy, made before installing:

```bash
espflash read-flash --chip esp32s31 0x0 0x1000000 before-kinda.bin
```

The file is 16 MB and can hold saved Wi-Fi passwords. Writing it to the same address brings that firmware back:

```bash
espflash write-bin --chip esp32s31 0x0 before-kinda.bin
```

Books can go anywhere on the SD card, formatted as FAT32. Kinda skips folders whose names start with a dot.

Dictionaries go in `/dictionaries/`, each in a folder of its own with its StarDict files: `.idx`, `.ifo`, `.dict` or `.dict.dz`, and `.syn` if it has one. An index packed as `.idx.gz` has to be unpacked first. The folder's name is the name Kinda shows. The first lookup in a large dictionary reads its word list once, which can take a few seconds.

## Desktop simulator

Kinda also runs in a desktop window on Linux and macOS, for trying it without the device. See [Run the simulator](#run-the-simulator).

---

## For developers

Kinda is written in Rust. The same UI code runs on the device and in the desktop simulator.

### Repo layout

| Folder | Crate | What it is |
| --- | --- | --- |
| `ui/` | `kinda-ui` | The user interface: screens, reader, fonts, layout. The firmware and the simulator share it. |
| `sim/` | `kinda-sim` | Desktop simulator. It runs `kinda-ui` in an SDL2 window. |
| `panel/` | `kinda-panel` | Panel images and waveform frames, built without hardware so the host can test them. |
| `usb/` | `kinda-usb` | The USB drive's protocol and states, built without hardware so the host can test them. |
| `remote/` | `kinda-remote` | The commands of the remote control for tests. Only firmware built with the `remote` feature has it. |
| `fw/` | `kinda-fw` | The firmware. It is its own workspace for the `riscv32imafc-unknown-none-elf` target, pinned to esp-hal commit `4eafe04`. |
| `design/` | | HTML mockups of every screen. |
| `site/` | | Kinda's web page, which can also install the firmware. |

The root workspace holds `ui`, `sim` and `panel`. It leaves out `fw/`, which builds on its own.

### Toolchain setup

`rust-toolchain.toml` pins Rust 1.100.1 with clippy, rustfmt and the `riscv32imafc-unknown-none-elf` target. With rustup installed, the first `cargo` command in the repo installs all of it. To install it up front:

```bash
rustup toolchain install
```

The simulator needs SDL2 and finds it through pkg-config.

On Arch Linux, `sdl2-compat` provides SDL2:

```bash
sudo pacman -S sdl2-compat pkgconf
```

On macOS:

```bash
brew install sdl2 pkgconf
```

Flashing needs espflash 4.7 or newer. Building espflash needs the libudev headers, which systemd provides on Arch and `libudev-dev` provides on Debian and Ubuntu:

```bash
cargo install espflash --locked
```

### Run the simulator

At the repo root:

```bash
cargo run -p kinda-sim
```

The SD card is a folder, `~/.local/share/kinda-sim/sd` by default. Put `.epub` and `.txt` books in it. Options:

- `--sd DIR` uses another folder as the SD card.
- `--ppi N` sets the monitor's pixel density when the system reports it wrong. The window opens at the panel's real size.
- `--shots OUT` runs without a window and writes a PGM image of each screen to `OUT`.

Keys:

| Key | Action |
| --- | --- |
| Left, Right | PREV, NEXT page keys |
| H | HOME |
| `+` or `=`, `-` | Volume up, volume down |
| P | Power |
| Enter | BOOT |
| Mouse | Click to tap, hold to long-press, drag to swipe |
| D | Panel preview, which shows the image as the panel draws it, with grays dithered |
| Z | Switch between real size and one pixel per screen pixel, only when the monitor DPI is known |
| B | Battery level: 82, 20, 5, 2% |
| C | USB in or out |
| U | With USB drive open: a PC connects, then ejects |
| K | SD card out or in |
| Esc | Quit, and the device goes to sleep |

### Test and lint

At the repo root:

```bash
cargo test --workspace
```

```bash
cargo clippy --workspace --all-targets
```

In `fw/`:

```bash
cd fw && cargo clippy --release
```

Both clippy runs must finish with no warnings.

### Build the firmware

```bash
cd fw && cargo build --release
```

Cargo writes the ELF to `fw/target/riscv32imafc-unknown-none-elf/release/kinda-fw`.

### Flash the device

Connect the device over USB. On Linux the port is `/dev/ttyACM0`, and the user account needs read and write access to it after each plug-in:

```bash
sudo setfacl -m u:$USER:rw /dev/ttyACM0
```

On macOS the port is `/dev/cu.usbmodem*`.

A running `espflash monitor` holds the port and makes flashing fail, so stop it first:

```bash
pkill -f "espflash monitor"
```

Then flash from `fw/` with the 80 MHz QIO flash settings from `fw/.cargo/config.toml`, and watch the log:

```bash
espflash flash --chip esp32s31 --flash-freq 80mhz --flash-mode qio --port /dev/ttyACM0 target/riscv32imafc-unknown-none-elf/release/kinda-fw
```

```bash
espflash monitor --chip esp32s31 --port /dev/ttyACM0
```

### Test on the device

Firmware built with the `remote` feature takes commands over the USB cable: taps, swipes, keys, and a few for tests. A normal build and the releases don't have it. The tools need only Python 3.

1. In `fw/`, build with the feature, and flash as above:

   ```bash
   cargo build --release --features remote
   ```

2. Send commands from the repo's root. `help` lists them all, and `--log` prints the log:

   ```bash
   tools/remote.py key next
   ```

   ```bash
   tools/remote.py --log 10 tap 342 600
   ```

3. Measure page turns: ten forward and ten back, from the start of a chapter.

   ```bash
   tools/page_bench.py run --book /books/a.epub --chapter 3 -o before.json
   ```

4. Flash the other build, measure again into `after.json`, and compare the two page by page:

   ```bash
   tools/page_bench.py compare before.json after.json
   ```

5. Compare ways to drive the page when the dictionary closes. It looks up 20 words with each (5 with `page`, as many as Kinda closes that way on one page) and stops for you to look at the page:

   ```bash
   tools/lookup_ghosts.py --book /books/a.epub --chapter 3 page region full
   ```

6. Count the panel updates that fail, by how soon each starts after the last one ended (in ms):

   ```bash
   tools/panel_gaps.py --book /books/a.epub --chapter 3 0 200 219 220 221 300
   ```

7. Go back to the normal build. If you used `sandbox on` or a benchmark was interrupted, first run this, since a normal build never deletes the test files:

   ```bash
   tools/remote.py sandbox off
   ```

   Then run `cargo build --release` in `fw/`, and flash it.

The benchmark leaves the reading place, stats and settings as they were. It restarts Kinda with test copies of them in `/.kinda-test/`, and deletes that folder at the end. If the cable is pulled meanwhile, `tools/remote.py sandbox off` does that. While the test copies are in use, a PC can only read the USB drive. Commands sent without `sandbox on` act on the real files, as a finger would.

`python3 tools/test_page_bench.py`, `python3 tools/test_lookup_ghosts.py` and `python3 tools/test_panel_gaps.py` test the tools without a device.

### Releases

Pushing a tag runs `.github/workflows/release.yml`. It runs the tests and both clippy commands with warnings as errors, builds the firmware, and publishes a GitHub Release with the image and its checksum.

After a release, `.github/workflows/pages.yml` builds the web page from `site/` with the new image. To see the page locally, put the image and its `.sha256` file in `site/firmware/`, then run:

```bash
python3 site/build.py site/firmware/kinda-fw-<version>.bin --draft
```

```bash
python3 -m http.server --directory site/out
```

## License

MIT. See `LICENSE`. Third-party fonts, code and data are listed in `THIRD_PARTY`.
