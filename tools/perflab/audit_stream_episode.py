"""Offline alignment of texture policy, DXGI telemetry and long frames.

Uses a normal PerfLab text log. Does not start the game, read game assets,
write settings, or infer that a log event is an observed camera cut.
"""
import argparse
import json
import re
import statistics
from datetime import timedelta
from pathlib import Path

from summarize_hitches import TIMESTAMP, timestamp, VALUE

MANUAL = re.compile(r"card memory: streamed textures (\d+) levels below the title's choice")
POOL = re.compile(r"(?:pools=|,\s)(Geometry|Streamed|Textures|Copies|FrameGen) (\d+)")
BAND_DROP = ((0,0,0,0), (1,1,0,0), (1,1,1,0), (2,2,1,1), (2,2,2,2))
CARD_FIELDS = (
    "card_mb","budget_mb","target_mb","min_headroom_mb","over_target_samples",
    "at_budget_samples","window_refused","refused","level","pc_ram_free_mb",
    "pc_commit_free_mb","moved_mb","no_room","dropped","budget_samples"
)
STEPS = (
    "dt_ms","draws","making","thin_wait_ms","prep_ms","pre_prep_ms",
    "dlssfg_ms","pso_wait_ms","gpu_wait_ms"
)


def bands(manual, level):
    """Same saturating band model as cardmem::band_drop + hooks::stream_band."""
    if manual is None or level is None:
        return None
    return [max(0, i-max(manual, n)) for i,n in enumerate(BAND_DROP[level])]


def parse(log, start=None, end=None):
    def inside(t):
        return (start is None or t >= start) and (end is None or t <= end)

    manual, level = None, 0
    manuals, events, windows, hitches = [], [], [], []
    for line in log:
        match = TIMESTAMP.match(line)
        if not match:
            continue
        at = timestamp(match[1])
        if end is not None and at>end:
            continue
        if m:=MANUAL.search(line):
            manual=min(2, int(m[1]))
            manuals.append({"utc":at.isoformat(),"manual_drop":manual})
            continue
        if "streaming pressure: far streamed textures" not in line and "card memory summary" not in line and "hitch: frame interval exceeded threshold" not in line:
            continue
        vals={k:float(v) for k,v in VALUE.findall(line)}
        if "streaming pressure: far streamed textures" in line:
            if "level" not in vals:
                continue
            prev=bands(manual,level)
            level=int(vals["level"])
            if not 0<=level<=4:
                level=None
                continue
            now=bands(manual,level)
            if inside(at):
                events.append((at, {
                    "utc":at.isoformat(),
                    "adaptive_level":level,
                    "manual_drop":manual,
                    "bands_before_0_far_to_3_near":prev,
                    "bands_after_0_far_to_3_near":now,
                    "effective_bands_changed":prev!=now if prev is not None and now is not None else None,
                    "title_pool_mb":vals.get("pool_mb"),
                    "title_pool_budget_mb":vals.get("budget_mb"),
                    "allocator_refusals_sampled":vals.get("refused"),
                    "over_card_target":"card_over=true" in line,
                    "over_dxgi_budget":"card_over_budget=true" in line,
                }))
        elif not inside(at):
            continue
        elif "card memory summary" in line:
            row={k:vals[k] for k in CARD_FIELDS if k in vals}
            row["pools_mb"]={k:int(v) for k,v in POOL.findall(line)}
            windows.append((at,row))
        elif vals.get("dt_ms",0)>=100 and vals.get("draws",0)>=1000:
            hitches.append((at,{k:vals.get(k) for k in STEPS}))
    for at, row in events:
        before=[(t,v) for t,v in windows if t<=at]
        after=[(t,v) for t,v in windows if t>at]
        row["adjacent_card_summary_end_times"]=[{
            "utc":t.isoformat(),"offset_s":round((t-at).total_seconds(),2),
            "dxgi_budget_mb":v.get("budget_mb"),"card_used_mb":v.get("card_mb"),
            "over_budget_samples":v.get("at_budget_samples"),"all_samples":v.get("budget_samples"),
        } for t,v in before[-1:]+after[:1]]
        nearby=[(t,v) for t,v in hitches if abs((t-at).total_seconds())<=2.0]
        row["world_hitches_within_2_seconds"]=len(nearby)
    expensive=sorted(hitches,key=lambda row:-row[1]["dt_ms"])[:10]
    slices=[
        {"window_end_utc":at.isoformat(),**row}
        for at,row in windows
        if row.get("over_target_samples",0)>0 or row.get("window_refused",0)>0
    ]
    return {
        "manual_texture_drop_log":manuals,
        "observed_pressure_changes": [e for _,e in events],
        "card_summary_windows_under_pressure":slices,
        "world_hitches_ge_100ms":len(hitches),
        "longest_world_hitches":[{"utc":t.isoformat(),**row} for t,row in expensive],
        "notes":[
            "These are software timings, not a visual marker or evidence of a missing mesh.",
            "Band numbers are the modeled integer selector output (0 coarsest), not resident texture availability.",
            "Adaptive level can still affect compaction or other policy even if the band selector output stays the same.",
            "The budget on a pressure-change line is the title pool, not the DXGI video-memory budget.",
            "DXGI summary timestamps close windows; the budget at a nearby transition is not sampled exactly by that summary.",
            "Frame timing components can overlap. A wall-time spike with low measured components does not identify an operating system cause.",
        ],
    }


def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument("log",type=Path)
    ap.add_argument("--from-utc",type=timestamp)
    ap.add_argument("--to-utc",type=timestamp)
    a=ap.parse_args()
    if a.from_utc and a.to_utc and a.from_utc>=a.to_utc:
        ap.error("start must precede end")
    with a.log.open(encoding="utf-8-sig",errors="replace") as f:
        print(json.dumps(parse(f,a.from_utc,a.to_utc),indent=2))


if __name__=="__main__":
    main()
