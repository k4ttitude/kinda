//! The frontlight's PWM: two RMT channels looping one 20 kHz period each,
//! cool on GPIO6 and warm on GPIO7, active high. The S31 has no LEDC driver
//! in esp-hal; RMT gives the vendor's 20 kHz at 12 bits with no CPU time.

use embassy_sync::{blocking_mutex::raw::NoopRawMutex, signal::Signal};
use esp_hal::{
    Blocking,
    gpio::Level,
    rmt::{LoopMode, PulseCode, TxChannel, TxLoop},
};
use kinda_ui::light::Light;

/// RMT ticks in one PWM period: the 80 MHz group clock over 20 kHz.
pub const PERIOD: u16 = 4000;
/// Duties are worked out at the vendor's 10 bits, then scaled to `PERIOD`:
/// the dimmest step stays the vendor's 1/1024 (4 ticks, 50 ns), which the
/// LED driver was measured to follow; a 1-tick pulse (12.5 ns) drew
/// 110 mA once in the route test.
const VENDOR_FULL: u32 = 1023;

/// `light`'s (cool, warm) duties in ticks.
pub fn ticks(light: Light) -> (u16, u16) {
    let (c, w) = light.duties(VENDOR_FULL);
    let scale = |d: u32| ((d * u32::from(PERIOD) + VENDOR_FULL / 2) / VENDOR_FULL) as u16;
    (scale(c), scale(w))
}

/// The light the UI wants; the frontlight task applies the latest.
pub type Wanted = Signal<NoopRawMutex, Light>;

/// Loops one period with `duty` ticks high, or nothing (idle low) at 0.
fn start<'c>(channel: &'c mut TxChannel<'_, Blocking>, duty: u16) -> Option<TxLoop<'c>> {
    let duty = duty.min(PERIOD);
    if duty == 0 {
        return None;
    }
    // A zero length ends the data, so a full duty is two high halves.
    let code = if duty == PERIOD {
        PulseCode::new(Level::High, PERIOD / 2, Level::High, PERIOD / 2)
    } else {
        PulseCode::new(Level::High, duty, Level::Low, PERIOD - duty)
    };
    match channel.transmit_loop(&[code], LoopMode::Infinite) {
        Ok(tx) => Some(tx),
        Err(e) => {
            log::error!("frontlight: {e:?}");
            None
        }
    }
}

/// Drives the light: applies each new value from `wanted`. A change stops
/// both loops and starts them again, a few µs dark: not visible.
pub async fn run(mut cool: TxChannel<'_, Blocking>, mut warm: TxChannel<'_, Blocking>, wanted: &Wanted) -> ! {
    let mut light = wanted.wait().await;
    loop {
        let (c, w) = ticks(light);
        log::info!("frontlight: {light:?}, duties {c}/{w} of {PERIOD}");
        // Both live until the next value: dropping a loop stops it.
        let _cool = start(&mut cool, c);
        let _warm = start(&mut warm, w);
        light = wanted.wait().await;
    }
}
