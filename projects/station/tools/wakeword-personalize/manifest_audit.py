import argparse
import copy
import json
import sys
from datetime import datetime
from pathlib import Path

EXPECTED_SECONDS = {"hit": 4.0, "near": 4.0, "miss": 30.0}
SILENCE_DBFS = -70.0
DROPOUT_SECONDS = 0.5
CLIP_SHARE = 0.05
CLIP_NOTE_SHARE = 0.001
OVERLAP_SECONDS = 4.0
CHUNK_SECONDS = 3.0
HOP_SECONDS = 1.5
POSITIVE_WINDOW_LEAD = 0.18
POSITIVE_SPAN = 0.8
STATION_POSITIVE_VARIANTS = 8
ORIGIN_RANK = {"confirmed_false": 0, "near_miss": 1}


def audio_problems(pcm, rate, kind=None):
    import numpy as np
    pcm = np.asarray(pcm)
    problems = []
    seconds = len(pcm) / rate
    expected = EXPECTED_SECONDS.get(kind)
    if expected and seconds < expected * 0.9:
        problems.append(f"truncated: {seconds:.2f} s of {expected:.1f} s")
    if len(pcm) == 0:
        return problems + ["empty"]
    level = 20 * np.log10(max(float(np.sqrt(np.mean(pcm.astype(np.float64) ** 2))), 1e-9) / 32768)
    if level < SILENCE_DBFS:
        problems.append(f"silence: {level:.1f} dBFS")
    longest = longest_zero_run(pcm)
    if longest / rate > DROPOUT_SECONDS:
        problems.append(f"dropout: {longest / rate:.2f} s of digital zeros")
    clipped = float(np.mean(np.abs(pcm.astype(np.int32)) >= 32767))
    if clipped > CLIP_SHARE:
        problems.append(f"clipped: {clipped:.2%} samples")
    return problems


def clipping_share(pcm):
    import numpy as np
    return float(np.mean(np.abs(np.asarray(pcm).astype(np.int32)) >= 32767)) if len(pcm) else 0.


def longest_zero_run(pcm):
    import numpy as np
    zero = np.concatenate([[0], (np.asarray(pcm) == 0).astype(np.int8), [0]])
    edges = np.flatnonzero(np.diff(zero))
    return int((edges[1::2] - edges[::2]).max()) if len(edges) else 0


def overlapping(records):
    timed = sorted((datetime.strptime(r["id"][:16], "%Y%m%dT%H%M%SZ"), ORIGIN_RANK.get(r.get("station_origin"), 2), r["id"])
                   for r in records)
    dropped = {}
    for (moment, _, identity), (later, _, other) in zip(timed, timed[1:]):
        if (later - moment).total_seconds() < OVERLAP_SECONDS and identity not in dropped:
            loser = max((identity, other), key=lambda i: (ORIGIN_RANK.get(next(r for r in records if r["id"] == i).get("station_origin"), 2), i))
            keeper = identity if loser == other else other
            dropped[loser] = keeper
    return dropped


def outside(start, end, intervals):
    return all(end <= a or start >= b for a, b in intervals)


def read_pcm(path):
    import numpy as np
    import wave
    with wave.open(str(path)) as handle:
        return np.frombuffer(handle.readframes(handle.getnframes()), dtype="<i2"), handle.getframerate()


def station_positive(event, split, sha256, seconds, variants=STATION_POSITIVE_VARIANTS):
    end = event["pre_ms"] / 1000 - POSITIVE_WINDOW_LEAD
    return {"id": event["id"], "source_split": split, "block": "station-positive", "sha256": sha256,
            "seconds": seconds, "interrupted": False, "augment_variants": variants,
            "targets": [{"start": round(end - POSITIVE_SPAN, 3), "end": round(end, 3), "partition": split,
                         "speech_style": "station"}],
            "station_kind": "hit", "station_label": None, "station_outcome": event.get("outcome"),
            "station_positive": True, "station_asr": event["asr"], "model_sha256": event.get("model_sha256")}


