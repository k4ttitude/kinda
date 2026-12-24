#!/usr/bin/env python3
"""Drives Kinda over USB, and reads its log. For firmware built with the
`remote` feature (see "Test on the device" in the README).

    tools/remote.py tap 342 600          one command, prints the answer
    tools/remote.py key next + key next  several, one after another
    tools/remote.py --log 10 key next    then prints the log for 10 s
    tools/remote.py --log 0              only the log, until Ctrl-C
    tools/remote.py help                 every command

Uses only Python's standard library. Works on Linux and macOS.
"""

import argparse
import glob
import os
import random
import re
import select
import sys
import termios
import time

ANSI = re.compile(r"\x1b\[[0-9;]*m")
# The log's level comes first: "INFO - text".
LEVEL = re.compile(r"^(?:TRACE|DEBUG|INFO|WARN|ERROR) - ")


class Error(Exception):
    """The device didn't do what was asked. The text says why."""


def find_port():
    """The serial port of an ESP32 that runs (USB Serial/JTAG, 303a:1001)."""
    ports = []
    for tty in glob.glob("/sys/class/tty/ttyACM*"):
        usb = os.path.join(os.path.realpath(os.path.join(tty, "device")), "..")
        try:
            ids = []
            for name in ("idVendor", "idProduct"):
                with open(os.path.join(usb, name)) as file:
                    ids.append(file.read().strip())
        except OSError:
            continue
        if ids == ["303a", "1001"]:
            ports.append("/dev/" + os.path.basename(tty))
    ports += glob.glob("/dev/cu.usbmodem*")
    if len(ports) != 1:
        raise Error(f"found {len(ports)} devices {ports or ''}: plug one in, or name it with --port")
    return ports[0]


