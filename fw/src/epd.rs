//! E0470A14 panel scan over LCD_CAM (RGB mode) with CKV from RMT. Timing ported
//! from the vendor's EPDiy `output_lcd/lcd_driver.c` for the S31.
//!
//! The panel is landscape: 684 gate rows of 1216 pixels, 2 bits per pixel on an
//! 8-bit bus, so 304 bytes per row with the first pixel in bits 7:6. Per pixel
//! `01` darkens, `10` lightens and `00` leaves it alone.

use esp_hal::{
    Blocking,
    delay::Delay,
    dma::DmaTxBuf,
    gpio::{Level, Output},
    lcd_cam::lcd::{
        ClockMode, Phase, Polarity,
        dpi::{Config, Dpi, FrameTiming},
    },
    rmt::{LoopMode, PulseCode, TxChannel},
    time::{Duration, Instant, Rate},
};

/// Gate rows, scanned one after another by CKV.
pub const GATE_ROWS: usize = 684;
/// Pixels in one gate row.
pub const ROW_PIXELS: usize = 1216;
/// Bytes in one gate row on the bus (4 pixels per byte).
pub const ROW_BYTES: usize = ROW_PIXELS / 4;
/// Bytes in one frame, the size of the DMA buffer.
pub const FRAME_BYTES: usize = GATE_ROWS * ROW_BYTES;

/// Four pixels that each darken one step.
pub const DARKEN: u8 = 0x55;
/// Four pixels that each lighten one step.
pub const LIGHTEN: u8 = 0xAA;
/// Four pixels left alone.
pub const NOOP: u8 = 0x00;

// One gate row is 338 XCL clocks at 20 MHz = 16.9 µs: XLE 9, back porch 4,
// 304 data, 21 tail.
const XLE_CLOCKS: usize = 9;
const BACK_PORCH_CLOCKS: usize = 4;
const TAIL_CLOCKS: usize = 21;

// CKV runs at the row period (10 MHz ticks: 15.9 µs high, 1 µs low),
// free-running for every row plus 5 extra.
const CKV_PULSE: [PulseCode; 2] = [PulseCode::new(Level::High, 159, Level::Low, 10), PulseCode::end_marker()];
const CKV_CYCLES: u16 = GATE_ROWS as u16 + 5;

/// LCD_CAM configuration for one frame of the panel.
pub fn dpi_config() -> Config {
    Config::default()
        .with_clock_mode(ClockMode { polarity: Polarity::IdleLow, phase: Phase::ShiftLow })
        .with_frequency(Rate::from_mhz(20))
        .with_timing(FrameTiming {
            horizontal_active_width: ROW_BYTES,
            horizontal_blank_front_porch: XLE_CLOCKS + BACK_PORCH_CLOCKS,
            horizontal_total_width: XLE_CLOCKS + BACK_PORCH_CLOCKS + ROW_BYTES + TAIL_CLOCKS,
            hsync_width: XLE_CLOCKS,
            hsync_position: 1,
            vertical_active_height: GATE_ROWS,
            vertical_blank_front_porch: 1,
            vertical_total_height: GATE_ROWS + 2,
            vsync_width: 1,
        })
        .with_hsync_idle_level(Level::Low)
        .with_de_idle_level(Level::High)
        .with_hs_blank_en(false)
}

pub struct Epd<'d> {
    /// The LCD and the frame it sends. `Dpi::send` takes both by value, so they
    /// leave together during a scan and come back together.
    lcd: Option<(Dpi<'d, Blocking>, DmaTxBuf)>,
    ckv: TxChannel<'d, Blocking>,
    spv: Output<'d>,
    xoe: Output<'d>,
    mode: Output<'d>,
}

impl<'d> Epd<'d> {
    pub fn new(
        dpi: Dpi<'d, Blocking>,
        ckv: TxChannel<'d, Blocking>,
        frame: DmaTxBuf,
        spv: Output<'d>,
        xoe: Output<'d>,
        mode: Output<'d>,
    ) -> Self {
        Self { lcd: Some((dpi, frame)), ckv, spv, xoe, mode }
    }

