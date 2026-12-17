import argparse
import json
import math
import sys
from pathlib import Path

TRANSCRIPT = "rikardo"
VOWELS = {"i": 1, "a": 3, "o": 6}
FRAME_SECONDS = 0.02


def vowel_segments(starts, end_frame):
    bounds = list(starts) + [end_frame]
    return {vowel: (bounds[index], max(bounds[index] + 1, bounds[index + 1])) for vowel, index in VOWELS.items()}


def stress_scores(segments, energy):
    scores = {}
    for vowel, (start, end) in segments.items():
        frames = energy[start:end] or [1e-9]
        loudness = 10 * math.log10(max(sum(frames) / len(frames), 1e-12))
        scores[vowel] = math.log(end - start) + loudness / 10
    return scores


def verdict(scores, margin):
    ranked = sorted(scores, key=scores.get, reverse=True)
    if ranked[0] == "a":
        return "a", scores["a"] - scores[ranked[1]]
    gap = scores[ranked[0]] - scores["a"]
    return (ranked[0] if gap >= margin else "uncertain"), -gap


class Aligner:
    def __init__(self, device="cuda"):
        import torch
        import torchaudio

        self.torch = torch
        self.bundle = torchaudio.pipelines.MMS_FA
        self.device = device if torch.cuda.is_available() else "cpu"
        self.model = self.bundle.get_model(with_star=False).to(self.device).eval()
        self.tokenizer = self.bundle.get_tokenizer()
        self.aligner = self.bundle.get_aligner()

    def analyse(self, audio, margin):
        torch = self.torch
        import numpy as np

        audio = np.asarray(audio, dtype=np.float32)
        peak = float(np.abs(audio).max()) or 1.0
        wave = torch.from_numpy(audio / peak).unsqueeze(0).to(self.device)
        with torch.inference_mode():
            emission, _ = self.model(wave)
            spans = self.aligner(emission[0], self.tokenizer([TRANSCRIPT]))[0]
        starts = [span.start for span in spans]
        frames = emission.shape[1]
        hop = len(audio) / frames
        edges = (np.arange(frames + 1) * hop).astype(int)
        squared = np.concatenate([[0.], np.cumsum(audio.astype(np.float64) ** 2)])
        energy = ((squared[edges[1:]] - squared[edges[:-1]]) / np.maximum(edges[1:] - edges[:-1], 1)).tolist()
        end_frame = spans[-1].end
        tail_floor = max(energy[spans[0].start:end_frame] or [0]) * 0.03
        while end_frame < frames and energy[end_frame] > tail_floor:
            end_frame += 1
        segments = vowel_segments(starts, end_frame)
        scores = stress_scores(segments, energy)
        stressed, confidence = verdict(scores, margin)
        durations = {v: round((e - s) * FRAME_SECONDS, 3) for v, (s, e) in segments.items()}
        return {"stress": stressed, "confidence": round(confidence, 3),
                "scores": {k: round(v, 3) for k, v in scores.items()}, "durations": durations}


def load(path, start=None, end=None):
    import soundfile
    import soxr

    audio, rate = soundfile.read(str(path), dtype="float32", always_2d=True)
    audio = audio[:, 0]
    if rate != 16000:
        audio = soxr.resample(audio, rate, 16000)
    if start is not None:
        audio = audio[max(0, int((start - 0.15) * 16000)):int((end + 0.15) * 16000)]
    return audio


def main(argv=None):
    parser = argparse.ArgumentParser(description="Estimate which vowel of «рикардо» is stressed via MMS forced alignment")
    parser.add_argument("inputs", nargs="+", help="WAV files, or a JSON list of {file,start,end}")
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--margin", type=float, default=1.0)
    args = parser.parse_args(argv)
    items = []
    for value in args.inputs:
        path = Path(value)
        if path.suffix == ".json":
            items.extend(json.loads(path.read_text()))
        elif path.is_dir():
            items.extend({"file": str(p)} for p in sorted(path.glob("*.wav")))
        else:
            items.append({"file": str(path)})
    done = set()
    if args.output.exists():
        done = {json.loads(line)["file"] for line in args.output.read_text().splitlines() if line}
    items = [item for item in items if item["file"] not in done]
    aligner = Aligner()
    with args.output.open("a") as out:
        for item in items:
            try:
                result = aligner.analyse(load(item["file"], item.get("start"), item.get("end")), args.margin)
            except Exception as error:
                result = {"stress": None, "error": repr(error)}
            out.write(json.dumps({**item, **result}, ensure_ascii=False) + "\n")
    print("STRESS_COMPLETE", len(items), flush=True)


if __name__ == "__main__":
    sys.exit(main())
