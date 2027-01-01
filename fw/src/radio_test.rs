//! Figures for the device tests of the radio (the `radio-test` feature): how
//! much of the radio's heap and of the main stack was ever used. They go to
//! the log after each job. The stack figure counts from the boot, so first do
//! what goes deepest: delete `/.kinda/covers/`, then open a library with a PNG
//! cover and a progressive JPEG one.

use embassy_futures::select::{Either, select};
use embassy_time::{Duration, Timer};
use esp_alloc::MemoryCapability;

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

fn radio_heap_free() -> usize {
    esp_alloc::HEAP.free_caps(MemoryCapability::Internal.into())
}

/// Runs `job` and logs what it took. The radio heap's low point is sampled
/// each ms and while no Kinda code holds the core, so one inside the driver's
/// start is missed.
pub async fn measured<T>(job: impl Future<Output = T>) -> T {
    let before = radio_heap_free();
    let mut least = before;
    let watch = async {
        loop {
            least = least.min(radio_heap_free());
            Timer::after(Duration::from_millis(1)).await;
        }
    };
    let out = match select(job, watch).await {
        Either::First(out) => out,
        Either::Second(never) => never,
    };
    let (used, size) = stack_used();
    log::info!(
        "radio test: radio heap {before} bytes free before, {least} in the lowest sample, {} after; main stack used up to {used} of {size} bytes",
        radio_heap_free()
    );
    out
}
