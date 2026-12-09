# Kinda

Kinda is e-reader firmware for the Metalio E-Ink 4 Plus (ESP32-S31, 4.7" 1216×684 e-paper), written in Rust. It reads EPUB and TXT books from the SD card. It also runs on a desktop as an SDL2 simulator, so you can work on the UI without the device.

## Repo layout

| Folder | Crate | What it is |
|---|---|---|
| `ui/` | `kinda-ui` | The user interface: screens, reader, fonts, layout. Shared by the firmware and the simulator. |
| `sim/` | `kinda-sim` | Desktop simulator: runs `kinda-ui` in an SDL2 window. |
| `panel/` | `kinda-panel` | Panel images and waveform frames, without hardware, so the host can test them. |
| `fw/` | `kinda-fw` | The firmware. Its own workspace for the `riscv32imafc-unknown-none-elf` target, pinned to esp-hal commit `4eafe04`. |
| `design/` | | HTML mockups of every screen. |

The root workspace holds `ui`, `sim` and `panel`. `fw/` is excluded from it and builds on its own.

## Toolchain setup

`rust-toolchain.toml` pins Rust 1.100.1 with clippy, rustfmt and the `riscv32imafc-unknown-none-elf` target. With rustup installed, the first `cargo` command in the repo installs all of it. To install it up front:

```bash
rustup toolchain install
```

The simulator needs SDL2, found through pkg-config.

On Arch Linux (`sdl2-compat` provides SDL2):

```bash
sudo pacman -S sdl2-compat pkgconf
```

On macOS:

```bash
brew install sdl2 pkgconf
```

Flashing needs espflash 4.7 or newer. Building it needs the libudev headers, which systemd provides on Arch and `libudev-dev` provides on Debian and Ubuntu:

```bash
cargo install espflash --locked
```

## Run the simulator

At the repo root:

```bash
cargo run -p kinda-sim
```

The SD card is a folder, `~/.local/share/kinda-sim/sd` by default. Put `.epub` and `.txt` books in it. Options:

- `--sd DIR` uses another folder as the SD card.
- `--ppi N` sets the monitor's pixel density when the system reports it wrong. The window opens at the panel's real size.
- `--shots OUT` runs without a window and writes a PGM image of each screen to `OUT`.

Keys:

| Key | Does |
|---|---|
| Left, Right | PREV, NEXT page keys |
| H | HOME |
| `+` or `=`, `-` | Volume up, volume down |
| P | Power |
| Enter | BOOT |
| Mouse | Click to tap, hold to long-press, drag to swipe |
| D | Panel preview: shows the image as the panel draws it (grays dithered) |
| Z | Switch between real size and one pixel per screen pixel (only when the monitor DPI is known) |
| B | Battery level: 82, 20, 5, 2% |
| C | USB in or out |
| Esc | Quit (the device goes to sleep) |

## Test and lint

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

## Build the firmware

```bash
cd fw && cargo build --release
```

The ELF lands in `fw/target/riscv32imafc-unknown-none-elf/release/kinda-fw`.

## Flash the device

Connect the device over USB. On Linux the port is `/dev/ttyACM0`, and your user needs read and write access to it after each plug-in:

```bash
sudo setfacl -m u:$USER:rw /dev/ttyACM0
```

On macOS the port is `/dev/cu.usbmodem*`.

A running `espflash monitor` holds the port and makes flashing fail, so stop it first:

```bash
pkill -f "espflash monitor"
```

Then flash from `fw/` with the flash settings in `fw/.cargo/config.toml` (80 MHz, QIO), and watch the log:

```bash
espflash flash --chip esp32s31 --flash-freq 80mhz --flash-mode qio --port /dev/ttyACM0 target/riscv32imafc-unknown-none-elf/release/kinda-fw
```

```bash
espflash monitor --chip esp32s31 --port /dev/ttyACM0
```

### Flash a release image

Each tagged release on GitHub has `kinda-fw-<tag>.bin`, one image that starts at address 0x0 (bootloader, partition table and app), and its `.sha256` checksum. Check the file, then write it:

```bash
shasum -a 256 -c kinda-fw-<tag>.bin.sha256
```

```bash
espflash write-bin --chip esp32s31 --port /dev/ttyACM0 0x0 kinda-fw-<tag>.bin
```

## Releases

Pushing a tag runs `.github/workflows/release.yml`. It runs the tests and both clippy commands with warnings as errors, builds the firmware, and publishes a GitHub Release with the image and its checksum.

## License

MIT, see `LICENSE`. Third-party fonts, code and data are listed in `THIRD_PARTY`.
