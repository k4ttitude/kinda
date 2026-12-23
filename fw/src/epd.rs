//! E0470A14 panel scan over LCD_CAM (RGB mode) with CKV from RMT. Timing ported
//! from the vendor's EPDiy `output_lcd/lcd_driver.c` for the S31.
//!
//! The panel is landscape: 684 gate rows of 1216 pixels, 2 bits per pixel on an
//! 8-bit bus, so 304 bytes per row with the first pixel in bits 7:6. Per pixel
//! `01` darkens, `10` lightens and `00` leaves it alone.

use core::{marker::PhantomData, ops::Range};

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
use kinda_panel::{
    drive::{CLEAR_REST_SCANS, CLEAR_SCANS},
    schedule::RowQueue,
};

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

    /// The clear before `Drive::Full` (see `CLEAR_SCANS`), one flash.
    /// Leaves the screen white and the frame all no-ops. Needs the gate
    /// driver on. Yields between frames so other tasks (input polling) run.
    pub async fn clear(&mut self) {
        for (byte, scans) in [(DARKEN, CLEAR_SCANS), (LIGHTEN, CLEAR_SCANS), (NOOP, CLEAR_REST_SCANS)] {
            self.frame_mut().fill(byte);
            for _ in 0..scans {
                self.scan().await;
                embassy_futures::yield_now().await;
            }
        }
    }

    /// Scans the frame once, about 11.8 ms. Doesn't yield.
    pub async fn scan(&mut self) {
        let frame = self.frame.take().expect("frame is back after every scan");
        let (frame, ()) = self.send(frame, async |_| {}).await;
        self.frame = Some(frame);
    }

    /// Scans the frame once and yields once to other tasks (the input
    /// poller, under 0.5 ms) while the DMA sends it, so a run of phases that
    /// repeat the frame doesn't shut the poller out. The scan takes 11.8 ms,
    /// and it ends after the yield returns, so a slow task only delays its
    /// end, never cuts it short.
    pub async fn scan_polling(&mut self) {
        let frame = self.frame.take().expect("frame is back after every scan");
        let (frame, ()) = self.send(frame, async |_| embassy_futures::yield_now().await).await;
        self.frame = Some(frame);
    }

    /// Scans a frame of no-ops, which ends the previous scan's drive: a pixel
    /// keeps the voltage of its last scan until it's scanned again.
    pub async fn scan_noop(&mut self) {
        let noop = self.noop.take().expect("no-op row is back after every scan");
        let (noop, ()) = self.send(noop, async |_| {}).await;
        self.noop = Some(noop);
    }

    /// Gate rows `rows` of the frame for building it while no scan runs:
    /// every row can be taken at once.
    pub fn idle_rows(&mut self, rows: Range<usize>) -> RowWriter<'_> {
        RowWriter::new(&mut self.frame_rows_mut()[rows.clone()], rows.start, None)
    }

    /// Scans the frame and meanwhile runs `during` with the frame's gate
    /// rows `rows`, which hands each row out once the LCD has sent it, for
    /// the next scan. Returns when the scan is done and `during` has
    /// returned; `during` must have rewritten every row it took by then.
    /// The rows can go to both cores (see `RowWriter`).
    pub async fn scan_rewriting<R>(&mut self, rows: Range<usize>, during: impl AsyncFnOnce(&RowWriter<'_>) -> R) -> R {
        let mut frame = self.frame.take().expect("frame is back after every scan");
        // The slice index checks once that `rows` lies inside the frame.
        let words: *mut [FrameRow] = &raw mut kinda_panel::frame_rows(frame.as_mut_slice()).expect(ALIGNED)[rows.clone()];
        let (frame, out) = self
            .send(frame, async |started| {
                // SAFETY: the buffer is a static DMA buffer that outlives the
                // transfer, and nothing but the writer touches it during the
                // scan. The writer hands out each row once, and only once the
                // LCD has sent it, so the DMA (which reads ahead of the LCD)
                // is done with it. Internal RAM isn't cached on the S31, so
                // the DMA sees these writes as they happen. Writing while the
                // transfer owns the buffer is outside Rust's aliasing model
                // (esp-hal has no API for it); the compiler never sees the
                // DMA's reads, so this holds in practice. The writer lives
                // only inside this closure, so it ends before the buffer
                // comes back.
                let writer = RowWriter::new(unsafe { &mut *words }, rows.start, Some(started));
                during(&writer).await
            })
            .await;
        self.frame = Some(frame);
        out
    }

    /// Sends one frame from `buffer`, running `during` with the time the LCD
    /// started while the DMA runs. The frame's end is then a spin: a yield
    /// there could start the next phase late.
    async fn send<B: DmaTxBuffer<Final = B>, R>(&mut self, buffer: B, during: impl AsyncFnOnce(Instant) -> R) -> (B, R) {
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
        let out = during(Instant::now()).await;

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
        (buffer, out)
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

/// Gate rows of the frame, handed out one at a time and each once, so the
/// two cores can build one frame together (see `kinda_panel::schedule`).
/// During a scan a row comes out only once the LCD has sent it.
pub struct RowWriter<'f> {
    /// Row `first` of the frame, then the rest of the range.
    words: *mut FrameRow,
    first: usize,
    queue: RowQueue,
    /// When the LCD started sending this frame; `None` when no scan runs.
    sent_from: Option<Instant>,
    _frame: PhantomData<&'f mut [FrameRow]>,
}

// SAFETY: `take` gives each row out at most once (`RowQueue`), so two cores
// holding `&RowWriter` never get the same row; the rows are disjoint parts
// of the borrowed frame, which outlives the writer.
unsafe impl Sync for RowWriter<'_> {}

impl<'f> RowWriter<'f> {
    fn new(words: &'f mut [FrameRow], first: usize, sent_from: Option<Instant>) -> Self {
        let rows = first..first.saturating_add(words.len());
        Self { words: words.as_mut_ptr(), first, queue: RowQueue::new(rows), sent_from, _frame: PhantomData }
    }

    /// The next row nobody has taken, as its number and its words, once the
    /// LCD has sent it (it spins until then); `None` once all are taken.
    #[expect(clippy::mut_from_ref, reason = "each row goes out once: see the SAFETY comment")]
    pub fn take(&self) -> Option<(usize, &mut FrameRow)> {
        let row = self.queue.take()?;
        if let Some(started) = self.sent_from {
            // The LCD sends gate row r during about (r + 1..r + 2) × 16.9 µs
            // after it starts (one blank row first); the DMA reads ahead of
            // it. A row's margin on top.
            let due = started + Duration::from_micros((row as u64 + 3) * ROW_NS / 1000);
            while Instant::now() < due {
                core::hint::spin_loop();
            }
        }
        // SAFETY: `RowQueue` hands `row` out once, and it lies in
        // `first..first + len` of the slice `words` came from, so the
        // pointer is in bounds and no other reference to this row exists.
        // During a scan the LCD has sent it (see `Epd::scan_rewriting`).
        Some((row, unsafe { &mut *self.words.add(row - self.first) }))
    }
}
