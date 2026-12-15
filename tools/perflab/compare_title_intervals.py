"""Compare exact title-present intervals without reading or changing game files."""
import argparse
from datetime import datetime, timezone
import json
from pathlib import Path
import re

MARKER = "title frame intervals v1"
RAW = re.compile(r"\bend_seq=(\d+)\s+end_unix_us=(\d+)\s+values_us=(\d+(?:,\d+)*)\s*$")
EPOCH = datetime(1970, 1, 1, tzinfo=timezone.utc)
FIELDS = ("mean_title_fps", "p95_ms", "p99_ms", "one_percent_low_fps",
          "worst_ms", "hitches_at_least_100ms_per_minute")


def timestamp(value):
    at = datetime.fromisoformat(value.replace("Z", "+00:00"))
    if at.tzinfo is None:
        raise ValueError("timestamp needs UTC Z or an explicit offset")
    span = at - EPOCH
    return (span.days * 86400 + span.seconds) * 1_000_000 + span.microseconds


def batches(lines):
    out, seq = [], 0
    for n, line in enumerate(lines, 1):
        if MARKER not in line:
            continue
        match = RAW.search(line)
        if not match:
            raise ValueError(f"malformed or truncated interval record on line {n}")
        next_seq, end = map(int, match.groups()[:2])
        values = tuple(map(int, match[3].split(",")))
        if next_seq != seq + len(values):
            raise ValueError(f"lost, duplicate, or restarted sample stream on line {n}")
        if max(values) >= 2**32 - 1:
            raise ValueError(f"invalid or saturated frame interval on line {n}")
        # The source truncates each Instant duration to microseconds.
        if out and not 0 <= end - out[-1][0] - sum(values) <= len(values):
            raise ValueError(f"interval clock discontinuity on line {n}")
        out.append((end, values))
        seq = next_seq
    if not out:
        raise ValueError("no raw title intervals; record with LARP_TRACE_TITLE_INTERVALS=1")
    return out


def metrics(values):
    n, total = len(values), sum(values)
    if n < 100 or total == 0:
        raise ValueError("at least 100 full title-frame intervals are required")
    ordered = sorted(values)
    tail = (n + 99) // 100
    one_low_us = sum(ordered[-tail:]) / tail
    hits = sum(dt >= 100_000 for dt in values)
    return {
        "title_intervals": n,
        "mean_title_fps": round(n * 1_000_000 / total, 4),
        "p95_ms": ordered[(n * 95 + 99) // 100 - 1] / 1000,
        "p99_ms": ordered[(n * 99 + 99) // 100 - 1] / 1000,
        "one_percent_low_fps": round(1_000_000 / one_low_us, 4),
        "slowest_one_percent_count": tail,
        "worst_ms": ordered[-1] / 1000,
        "hitches_at_least_100ms": hits,
        "hitches_at_least_100ms_per_minute": round(hits * 60_000_000 / total, 4),
        "covered_seconds": total / 1_000_000,
    }


def route(lines, start, stop):
    if stop <= start:
        raise ValueError("route end must be later than route start")
    chunks = batches(lines)
    if start < chunks[0][0] - sum(chunks[0][1]) or stop > chunks[-1][0]:
        raise ValueError("route not bracketed by the raw log; wait for a final record after the end mark")
    samples = []
    for end, ordered in chunks:
        if end < start or end - sum(ordered) > stop:
            continue
        for dt in reversed(ordered):
            before = end - dt
            if start <= before and end <= stop:
                samples.append(dt)
            end = before
    result = metrics(samples)
    coverage = sum(samples) / (stop - start)
    if coverage < 0.98:
        raise ValueError("less than 98% of the route is covered by whole frames; a route boundary may cross a long stall")
    result.update(requested_seconds=(stop - start) / 1_000_000, coverage_fraction=round(coverage, 6))
    return result


def diff(a, b, a_hash, b_hash):
    if a_hash != b_hash:
        raise ValueError("settings hashes differ")
    if abs(a["requested_seconds"] - b["requested_seconds"]) > 2:
        raise ValueError("marked route durations differ by more than 2 seconds")
    return {
        "control": a, "candidate": b, "settings_sha256": a_hash,
        "candidate_minus_control": {k: round(b[k] - a[k], 4) for k in FIELDS},
        "notes": [
            "Title-present intervals only, not generated/scan-out frames.",
            "P95/P99 use nearest rank on individual frames; 1% low is reciprocal of the mean slowest ceil(1%).",
            "Use the same warmed save, route, renderer, FSR and FG. Repeat both orders; one pair is provisional.",
        ],
    }


def hash_arg(value):
    if not re.fullmatch(r"[0-9A-Fa-f]{64}", value):
        raise argparse.ArgumentTypeError("expected 64 hexadecimal SHA-256 characters")
    return value.upper()


def from_log(path, start, stop):
    with Path(path).open(encoding="utf-8-sig", errors="replace") as f:
        return route(f, timestamp(start), timestamp(stop))


def main():
    p = argparse.ArgumentParser(description=__doc__)
    cmds = p.add_subparsers(dest="mode", required=True)
    one = cmds.add_parser("measure")
    one.add_argument("log", type=Path)
    one.add_argument("--from", dest="start", required=True)
    one.add_argument("--to", required=True)
    both = cmds.add_parser("compare")
    for v in ("a", "b"):
        both.add_argument(f"--{v}-log", type=Path, required=True)
        both.add_argument(f"--{v}-from", required=True)
        both.add_argument(f"--{v}-to", required=True)
        both.add_argument(f"--{v}-settings", type=hash_arg, required=True)
    args = p.parse_args()
    try:
        if args.mode == "measure":
            result = from_log(args.log, args.start, args.to)
        else:
            if args.a_settings != args.b_settings:
                raise ValueError("settings hashes differ")
            a = from_log(args.a_log, args.a_from, args.a_to)
            b = from_log(args.b_log, args.b_from, args.b_to)
            result = diff(a, b, args.a_settings, args.b_settings)
    except (OSError, ValueError) as e:
        p.error(str(e))
    print(json.dumps(result, indent=2, allow_nan=False))


if __name__ == "__main__":
    main()
