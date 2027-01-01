#!/usr/bin/env python3
"""How deep the firmware's stacks go, from the built ELF. No device needed.

The main stack gets what the statics leave of the SRAM, and running over it
restarts Kinda. Build with stack sizes in the ELF, then run this:

    cd fw
    env RUSTC_BOOTSTRAP=1 CARGO_TARGET_RISCV32IMAFC_UNKNOWN_NONE_ELF_RUSTFLAGS="-Z emit-stack-sizes" \
        CARGO_TARGET_DIR=$HOME/.cache/cargo-targets/stack cargo build --release
    python3 ../tools/stack_use.py ~/.cache/cargo-targets/stack/riscv32imafc-unknown-none-elf/release/kinda-fw

It adds up the frames along every chain of direct calls, and of those in
POINTERS. Other calls through a pointer (`dyn`, the executor's tasks,
interrupts) aren't followed, and
recursion counts once, so the true depth may be larger. Exits with 1 if the
deepest chain leaves less than MARGIN of the main stack. Needs LLVM's tools.
"""

import collections
import re
import subprocess
import sys

# For interrupts, and what the analysis can't see.
MARGIN = 8 * 1024

# Calls that can't happen, as parts of (caller, callee).
IMPOSSIBLE = [
    # `cover::decode_png` decoded the headers, so this returns at once. Only
    # an animated PNG reads on here, and only one with a colour profile after
    # its first frame, where none may be, goes deep: 57.2 KB in all, which
    # fits too (2027-01-01).
    ("PngDecoder<", "::decode_into_inner", "::decode_headers"),
]

# Calls through a pointer, as parts of (caller, callee): a secure connection is
# full of them. Each caller may reach each callee here, which is more than it
# does, never less.
POINTERS = [
    ("rustls::conn::ConnectionCore<", "as rustls::common_state::State<"),
    ("as rustls::common_state::State<", "as rustls::verify::ServerCertVerifier>::verify"),
    ("as rustls::common_state::State<", "as rustls::crypto::ActiveKeyExchange>::"),
    ("as rustls::common_state::State<", "as rustls::crypto::SupportedKxGroup>::"),
    ("rustls::client::hs::", "as rustls::crypto::SupportedKxGroup>::"),
    ("as rustls::verify::ServerCertVerifier>::verify", "as rustls_pki_types::SignatureVerificationAlgorithm>::verify_signature"),
    ("webpki::", "as rustls_pki_types::SignatureVerificationAlgorithm>::verify_signature"),
]


def run(*command, text=None):
    return subprocess.run(command, input=text, capture_output=True, text=True, check=True).stdout


def read(elf):
    """Each function's frame, and the functions it calls."""
    frames = {}
    for name, size in re.findall(r"Functions: \[(.*?)\]\n\s*Size: (0x[0-9A-Fa-f]+)", run("llvm-readobj", "--stack-sizes", elf)):
        frames[name] = int(size, 16)
    calls, current = collections.defaultdict(set), None
    for line in run("llvm-objdump", "-d", "--no-show-raw-insn", elf).splitlines():
        if start := re.match(r"^[0-9a-f]+ <(.*)>:$", line):
            current = start[1]
        elif call := re.search(r"\t(?:j|jal|jalr)\t.*<([^<>+]*)>\s*$", line):
            if call[1] != current:
                calls[current].add(call[1])
        # Assembly and the radio's libraries have no sizes: read their own.
        elif current not in frames and (own := re.search(r"\taddi\tsp, sp, -(0x[0-9a-f]+|\d+)", line)):
            frames[current] = int(own[1], 0)
    return frames, calls


def prune(calls, names):
    for caller, callees in calls.items():
        for part, end, callee in IMPOSSIBLE:
            if part in names[caller] and end in names[caller]:
                callees -= {c for c in callees if callee in names[c]}


def add_pointers(calls, names):
    """The calls in `POINTERS`. Fails if one names nothing, as after an update."""
    for part, callee in POINTERS:
        callers, callees = ([n for n, full in names.items() if p in full] for p in (part, callee))
        if not callers or not callees:
            sys.exit(f"no such call any more, see POINTERS: {part} to {callee}")
        for caller in callers:
            calls[caller] |= set(callees) - {caller}


def deepest(frames, calls):
    """The deepest chain from each function, as (bytes, next function)."""
    depth, active = {}, set()

    def visit(name):
        if name in depth:
            return depth[name][0]
        if name in active:
            return 0
        active.add(name)
        below, callee = max(((visit(c), c) for c in calls.get(name, ())), default=(0, None))
        active.discard(name)
        depth[name] = (frames.get(name, 0) + below, callee)
        return depth[name][0]

    for name in set(frames) | set(calls):
        visit(name)
    return depth


def main():
    sys.setrecursionlimit(50_000)
    elf = sys.argv[1]
    frames, calls = read(elf)
    if len(frames) < 100:
        sys.exit("no stack sizes in this ELF: build it as the top of this file says")
    everything = sorted(set(frames) | set(calls) | set().union(*calls.values()))
    names = dict(zip(everything, run("llvm-cxxfilt", text="\n".join(everything)).split("\n")))
    prune(calls, names)
    add_pointers(calls, names)
    depth = deepest(frames, calls)
    stack = int(re.search(r"^\.stack\s+(\d+)", run("llvm-size", "-A", elf), re.M)[1])
    wanted = sys.argv[2:] or [max(depth, key=lambda n: depth[n][0])]
    for want in wanted:
        name = max((n for n in depth if want in names[n] or want == n), key=lambda n: depth[n][0], default=None)
        if name is None:
            print(f"no function named {want}")
            continue
        print(f"{depth[name][0]} bytes:")
        shown = set()
        # A recursive call leads back into the chain.
        while name and name not in shown:
            shown.add(name)
            if frames.get(name, 0) >= 256:
                print(f"  {frames[name]:6}  {names[name][:110]}")
            name = depth[name][1]
    most = max(d for d, _ in depth.values())
    print(f"deepest chain {most}, main stack {stack}, left {stack - most}")
    sys.exit(stack - most < MARGIN)


if __name__ == "__main__":
    main()
