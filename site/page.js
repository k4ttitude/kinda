// The page works without this file: it shows the first page and the download steps.
const $ = (s) => document.querySelector(s);
const still = matchMedia('(prefers-reduced-motion: reduce)');

// The page-turn demo: real Kinda pages, swapped at the speed measured on the device (392 to 401 ms).
const TURN_MS = 400;
const PAGES = ['t1', 't2', 't3', 't4', 't5'];
const under = $('#under'), over = $('#over');
let page = 0, home = false;
for (const p of [...PAGES, 'home']) new Image().src = `img/${p}.webp`;

function show(name, says) {
  under.src = over.src;
  over.src = `img/${name}.webp`;
  over.alt = says;
  $('#demo-say').textContent = says;
  over.getAnimations().forEach((a) => a.cancel());
  // About one step per panel phase: a turn drives 24.
  if (!still.matches) over.animate([{ opacity: 0 }, { opacity: 1 }], { duration: TURN_MS, easing: 'steps(24)' });
  $('[data-key=prev]').setAttribute('aria-disabled', home || page === 0);
  $('[data-key=next]').setAttribute('aria-disabled', !home && page === PAGES.length - 1);
}
const showPage = () => show(PAGES[page], `Page ${page + 1} of chapter 1 of Pride and Prejudice`);
function press(key) {
  if (key === 'home') {
    if (home) return;
    home = true;
    return show('home', "Kinda's home screen");
  }
  if (home) {
    if (key === 'prev') return;
    home = false;
    return showPage();
  }
  const to = page + (key === 'next' ? 1 : -1);
  if (to < 0 || to >= PAGES.length) return;
  page = to;
  showPage();
}
$('.names').hidden = $('#demo-note').hidden = false;
document.querySelectorAll('.keys button').forEach((b) => (b.disabled = false));
$('[data-key=prev]').setAttribute('aria-disabled', true);
$('.keys').addEventListener('click', (e) => e.target.dataset.key && press(e.target.dataset.key));
// Kinda's own touch areas: the left third goes back, the right third goes on.
$('#demo .screen').addEventListener('click', (e) => {
  const box = e.currentTarget.getBoundingClientRect(), x = (e.clientX - box.left) / box.width;
  if (home || x > 2 / 3) press('next');
  else if (x < 1 / 3) press('prev');
});

// Page styles
$('#looks').addEventListener('change', (e) => {
  $('#look').src = `img/${e.target.value}.webp`;
  $('#look').alt = e.target.dataset.alt;
});

// Copy
if (navigator.clipboard) {
  $('#copy').hidden = false;
  $('#copy').addEventListener('click', async () => {
    try {
      await navigator.clipboard.writeText($('#cmd').textContent);
      $('#copy').textContent = 'Copied';
    } catch {
      $('#copy').textContent = "Couldn't copy, select the command instead";
    }
    setTimeout(() => ($('#copy').textContent = 'Copy the command'), 2000);
  });
}

// Installing. flash.js and the library load on the first try, not with the page.
const install = $('#install');
const connects = document.querySelectorAll('[data-connect]');
const PANEL = { busy: 'failed-busy', connect: 'failed-connect', device: 'failed-device', file: 'failed-file', write: 'failed-write' };
// The built-in USB port of this chip and of many other Espressif ones. flash.js checks the chip.
const USB = [{ usbVendorId: 0x303a, usbProductId: 0x1001 }];
let running = false;
// A write began and didn't finish. Kept for the tab, because one failure asks for a reload.
const PARTIAL = 'kinda-partial-write';
function setPartial(on) {
  try { on ? sessionStorage.setItem(PARTIAL, '1') : sessionStorage.removeItem(PARTIAL); } catch { /* storage is off: this page view still knows */ }
  document.querySelectorAll('[data-partial]').forEach((p) => (p.hidden = !on));
  document.querySelectorAll('[data-untouched]').forEach((p) => (p.hidden = on));
}
try { if (sessionStorage.getItem(PARTIAL)) setPartial(true); } catch { /* storage is off */ }

function setState(state) {
  install.dataset.state = state;
  const title = $(`[data-panel=${state}] h3`);
  $('#install-say').textContent = title.textContent;
  title.focus({ preventScroll: true });
}
function setProgress(share) {
  if (install.dataset.state !== 'writing') {
    setPartial(true);
    setState('writing');
  }
  const pct = `${Math.floor(share * 100)}%`;
  $('#bar').value = share * 100;
  $('#pct').textContent = $('#stopped').textContent = pct;
}
async function connect() {
  if (running) return;
  running = true;
  const from = install.dataset.state, lines = [];
  $('#tech').hidden = true;
  $('#bar').value = 0;
  $('#pct').textContent = $('#stopped').textContent = '0%';
  $('#step').textContent = 'Pick the device in the browser\'s list. It\'s called "USB JTAG/serial debug unit".';
  setState('connecting');
  try {
    // First, while the click still counts: the browser opens its list only right after one.
    const port = await navigator.serial.requestPort({ filters: USB });
    $('#step').textContent = 'Checking the firmware file.';
    const flash = await import('./flash.js').catch((e) => { throw Object.assign(e, { kind: 'file' }); });
    const { file, size, sha256 } = install.dataset;
    const image = await flash.fetchImage({ file, size: Number(size), sha256 });
    $('#step').textContent = 'Connecting to the device. This can take a few seconds.';
    const restarted = await flash.install(port, image, { onWrite: setProgress, log: (line) => lines.push(line) });
    setPartial(false);
    $('#restarted').textContent = restarted
      ? 'The device restarts and Kinda opens. The cable can come out.'
      : "The firmware is written and checked, but the device didn't restart. Turn it off and on to start Kinda.";
    setState('done');
  } catch (e) {
    // The list was closed without a pick.
    if (e.name === 'NotFoundError') setState(from === 'done' ? 'ready' : from);
    else {
      // Without a kind the browser refused the port, for example by a policy.
      setState(PANEL[e.kind] ?? 'failed-connect');
      $('#log').textContent = [...lines, String(e)].join('\n');
      $('#tech').hidden = false;
    }
  } finally {
    running = false;
  }
}
connects.forEach((b) => b.addEventListener('click', connect));
$('#reload').addEventListener('click', () => location.reload());
addEventListener('beforeunload', (e) => { if (install.dataset.state === 'writing') e.preventDefault(); });
if ('serial' in navigator) install.dataset.state = 'ready';
