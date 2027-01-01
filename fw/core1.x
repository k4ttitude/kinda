/* Keeps the second core's first two functions next to each other.

   esp-hal's `start_core1_init` ends in `j start_core1_init_impl`, and `j`
   reaches 1 MB. The linker puts functions where it likes, so once Kinda's
   code outgrew that (with TLS, on 2027-01-01) it stopped linking: "relocation
   R_RISCV_JAL out of range". Here they get a place of their own, after all
   other code. The pattern has no hash in it, so a new compiler or esp-hal
   doesn't matter; if the functions get other names, the same link error says
   so. Goes when esp-hal uses a longer jump (`tail`).

   Passed before linkall.x in .cargo/config.toml: the first match wins. */
SECTIONS {
  .text.core1_start : ALIGN(4) {
    *(.text.*start_core1_init*)
  } > ROM
}
INSERT AFTER .text;
