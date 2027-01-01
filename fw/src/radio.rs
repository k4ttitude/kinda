//! The Wi-Fi radio. It's off unless a job the user started needs it, and it
//! goes off when that job ends, fails or runs out of time.

#[cfg(feature = "radio-test")]
use esp_radio::wifi::ControllerConfig;

/// The radio's own heap: what the 64 KiB of internal SRAM that the
/// bootloader leaves has over after the SD card's bounce buffer. Wi-Fi
/// buffers and the driver's stacks have to be in internal SRAM; taken from
/// the other statics, the main stack would lose them.
const HEAP_BYTES: usize = esp_bootloader_esp_idf::RECLAIMED_MEMORY_SIZE - crate::sd::BOUNCE_BYTES - ALIGNING;
/// Lost at most to the bounce buffer's 64-byte alignment.
const ALIGNING: usize = 64;

/// Gives the heap the radio's part of the internal SRAM. Call it once, after
/// the PSRAM's: an allocation that may go anywhere takes the first region
/// with room, and this one is for the radio.
pub fn add_heap() {
    esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: HEAP_BYTES);
}

/// How the driver shares out its buffers. Its defaults are for throughput and
/// may take more than `HEAP_BYTES` at once: 10 receive buffers of 1.6 KB for
/// good, and up to 32 frames each way. Kinda sends and reads a few KB at a
/// time. 6 + 8 + 8 buffers are 35 KB at the very most, and the driver's own
/// stacks and state fit beside them.
#[cfg(feature = "radio-test")]
pub fn config() -> ControllerConfig {
    ControllerConfig::default()
        .with_static_rx_buf_num(6)
        .with_dynamic_rx_buf_num(8)
        .with_rx_queue_size(8)
        .with_dynamic_tx_buf_num(8)
        .with_tx_queue_size(8)
}
