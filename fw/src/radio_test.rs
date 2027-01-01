//! The first device test of the radio (the `radio-test` feature), before
//! anything is built on it: every `EVERY` it turns the radio on, looks for
//! networks and turns it off again, and logs the memory that took. Turn
//! pages meanwhile: the update lines in the log then say whether the radio
//! holds a phase back ("a phase started N us late") or moves the gate clock.
//! It names no network in the log, only how many it found.

use embassy_futures::select::{Either, select};
use embassy_time::{Duration, Instant, Timer, with_timeout};
use esp_alloc::MemoryCapability;
use esp_hal::peripherals::WIFI;
use esp_radio::wifi::{WifiController, scan::ScanConfig};

use crate::radio::config;

const EVERY: Duration = Duration::from_secs(15);
/// A scan of all channels takes about 2 s.
const SCAN_LIMIT: Duration = Duration::from_secs(10);
/// What the unused stack is filled with.
const PAINT: u32 = 0xA5C3_5A3C;
/// Left unpainted under the caller's frame.
const MARGIN_WORDS: usize = 64;
/// Left alone at the stack's end, where esp-hal keeps its guard word.
const GUARD_WORDS: usize = 32;

unsafe extern "C" {
    static mut _stack_end_cpu0: u32;
    static _stack_start_cpu0: u32;
}

/// Fills the unused part of the main stack, for `stack_used`. Call it first
/// thing in `main`, before anything can interrupt.
#[inline(never)]
pub fn paint_stack() {
    let here = 0u32;
    let top = (&raw const here).wrapping_sub(MARGIN_WORDS).cast_mut();
    let mut at = (&raw mut _stack_end_cpu0).wrapping_add(GUARD_WORDS);
    while at < top {
        // SAFETY: `at` runs from the stack's low end, past its guard, to a
        // margin under this function's own frame. Nothing uses that part yet.
        unsafe { at.write_volatile(PAINT) };
        at = at.wrapping_add(1);
    }
}

/// The most the main stack has held since `paint_stack`, and its size.
fn stack_used() -> (usize, usize) {
    let end = (&raw const _stack_end_cpu0).cast::<u32>();
    let start = &raw const _stack_start_cpu0;
    let mut at = end.wrapping_add(GUARD_WORDS);
    // SAFETY: a volatile read of a word of the stack, which is always mapped.
    while at < start && unsafe { at.read_volatile() } == PAINT {
        at = at.wrapping_add(1);
    }
    (start.addr() - at.addr(), start.addr() - end.addr())
}

fn internal_free() -> usize {
    esp_alloc::HEAP.free_caps(MemoryCapability::Internal.into())
}

/// Runs for ever beside Kinda's own loops.
pub async fn run(mut wifi: WIFI<'static>) -> ! {
    for round in 1u32.. {
        Timer::after(EVERY).await;
        let before = internal_free();
        let mut least = before;
        let started = Instant::now();
        match WifiController::new(wifi.reborrow(), config()) {
            Ok(mut controller) => {
                let on = started.elapsed().as_millis();
                least = least.min(internal_free());
                // Samples the free heap while the scan waits for the radio.
                let watch = async {
                    loop {
                        least = least.min(internal_free());
                        Timer::after(Duration::from_millis(1)).await;
                    }
                };
                let config = ScanConfig::default();
                let scan = with_timeout(SCAN_LIMIT, controller.scan_async(&config));
                let found = match select(scan, watch).await {
                    Either::First(found) => found,
                    Either::Second(never) => never,
                };
                let scanned = started.elapsed().as_millis();
                // How many, not which.
                let found = found.map(|r| r.map(|networks| networks.len()));
                drop(controller);
                let off = started.elapsed().as_millis();
                log::info!("radio test {round}: on in {on} ms, networks {found:?} by {scanned} ms, off by {off} ms");
            }
            Err(e) => log::error!("radio test {round}: the radio didn't start: {e:?}"),
        }
        let (used, size) = stack_used();
        log::info!(
            "radio test {round}: radio heap {before} bytes free before, {least} at the least, {} after; \
             main stack used up to {used} of {size} bytes",
            internal_free()
        );
    }
    unreachable!("the rounds don't run out")
}
