#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.10"
# dependencies = ["opencv-python-headless", "numpy"]
# ///
"""Photograph the Metalio's e-ink screen and crop it to a flat portrait image.

    screencap.py calibrate            # with a full-black frame on the panel
    screencap.py shot -o shot.png     # crop with the saved corners, print dark runs
    screencap.py shot --image photo.jpg --corners x,y x,y x,y x,y   # offline test

The crop uses four corner points saved once by `calibrate`, because a white
screen in a white bezel has no edge to find. Output is 684x1216 (portrait,
1 px per panel pixel); "dark runs" are the dark bands top to bottom as
fractions of the screen height.
"""

import argparse
import json
import shutil
import subprocess
import sys
from pathlib import Path

import cv2
import numpy as np

W, H = 684, 1216
CORNERS = Path(__file__).with_name("screencap-corners.json")

# Fixed camera settings so shots compare. Names are the usual UVC ones; a
# camera that lacks one just reports it and keeps going.
V4L2_LOCKS = [
    "focus_automatic_continuous=0",
    # Autofocus off sends the lens to the last stored value, not to where it was.
    # 90 is sharpest with the rack at its lowest notch; find it again after moving the camera.
    "focus_absolute=90",
    "auto_exposure=1",  # 1 = manual on UVC
    # For the device's own frontlight in a dark room. Above about 330 the picture gets no brighter.
    "exposure_time_absolute=240",
    "white_balance_automatic=0",
]


def lock_camera(device: str) -> None:
    if not shutil.which("v4l2-ctl"):
        print("v4l2-ctl not found; camera settings not locked", file=sys.stderr)
        return
    for ctrl in V4L2_LOCKS:
        r = subprocess.run(["v4l2-ctl", "-d", device, "-c", ctrl], capture_output=True, text=True)
        if r.returncode:
            print(f"could not set {ctrl}: {r.stderr.strip()}", file=sys.stderr)


def grab(device: str) -> np.ndarray:
    lock_camera(device)
    cap = cv2.VideoCapture(device, cv2.CAP_V4L2)
    # The OBSBOT Meet SE offers 1920×1080 only as MJPG; YUYV tops out at 640×480.
    cap.set(cv2.CAP_PROP_FOURCC, cv2.VideoWriter_fourcc(*"MJPG"))
    cap.set(cv2.CAP_PROP_FRAME_WIDTH, 1920)
    cap.set(cv2.CAP_PROP_FRAME_HEIGHT, 1080)
    # Up to 7 frames came black after the start, and the lens needs time to move: wait about 1 s.
    for _ in range(30):
        ok, frame = cap.read()
    cap.release()
    if not ok:
        sys.exit(f"no frame from {device}")
    # In the rack the device lies on its side, its top at the right of the frame.
    return cv2.rotate(frame, cv2.ROTATE_90_COUNTERCLOCKWISE)


def order(pts: np.ndarray) -> np.ndarray:
    """Top-left, top-right, bottom-right, bottom-left."""
    s, d = pts.sum(1), np.diff(pts, axis=1).ravel()
    return np.float32([pts[s.argmin()], pts[d.argmin()], pts[s.argmax()], pts[d.argmax()]])


def find_screen(img: np.ndarray) -> np.ndarray:
    """The largest dark quadrilateral: the panel showing a full-black frame."""
    gray = cv2.GaussianBlur(cv2.cvtColor(img, cv2.COLOR_BGR2GRAY), (7, 7), 0)
    _, mask = cv2.threshold(gray, 0, 255, cv2.THRESH_BINARY_INV + cv2.THRESH_OTSU)
    contours, _ = cv2.findContours(mask, cv2.RETR_EXTERNAL, cv2.CHAIN_APPROX_SIMPLE)
    big = max(contours, key=cv2.contourArea)
    quad = cv2.approxPolyDP(big, 0.02 * cv2.arcLength(big, True), True)
    if len(quad) != 4:
        sys.exit(f"screen outline has {len(quad)} corners, not 4; check the black frame and glare")
    return order(quad.reshape(4, 2).astype(np.float32))


def warp(img: np.ndarray, corners: np.ndarray) -> np.ndarray:
    dst = np.float32([[0, 0], [W - 1, 0], [W - 1, H - 1], [0, H - 1]])
    return cv2.warpPerspective(img, cv2.getPerspectiveTransform(corners, dst), (W, H))


def dark_runs(flat: np.ndarray, min_len: int = 8) -> list[tuple[float, float]]:
    """Dark bands along the height, as (start, end) fractions."""
    gray = cv2.cvtColor(flat, cv2.COLOR_BGR2GRAY).astype(np.float32)
    rows = gray[:, W // 10 : -W // 10].mean(1)  # skip edge shading
    lo, hi = np.percentile(rows, 2), np.percentile(rows, 98)
    if hi - lo < 25:
        return []  # one flat tone, no bands
    dark = rows < (lo + hi) / 2
    runs, start = [], None
    for y, d in enumerate(np.append(dark, False)):
        if d and start is None:
            start = y
        elif not d and start is not None:
            if y - start >= min_len:
                runs.append((start / H, y / H))
            start = None
    return runs


def load_image(args) -> np.ndarray:
    if args.image:
        img = cv2.imread(args.image)
        if img is None:
            sys.exit(f"cannot read {args.image}")
        return img
    return grab(args.device)


def parse_corners(items: list[str]) -> np.ndarray:
    return order(np.float32([[float(v) for v in p.split(",")] for p in items]))


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("cmd", choices=["calibrate", "shot"])
    ap.add_argument("-d", "--device", default="/dev/video0")
    ap.add_argument("--image", help="use a photo instead of the camera")
    ap.add_argument("--corners", nargs=4, metavar="X,Y", help="screen corners instead of the saved ones")
    ap.add_argument("-o", "--out", default="shot.png")
    ap.add_argument("--raw", help="also save the uncropped frame here")
    args = ap.parse_args()

    img = load_image(args)
    if args.raw:
        cv2.imwrite(args.raw, img)

    if args.cmd == "calibrate":
        corners = parse_corners(args.corners) if args.corners else find_screen(img)
        CORNERS.write_text(json.dumps(corners.tolist()))
        cv2.imwrite(args.out, warp(img, corners))
        print(f"corners {corners.round().astype(int).tolist()} saved to {CORNERS}; check {args.out}")
        return

    if args.corners:
        corners = parse_corners(args.corners)
    elif CORNERS.exists():
        corners = np.float32(json.loads(CORNERS.read_text()))
    else:
        sys.exit("no corners; run `calibrate` with a full-black frame on the panel")
    flat = warp(img, corners)
    cv2.imwrite(args.out, flat)
    runs = dark_runs(flat)
    print(f"saved {args.out}")
    print("dark runs:", ", ".join(f"{a:.3f}-{b:.3f}" for a, b in runs) or "none")


if __name__ == "__main__":
    main()