def main(argv=None):
    parser = argparse.ArgumentParser(description="Exclude invalid negatives and station events; add GigaAM-confirmed station positives")
    parser.add_argument("--personal-manifest", required=True, type=Path)
    parser.add_argument("--station-manifest", required=True, type=Path)
    parser.add_argument("--recordings", required=True, type=Path)
    parser.add_argument("--station-asr", required=True, type=Path, help="asr_screen.py JSONL over station event WAVs")
    parser.add_argument("--station-positives", type=Path, help="JSON list of GigaAM-confirmed hits")
    parser.add_argument("--station-positive-variants", type=int, default=STATION_POSITIVE_VARIANTS)
    parser.add_argument("--positive-recordings", type=Path, help="Where station positive WAVs are copied")
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args(argv)
    import hashlib
    import shutil
    import numpy as np
    sys.path.insert(0, str(Path(__file__).parent))
    import asr_screen

    asr = {Path(row["file"]).stem: row for row in map(json.loads, args.station_asr.read_text().splitlines())}
    station = json.loads(args.station_manifest.read_text())
    personal = json.loads(args.personal_manifest.read_text())
    excluded, kept, seen, notes = [], [], {}, []
    for record in station["records"]:
        reasons = []
        if record.get("review_only"):
            kept.append(record)
            continue
        pcm, rate = read_pcm(args.recordings / (record["id"] + ".wav"))
        reasons += audio_problems(pcm, rate, record.get("station_kind"))
        share = clipping_share(pcm)
        if CLIP_NOTE_SHARE < share <= CLIP_SHARE:
            notes.append({"id": record["id"], "note": f"clipped {share:.2%} samples, kept"})
        row = asr.get(record["id"])
        if row and row.get("wake"):
            reasons.append(f"wake word audible: GigaAM «{row['text']}»")
        if record["sha256"] in seen:
            reasons.append("duplicate audio of " + seen[record["sha256"]])
        seen.setdefault(record["sha256"], record["id"])
        if reasons:
            excluded.append({"id": record["id"], "origin": record.get("station_origin"), "split": record["source_split"],
                             "reasons": reasons})
        else:
            kept.append(record)
    for loser, keeper in overlapping([r for r in kept if not r.get("review_only")]).items():
        record = next(r for r in kept if r["id"] == loser)
        kept.remove(record)
        excluded.append({"id": loser, "origin": record.get("station_origin"), "split": record["source_split"],
                         "reasons": [f"overlaps {keeper} within {OVERLAP_SECONDS:.0f} s"]})
    positives = []
    if args.station_positives:
        args.positive_recordings.mkdir(parents=True, exist_ok=True)
        for event in json.loads(args.station_positives.read_text()):
            pcm, rate = read_pcm(event["wav"])
            problems = audio_problems(pcm, rate, "hit")
            if problems:
                excluded.append({"id": event["id"], "origin": "station_positive", "split": event["split"],
                                 "reasons": problems})
                continue
            target = args.positive_recordings / (event["id"] + ".wav")
            shutil.copy2(event["wav"], target)
            digest = hashlib.sha256(target.read_bytes()).hexdigest()
            positives.append(station_positive({**event, "asr": event["text"]}, event["split"], digest,
                                              round(len(pcm) / rate, 3), args.station_positive_variants))
    asr_screen._init(4)
    personal_out = copy.deepcopy(personal)
    personal_changes = []
    for record in personal_out["records"]:
        if record["block"] != "background":
            continue
        pcm, rate = read_pcm(args.recordings / (record["id"] + ".wav"))
        problems = audio_problems(pcm, rate)
        blocked = [tuple(x) for x in record.get("exclude_intervals", [])] + [tuple(x) for x in record.get("review_regions", [])]
        added = []
        seconds = len(pcm) / rate
        start = 0.0
        while start < seconds:
            end = min(seconds, start + CHUNK_SECONDS)
            chunk = pcm[int(start * rate):int(end * rate)].astype("float32") / 32767
            padded = np.concatenate([np.zeros(rate, np.float32), chunk, np.zeros(rate, np.float32)])
            text = asr_screen._MODEL.recognize(padded, language="ru")
            if asr_screen.has_wake_word(text) and outside(start, end, blocked + added):
                added.append((round(max(0, start - 0.5), 3), round(min(seconds, end + 0.5), 3)))
                personal_changes.append({"id": record["id"], "interval": added[-1], "text": text})
            start += HOP_SECONDS
        if added:
            record["exclude_intervals"] = [list(x) for x in record.get("exclude_intervals", [])] + [list(x) for x in added]
        if problems:
            personal_changes.append({"id": record["id"], "problems": problems, "action": "reported"})
    station_out = dict(station, records=kept + positives,
                       audit={"excluded": len(excluded), "station_positives": len(positives)})
    args.output.mkdir(parents=True, exist_ok=True)
    (args.output / "station-manifest.json").write_text(json.dumps(station_out, ensure_ascii=False, indent=1))
    (args.output / "manifest.json").write_text(json.dumps(personal_out, ensure_ascii=False, indent=1))
    report = {"station_excluded": excluded, "station_notes": notes, "station_positives": [p["id"] for p in positives],
              "personal_changes": personal_changes,
              "counts": {"station_in": len(station["records"]), "station_kept": len(kept),
                         "station_excluded": len(excluded), "station_positives": len(positives)}}
    (args.output / "audit-report.json").write_text(json.dumps(report, ensure_ascii=False, indent=1))
    print("AUDIT", json.dumps(report["counts"]), flush=True)


if __name__ == "__main__":
    sys.exit(main())
