// Writes Kinda to a Metalio E-Ink 4 Plus over Web Serial, with Espressif's esptool-js.
// No page code here, so the page and the bare test page run the same steps.
import { ESPLoader, Transport } from './vendor/esptool.js';

const CHIP = 'ESP32-S31';
const FLASH_SIZE = '16MB';
// The chip's USB port ignores the speed. One value for both rates means the port is never reopened.
const BAUD = 115200;
const DOWNLOAD_MS = 120_000;
// The library waits without a limit for the chip to take data. A block takes well under a second;
// the longest silence is its check of the whole image at the end.
const STALL_MS = 60_000;
const RESTART_MS = 5_000;
// The library itself tries for 2 s.
const CLOSE_MS = 3_000;

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

/** A failure with a `kind` the page has words for: 'busy', 'connect', 'device', 'file' or 'write'. */
export class FlashError extends Error {
  constructor(kind, cause) {
    super(`${kind}: ${cause?.message ?? cause}`, { cause });
    this.kind = kind;
  }
}

/** Downloads the image `{ file, size, sha256 }` and checks it, before anything touches the device. */
export async function fetchImage(want) {
  try {
    const answer = await fetch(want.file, { signal: AbortSignal.timeout(DOWNLOAD_MS) });
    if (!answer.ok) throw new Error(`HTTP ${answer.status} for ${want.file}`);
    const image = new Uint8Array(await answer.arrayBuffer());
    if (image.length !== want.size) throw new Error(`${image.length} bytes, not ${want.size}`);
    const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', image));
    const hex = Array.from(hash, (b) => b.toString(16).padStart(2, '0')).join('');
    if (hex !== want.sha256) throw new Error(`SHA-256 is ${hex}, not ${want.sha256}`);
    return image;
  } catch (cause) {
    throw new FlashError('file', cause);
  }
}

/**
 * Writes `image` to the device on `port` at 0x0 and restarts it.
 * `onWrite(share)` gets 0 to 1; its first call means that the flash may change from now on.
 * Gives whether the restart went through: the image is written and checked either way.
 */
export async function install(port, image, { onWrite = () => {}, log = () => {} } = {}) {
  const transport = new Transport(port);
  let kind = 'connect';
  // An unplugged cable or a chip that stopped answering: say so, not after the library's timeouts or never.
  let unplugged, stall, giveUp;
  const lost = new Promise((_, reject) => {
    giveUp = reject;
    unplugged = () => sending && reject(new Error('the device was disconnected'));
    port.addEventListener?.('disconnect', unplugged);
  });
  let sending = false;
  const alive = () => {
    clearTimeout(stall);
    stall = setTimeout(() => giveUp(new Error('the device stopped answering')), STALL_MS);
  };
  const run = async () => {
    const loader = new ESPLoader({
      transport,
      baudrate: BAUD,
      romBaudrate: BAUD,
      terminal: { clean() {}, write: log, writeLine: log },
    });
    await loader.main();
    // An unreadable size is a bad connection, not another device.
    const chip = loader.chip.CHIP_NAME, size = await loader.detectFlashSize();
    if (!size) throw new Error('the flash size is unreadable');
    kind = 'device';
    if (chip !== CHIP) throw new Error(`the chip is ${chip}, not ${CHIP}`);
    if (size !== FLASH_SIZE) throw new Error(`the flash is ${size}, not ${FLASH_SIZE}`);

    // From here the flash may have changed: the library's first command may already erase.
    kind = 'write';
    sending = true;
    alive();
    onWrite(0);
    await loader.writeFlash({
      fileArray: [{ data: image, address: 0 }],
      // The merged image holds its flash settings: write it as it is. writeFlash checks an MD5 after.
      flashMode: 'keep',
      flashFreq: 'keep',
      flashSize: 'keep',
      eraseAll: false,
      compress: true,
      reportProgress: (_file, sent, total) => {
        alive();
        onWrite(sent / total);
      },
    });
    // The image is written and checked: a failed or lost connection now is no failed install.
    sending = false;
    clearTimeout(stall);
    const restart = loader.after('hard_reset').then(() => true, (e) => log(`restart: ${e.message}`));
    return (await Promise.race([restart, sleep(RESTART_MS)])) === true;
  };
  try {
    return await Promise.race([run(), lost]);
  } catch (cause) {
    // Another program or tab has the port open.
    const busy = kind === 'connect' && ['NetworkError', 'InvalidStateError'].includes(cause?.name);
    throw new FlashError(busy ? 'busy' : kind, cause);
  } finally {
    clearTimeout(stall);
    port.removeEventListener?.('disconnect', unplugged);
    // Closing a port that is gone can hang.
    const close = transport.disconnect().catch((e) => log(`closing the port: ${e.message}`));
    await Promise.race([close, sleep(CLOSE_MS)]);
  }
}