    /// Gate driver on: XOE and MODE high. Only with the TPS65185 rails up.
    pub fn output_on(&mut self) {
        self.xoe.set_high();
        self.mode.set_high();
    }

    /// Gate driver off. Must precede the rails going down by at least 12 µs.
    pub fn output_off(&mut self) {
        self.xoe.set_low();
        self.mode.set_low();
        Delay::new().delay_micros(12);
    }

    /// The next frame: `FRAME_BYTES`, one gate row after another.
    pub fn frame_mut(&mut self) -> &mut [u8] {
        let (_, frame) = self.lcd.as_mut().expect("frame is back after every scan");
        frame.as_mut_slice()
    }

    /// EPDiy's clear: 3 cycles of 10 darken, 10 lighten and 3 no-op frames.
    /// Leaves the screen white and the frame all no-ops. Needs the gate
    /// driver on. Yields between frames so other tasks (input polling) run.
    pub async fn clear(&mut self) {
        for _ in 0..3 {
            for (byte, frames) in [(DARKEN, 10), (LIGHTEN, 10), (NOOP, 3)] {
                self.frame_mut().fill(byte);
                for _ in 0..frames {
                    self.scan();
                    embassy_futures::yield_now().await;
                }
            }
        }
    }

    /// Scans the frame once. Blocks for the frame, about 11.6 ms.
    pub fn scan(&mut self) {
        let (dpi, frame) = self.lcd.take().expect("frame is back after every scan");
        let delay = Delay::new();

        // Start of frame, vendor order: SPV low and CKV start together, SPV high
        // after 17 µs, LCD start 15 µs later.
        let (ckv, transfer) = critical_section::with(|_| {
            self.spv.set_low();
            let ckv = self.ckv.transmit_loop(&CKV_PULSE, LoopMode::Finite(CKV_CYCLES));
            delay.delay_micros(17);
            self.spv.set_high();
            delay.delay_micros(15);
            set_vendor_lcd_bits(&dpi);
            (ckv, dpi.send(false, frame))
        });

        self.lcd = Some(match transfer {
            Ok(t) => {
                while !t.is_done() {
                    core::hint::spin_loop();
                }
                // `stop`, not `wait`: it also resets the DMA channel and the LCD FIFO.
                // After `wait`, bytes the DMA had already fetched start the next
                // frame and rotate every row (by 76 bytes with a looping buffer).
                t.stop()
            }
            Err((e, dpi, frame)) => {
                log::error!("epd: send {e:?}");
                (dpi, frame)
            }
        });

        // CKV runs 5 rows past the LCD, so it ends within ~0.1 ms.
        match ckv {
            Ok(ckv) => {
                let deadline = Instant::now() + Duration::from_millis(2);
                while !ckv.is_loopcount_interrupt_set() {
                    if Instant::now() > deadline {
                        log::warn!("epd: CKV still running 2 ms after the frame");
                        break;
                    }
                    core::hint::spin_loop();
                }
            }
            Err(e) => log::error!("epd: ckv {e:?}"),
        }
    }
}

/// Sets two LCD_CAM bits that esp-hal's `Dpi` leaves at reset, as the vendor
/// does: keep driving data for the whole RGB line, and the S31 transfer buffer.
fn set_vendor_lcd_bits(_dpi: &Dpi<'_, Blocking>) {
    // SAFETY: we own the `Dpi`, so nothing else drives LCD_CAM, and the caller
    // holds a critical section, so these read-modify-writes are not interrupted.
    let lcd = unsafe { &*esp32s31::LCD_CAM::ptr() };
    lcd.lcd_user().modify(|_, w| w.lcd_always_out_en().set_bit());
    lcd.lcd_trans_buff_cfg().modify(|_, w| w.lcd_trans_buffer_ena().set_bit());
}
