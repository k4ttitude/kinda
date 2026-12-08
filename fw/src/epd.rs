//! E0470A14 panel scan over LCD_CAM (RGB mode) with CKV from RMT. Timing ported
//! from the vendor's EPDiy `output_lcd/lcd_driver.c` for the S31.
//!
//! The panel is landscape: 684 gate rows of 1216 pixels, 2 bits per pixel on an
//! 8-bit bus, so 304 bytes per row with the first pixel in bits 7:6. Per pixel
//! `01` darkens, `10` lightens and `00` leaves it alone.

use core::ops::Range;

use esp_hal::{
    Blocking,
    delay::Delay,
    dma::{DmaLoopBuf, DmaTxBuf, DmaTxBuffer},
    gpio::{Level, Output},
    lcd_cam::lcd::{
        ClockMode, Phase, Polarity,
        dpi::{Config, Dpi, FrameTiming},
    },
    rmt::{LoopMode, PulseCode, TxChannel},
    time::{Duration, Instant, Rate},
};

pub use kinda_panel::{DARKEN, FRAME_BYTES, FrameRow, GATE_ROWS, LIGHTEN, NOOP, ROW_BYTES};

/// Why the frame buffer always casts to word rows.
const ALIGNED: &str = "esp-hal aligns DMA buffers to 4 bytes and the frame is FRAME_BYTES";

// One gate row is 338 XCL clocks at 20 MHz = 16.9 µs: XLE 9, back porch 4,
// 304 data, 21 tail.
const XLE_CLOCKS: usize = 9;
const BACK_PORCH_CLOCKS: usize = 4;
const TAIL_CLOCKS: usize = 21;

/// One gate row's time on the bus, in ns: 338 clocks at 20 MHz.
const ROW_NS: u64 = 16_900;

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
    /// The LCD. `Dpi::send` takes it and the buffer by value, so they leave
    /// during a scan and come back after it.
    dpi: Option<Dpi<'d, Blocking>>,
    /// The frame a scan sends.
    frame: Option<DmaTxBuf>,
    /// One row of no-ops that the DMA repeats for every row: a scan that
    /// leaves every pixel alone, while `frame` is being rewritten.
    noop: Option<DmaLoopBuf>,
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
        mut noop: DmaLoopBuf,
        spv: Output<'d>,
        xoe: Output<'d>,
        mode: Output<'d>,
    ) -> Self {
        noop.fill(NOOP);
        Self { dpi: Some(dpi), frame: Some(frame), noop: Some(noop), ckv, spv, xoe, mode }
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
        self.frame.as_mut().expect("frame is back after every scan").as_mut_slice()
    }

    /// The next frame as gate rows of words, for the frame builder.
    pub fn frame_rows_mut(&mut self) -> &mut [FrameRow] {
        kinda_panel::frame_rows(self.frame_mut()).expect(ALIGNED)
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
        let frame = self.frame.take().expect("frame is back after every scan");
        let frame = self.send(frame, |_| {});
        self.frame = Some(frame);
    }

    /// Scans a frame of no-ops, which ends the previous scan's drive: a pixel
    /// keeps the voltage of its last scan until it's scanned again.
    pub fn scan_noop(&mut self) {
        let noop = self.noop.take().expect("no-op row is back after every scan");
        let noop = self.send(noop, |_| {});
        self.noop = Some(noop);
    }

    /// Scans the frame and meanwhile rewrites gate rows `rows` of it with
    /// `rewrite(row, bytes)`, each row once the LCD has sent it, for the next
    /// scan. Returns when the scan is done and every row is rewritten; a
    /// rewrite slower than the scan finishes after it.
    pub fn scan_rewriting(&mut self, rows: Range<usize>, mut rewrite: impl FnMut(usize, &mut FrameRow)) {
        let mut frame = self.frame.take().expect("frame is back after every scan");
        // The slice index checks once that `rows` lies inside the frame.
        let base = kinda_panel::frame_rows(frame.as_mut_slice()).expect(ALIGNED)[rows.clone()].as_mut_ptr();
        let first = rows.start;
        let frame = self.send(frame, |started| {
            for row in rows {
                // The LCD sends gate row r during about (r + 1..r + 2) × 16.9 µs
                // after it starts (one blank row first); the DMA reads ahead of
                // it. A row's margin on top.
                let due = started + Duration::from_micros((row as u64 + 3) * ROW_NS / 1000);
                while Instant::now() < due {
                    core::hint::spin_loop();
                }
                // SAFETY: the buffer is a static DMA buffer that outlives the
                // transfer, nothing else writes it during the scan, and this
                // row is behind the LCD, so the DMA (which reads ahead of the
                // LCD) is done with it. Internal RAM isn't cached on the S31,
                // so the DMA sees these writes as they happen. Writing through
                // a pointer while the transfer owns the buffer is outside
                // Rust's aliasing model (esp-hal has no API for it); the
                // compiler never sees the DMA's reads, so this holds in
                // practice. `base` points at row `first` of the word rows
                // `frame_rows` made (it checked the length and alignment),
                // sliced to `rows`, so `row - first` is inside that slice.
                let words = unsafe { &mut *base.add(row - first) };
                rewrite(row, words);
            }
        });
        self.frame = Some(frame);
    }

    /// Sends one frame from `buffer`, calling `during` with the time the LCD
    /// started while the DMA runs.
    fn send<B: DmaTxBuffer<Final = B>>(&mut self, buffer: B, during: impl FnOnce(Instant)) -> B {
        let dpi = self.dpi.take().expect("dpi is back after every scan");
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
            (ckv, dpi.send(false, buffer))
        });
        during(Instant::now());

        let (dpi, buffer) = match transfer {
            Ok(t) => {
                while !t.is_done() {
                    core::hint::spin_loop();
                }
                // `stop`, not `wait`: it also resets the DMA channel and the LCD FIFO.
                // After `wait`, bytes the DMA had already fetched start the next
                // frame and rotate every row (by 76 bytes with a looping buffer).
                t.stop()
            }
            Err((e, dpi, buffer)) => {
                log::error!("epd: send {e:?}");
                (dpi, buffer)
            }
        };
        self.dpi = Some(dpi);

        // CKV runs 5 rows past the LCD, so it ends within ~0.1 ms of the frame.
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
        buffer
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
