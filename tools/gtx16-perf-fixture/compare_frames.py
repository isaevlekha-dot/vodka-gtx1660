"""Compare *raw per-frame* intervals from two like-for-like scene captures.

Rows must be frame intervals in ms with a header; no FPS averages, summaries,
generated frames, menus or mixed processes/swapchains. Select the proper
exported interval column explicitly when not frame_ms. Does not launch a game.
"""
import argparse
import csv
import math
import statistics as stats
import sys


def summary(values):
    if len(values) < 100:
        raise ValueError("need at least 100 raw frames per capture (prefer 60+ s)")
    if any(not math.isfinite(v) or v <= 0 for v in values):
        raise ValueError("frames must be finite positive time intervals in milliseconds")
    s = sorted(values)
    n = len(s)
    pct = lambda q: s[math.ceil(q * n / 100) - 1]
    slow = s[-math.ceil(n / 100):]
    return {"frames": n, "seconds": sum(s) / 1000, "p50_ms": pct(50),
            "p95_ms": pct(95), "p99_ms": pct(99), "mean_fps": 1000 / stats.fmean(s),
            "low1_fps": 1000 / stats.fmean(slow), "over33.33_pct": 100 * sum(v > 1000/30 for v in s) / n}


def load(path, column):
    with open(path, newline="", encoding="utf-8-sig") as f:
        rows = csv.DictReader(f)
        if column not in (rows.fieldnames or ()):
            raise ValueError(f"{path}: missing {column!r} column; pass --column with exact interval-in-ms header")
        values = []
        identities = {h: set() for h in (rows.fieldnames or []) if h.lower() in
                      {"processid", "application", "swapchainaddress", "process_id", "swapchain_address"}}
        for i, row in enumerate(rows, 2):
            for h, seen in identities.items():
                seen.add(row[h])
                if len(seen) > 1: raise ValueError(f"{path}: mixed {h} (export a single process and swapchain)")
            try:
                value = float(row[column])
            except (ValueError, TypeError) as exc:
                raise ValueError(f"{path}: invalid frame time on row {i}") from exc
            values.append(value)
    return summary(values)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline"); parser.add_argument("candidate")
    parser.add_argument("--column", default="frame_ms", help="exact column name for per-frame duration in ms")
    args = parser.parse_args()
    a, b = load(args.baseline, args.column), load(args.candidate, args.column)
    print("metric             baseline    candidate        delta")
    for key in a:
        print(f"{key:<16} {a[key]:11.2f}  {b[key]:11.2f}  {b[key]-a[key]:+11.2f}")
    print("low1_fps = 1000 / mean of the slowest ceil(1%) frame durations.")
    print("Different routes, settings or frame-generation modes invalidate a comparison.")


if __name__ == "__main__":
    try: main()
    except (OSError, ValueError) as error:
        print(str(error), file=sys.stderr); sys.exit(2)