class Device:
    """The device's serial port. It comes back by itself after a restart."""

    def __init__(self, port=None):
        self.port = port or find_port()
        self.fd = None
        self.buffer = b""
        # The number of the last command, from another start each time: answers
        # to an earlier run of this tool may still come. Fits 32 bits.
        self.number = random.randrange(1_000_000_000)
        # The build that runs, from the last restart.
        self.build = None
        self._open(5)

    def _open(self, timeout):
        end = time.monotonic() + timeout
        while True:
            fd = None
            try:
                fd = os.open(self.port, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
                mode = termios.tcgetattr(fd)
                mode[0] = mode[1] = mode[3] = 0  # raw: no echo, no translation
                # Without HUPCL, closing the port doesn't reset the device.
                mode[2] = (mode[2] | termios.CLOCAL | termios.CREAD | termios.CS8) & ~termios.HUPCL
                termios.tcsetattr(fd, termios.TCSANOW, mode)
                break
            # The port can go again right after it came. `termios.error` is
            # no `OSError`.
            except (OSError, termios.error) as e:
                if fd is not None:
                    os.close(fd)
                if time.monotonic() > end:
                    raise Error(f"can't open {self.port}: {e.args[-1]}") from e
                time.sleep(0.1)
        self.fd, self.buffer = fd, b""

    def close(self):
        if self.fd is not None:
            # Closing waits up to 30 s for bytes that nobody takes, as when
            # the firmware has no remote control.
            try:
                termios.tcflush(self.fd, termios.TCOFLUSH)
            except termios.error:
                pass  # the port is gone, and they with it
            os.close(self.fd)
            self.fd = None

    def lines(self, timeout):
        """Yields log lines as (seconds since 1970, text) for `timeout` s."""
        end = time.monotonic() + timeout
        while True:
            while b"\n" in self.buffer:
                line, self.buffer = self.buffer.split(b"\n", 1)
                yield time.time(), LEVEL.sub("", ANSI.sub("", line.decode("utf-8", "replace")).strip())
            left = end - time.monotonic()
            if left <= 0:
                return
            try:
                if select.select([self.fd], [], [], min(left, 0.5))[0]:
                    data = os.read(self.fd, 4096)
                    if not data:
                        raise OSError("closed")
                    self.buffer += data
                elif not os.path.exists(self.port):
                    raise OSError("gone")
            except OSError:
                # Restarting, or a USB drive took the port.
                self.close()
                self._open(max(end - time.monotonic(), 0.1))

    def wait(self, pattern, timeout, what=None, seen=None):
        """The match of the first line that has `pattern`. Lines up to it go
        to the list `seen`."""
        pattern = re.compile(pattern)
        for _, text in self.lines(timeout):
            if seen is not None:
                seen.append(text)
            if match := pattern.search(text):
                return match
        raise Error(f"no {what or pattern.pattern!r} within {timeout} s")

    def send(self, command, timeout=15, seen=None):
        """Sends one command and returns its answer. The answer repeats the
        command's number, so a late one to an earlier command doesn't count.
        Only a line that Kinda couldn't read gets an error without one."""
        if self.fd is None:
            self._open(5)
        self.number += 1
        data = f"#{self.number} {command}\n".encode()
        try:
            while data:
                if not select.select([], [self.fd], [], 5)[1]:
                    raise Error("the device takes no input: is the firmware built with the remote feature?")
                data = data[os.write(self.fd, data):]
        except OSError as e:
            self.close()
            raise Error(f"{command!r} wasn't sent, the port is gone: {e.strerror}") from e
        match = self.wait(rf"^remote: (?:#{self.number} (ok|error)|(error))\b ?(.*)", timeout, f"answer to {command!r}: firmware without the remote feature, or a USB drive is open", seen)
        if match[1] != "ok":
            raise Error(f"{command!r}: {match[3]}")
        return match[3]

    def hello(self):
        """Makes sure Kinda answers. While nobody reads the port, its log
        backs up, and the first line after that can get lost."""
        for attempt in range(3):
            try:
                self.send("status", timeout=3)
                break
            except Error:
                if attempt == 2:
                    raise

    def restart_into(self, sandbox):
        """Restarts with the test copies of Kinda's files, or without."""
        self.send(f"sandbox {'on' if sandbox else 'off'}")
        ready = self.wait(r"^remote: ready, test build (.+?); state files: ([^;]+);", 20, "restart")
        self.build = ready[1]
        if (ready[2] == "test copies") != sandbox:
            raise Error(f"restarted with {ready[2]}")
        # Both ways start with deleting the test folder.
        seen = []
        self.wait(r"^Home: .* drawn in", 20, "Home", seen)
        if not any(line.startswith("remote: /.kinda-test is gone") for line in seen):
            why = next((line for line in seen if line.startswith("remote: deleting ")), "no card?")
            raise Error(f"the old test files in /.kinda-test weren't deleted: {why}")
        self.wait(r" update of gate rows ", 10, "panel update")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--port", help="the serial port, if it isn't found")
    parser.add_argument("--log", type=float, metavar="S", help="print the log for S seconds after the commands; 0: until Ctrl-C")
    parser.add_argument("command", nargs="*", help="a command; + goes between several")
    args = parser.parse_args()
    commands = [c.strip() for c in " ".join(args.command).split(" + ") if c.strip()]
    if not commands and args.log is None:
        parser.error("nothing to do: give a command, or --log")
    device = Device(args.port)
    try:
        if commands:
            device.hello()
        for command in commands:
            seen = []
            answer = device.send(command, seen=seen)
            # `help` answers with a line per command before its "ok".
            print("\n".join(line.removeprefix("remote: ") for line in seen[:-1] if command == "help" and line.startswith("remote: ")) or f"{command}: ok {answer}".rstrip())
        if args.log is not None:
            for at, text in device.lines(args.log or 10**9):
                print(f"{time.strftime('%H:%M:%S', time.localtime(at))}.{int(at * 1000) % 1000:03} {text}", flush=True)
    finally:
        device.close()


if __name__ == "__main__":
    try:
        main()
    except Error as e:
        sys.exit(f"remote.py: {e}")
    except KeyboardInterrupt:
        pass
