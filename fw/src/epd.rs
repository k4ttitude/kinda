//! E0470A14 panel scan over LCD_CAM (RGB mode) with CKV from RMT. Timing ported
//! from the vendor's EPDiy `output_lcd/lcd_driver.c` for the S31.
//!
//! The panel is landscape 1216×684 with 2 bits per pixel on an 8-bit bus:
//! 304 bytes per gate row, first pixel in bits 7:6. Per pixel `01` darkens,
//! `10` lightens and `00` leaves it alone.

use esp_hal::{
    Blocking,
    delay::Delay,
    dma::DmaLoopBuf,
    gpio::{Level, Output},
    lcd_cam::lcd::{
        ClockMode, Phase, Polarity,
        dpi::{Config, Dpi, FrameTiming},
    },
    rmt::{LoopMode, PulseCode, TxChannel},
    time::Rate,
};

pub const WIDTH: usize = 1216;
pub const HEIGHT: usize = 684;
pub const LINE_BYTES: usize = WIDTH / 4;

pub const DARKEN: u8 = 0x55;
pub const LIGHTEN: u8 = 0xAA;
pub const NOOP: u8 = 0x00;

// One gate row is 338 XCL clocks at 20 MHz = 16.9 µs: XLE 9, back porch 4,
// 304 data, 21 tail. CKV runs at the same period (10 MHz ticks: 15.9 µs high,
// 1 µs low), free-running for every row plus 5 extra.
const CKV_PULSE: [PulseCode; 2] = [PulseCode::new(Level::High, 159, Level::Low, 10), PulseCode::end_marker()];
const CKV_CYCLES: u16 = HEIGHT as u16 + 5;

pub fn dpi_config() -> Config {
    Config::default()
        .with_clock_mode(ClockMode { polarity: Polarity::IdleLow, phase: Phase::ShiftLow })
        .with_frequency(Rate::from_mhz(20))
        .with_timing(FrameTiming {
            horizontal_active_width: LINE_BYTES,
            horizontal_blank_front_porch: 9 + 4,
            horizontal_total_width: 9 + 4 + LINE_BYTES + 21,
            hsync_width: 9,
            hsync_position: 1,
            vertical_active_height: HEIGHT,
            vertical_blank_front_porch: 1,
            vertical_total_height: HEIGHT + 2,
            vsync_width: 1,
        })
        .with_hsync_idle_level(Level::Low)
        .with_de_idle_level(Level::High)
        .with_hs_blank_en(false)
}

pub struct Epd<'d> {
    dpi: Option<Dpi<'d, Blocking>>,
    ckv: TxChannel<'d, Blocking>,
    /// One row, repeated by the DMA for every row of the frame.
    line: Option<DmaLoopBuf>,
    spv: Output<'d>,
    xoe: Output<'d>,
    mode: Output<'d>,
}

impl<'d> Epd<'d> {
    pub fn new(
        dpi: Dpi<'d, Blocking>,
        ckv: TxChannel<'d, Blocking>,
        line: DmaLoopBuf,
        spv: Output<'d>,
        xoe: Output<'d>,
        mode: Output<'d>,
    ) -> Self {
        Self { dpi: Some(dpi), ckv, line: Some(line), spv, xoe, mode }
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

    /// Scans one frame with every row the same: `fill` writes that row.
    /// Returns the LCD frame time in µs.
    pub fn frame(&mut self, fill: impl FnOnce(&mut [u8])) -> u64 {
        let mut line = self.line.take().expect("line buffer");
        fill(&mut line);
        let dpi = self.dpi.take().expect("dpi");
        let delay = Delay::new();

        // Start of frame, vendor order: SPV low and CKV start together, SPV high
        // after 17 µs, LCD start 15 µs later.
        let (ckv, transfer, started) = critical_section::with(|_| {
            self.spv.set_low();
            let ckv = self.ckv.transmit_loop(&CKV_PULSE, LoopMode::Finite(CKV_CYCLES));
            delay.delay_micros(17);
            self.spv.set_high();
            delay.delay_micros(15);
            vendor_lcd_bits();
            let started = esp_hal::time::Instant::now();
            (ckv, dpi.send(false, line), started)
        });

        let (dpi, line, elapsed) = match transfer {
            Ok(t) => {
                while !t.is_done() {}
                let elapsed = started.elapsed().as_micros();
                // `stop`, not `wait`: it also resets the DMA channel and the LCD FIFO.
                // After `wait`, bytes the looping DMA had already fetched start the
                // next frame and rotate every row (by 76 bytes, measured).
                let (dpi, line) = t.stop();
                (dpi, line, elapsed)
            }
            Err((e, dpi, line)) => {
                log::error!("epd: send {e:?}");
                (dpi, line, 0)
            }
        };
        match ckv {
            Ok(l) => {
                while !l.is_loopcount_interrupt_set() {}
            }
            Err(e) => log::error!("epd: ckv {e:?}"),
        }
        self.dpi = Some(dpi);
        self.line = Some(line);
        elapsed
    }
}

/// LCD_CAM bits the vendor sets that esp-hal's `Dpi` leaves at reset: keep
/// driving data for the whole RGB line, and the S31 transfer buffer.
fn vendor_lcd_bits() {
    // SAFETY: only this driver uses LCD_CAM, and these bits belong to no other field.
    let lcd = unsafe { &*esp32s31::LCD_CAM::ptr() };
    lcd.lcd_user().modify(|_, w| w.lcd_always_out_en().set_bit());
    lcd.lcd_trans_buff_cfg().modify(|_, w| w.lcd_trans_buffer_ena().set_bit());
}

/// Reads back the vendor bits after `Dpi::send`, which resets the LCD.
pub fn vendor_lcd_bits_state() -> (bool, bool) {
    // SAFETY: read only.
    let lcd = unsafe { &*esp32s31::LCD_CAM::ptr() };
    (
        lcd.lcd_user().read().lcd_always_out_en().bit(),
        lcd.lcd_trans_buff_cfg().read().lcd_trans_buffer_ena().bit(),
    )
}
