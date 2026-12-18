#!/usr/bin/env python3
import argparse
import json
import random
import sys
import wave
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

POSITIVE_PHONEMES = (("rʲɪˈkardə", 3), ("rʲɪˈkardɐ", 3), ("ɾʲɪˈkaɾdə", 2), ("rɪˈkardə", 2),
                     ("rʲɪˈkaɾdɐ", 2), ("rʲiˈkardo", 1), ("ɾiˈkaɾdo", 1))
NEIGHBOR_PHONEMES = ("pʲɪˈkadə", "pʲɪˈkardə", "pʲɪˈtardə", "pʲɪˈtardɪ", "rʲɪˈkort", "rʲɪˈkordɪ", "rʲɪˈkordə",
                     "ɐvɐˈkadə", "ɪˈkardə", "ˈrʲitʃɪrt", "ˈkardə", "ˈrʲikə", "ˈrʲikʲɪ", "ˈkartə", "ˈrʲikʂə",
                     "lʲɪɐˈnardə", "ɛdʊˈardə", "bʲɪrˈnardə", "rʲɪkɐˈʂɛt", "kɐrˈdan", "bərʲɪˈkadə", "mʲɪˈkadə",
                     "tɐrˈnadə", "ɐrˈkadʲɪj", "pʲɪˈkasə", "rʲɪˈtardə", "ˈrʲikər", "kɐˈkardə")
NEIGHBOR_WORDS = ("Пикадо", "Пикардо", "Петарда", "Петарды", "Рекорд", "Рекорды", "Рекорда", "Авокадо", "Икардо",
                  "Ричард", "Кардо", "Карта", "Рикша", "Леонардо", "Эдуардо", "Бернардо", "Рикошет", "Кардан",
                  "Баррикада", "Микадо", "Торнадо", "Аркадий", "Пикассо", "Ретардо", "Кокарда")
LENGTH_SCALE = (0.8, 1.2)
NOISE_SCALE = (0.5, 0.9)
NOISE_W = (0.6, 1.0)
SINGLE_SPEAKER_REPEAT = 25

_VOICES = {}


def is_russian(voice):
    return Path(voice).name.startswith("ru_")


def text_for(kind, voice, rng):
    if kind == "positive":
        pool = [item for item, weight in POSITIVE_PHONEMES for _ in range(weight)]
        item = rng.choice(pool)
        return item, "[[ " + item + " ]]"
    if is_russian(voice):
        item = rng.choice(NEIGHBOR_WORDS)
        return item, item
    item = rng.choice(NEIGHBOR_PHONEMES)
    return item, "[[ " + item + " ]]"


def plan(kind, voices, speakers_of, per_speaker, out, seed):
    if kind not in ("positive", "negative"):
        raise ValueError("kind is positive or negative")
    if kind == "positive" and any(is_russian(voice) for voice in voices):
        raise ValueError("Phoneme positives are for non-Russian voices; Russian Piper positives already exist")
    rng = random.Random(seed)
    jobs = []
    for voice in voices:
        speakers = speakers_of(voice)
        stem = Path(voice).stem
        count = per_speaker if speakers > 1 else per_speaker * SINGLE_SPEAKER_REPEAT
        for speaker in range(speakers):
            for index in range(count):
                item, text = text_for(kind, voice, rng)
                jobs.append({"voice": str(voice), "speaker": speaker if speakers > 1 else None, "item": item,
                             "text": text, "length_scale": rng.uniform(*LENGTH_SCALE),
                             "noise_scale": rng.uniform(*NOISE_SCALE), "noise_w": rng.uniform(*NOISE_W),
                             "wav": str(Path(out) / "{}-{}-{:03d}-{:03d}.wav".format(kind, stem, speaker, index))})
    return jobs


def _voice(path):
    if path not in _VOICES:
        from piper import PiperVoice
        _VOICES[path] = PiperVoice.load(path)
    return _VOICES[path]


def _synthesize(job):
    from piper import SynthesisConfig
    try:
        config = SynthesisConfig(speaker_id=job["speaker"], length_scale=job["length_scale"],
                                 noise_scale=job["noise_scale"], noise_w_scale=job["noise_w"])
        with wave.open(job["wav"], "wb") as target:
            _voice(job["voice"]).synthesize_wav(job["text"], target, syn_config=config)
        return None
    except Exception as error:
        return repr(error)


def speaker_count(limit):
    def count(voice):
        config = json.loads(Path(str(voice) + ".json").read_text())
        return min(limit, int(config.get("num_speakers", 1)))
    return count


def main(argv=None):
    parser = argparse.ArgumentParser(
        description="Piper clips of neighbor words (negatives) or phoneme-spelled wake words (positives)")
    parser.add_argument("--kind", required=True, choices=["positive", "negative"])
    parser.add_argument("--voice", required=True, action="append", help="Piper .onnx; repeat for each voice")
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--per-speaker", type=int, default=4)
    parser.add_argument("--max-speakers", type=int, default=600)
    parser.add_argument("--workers", type=int, default=16)
    parser.add_argument("--seed", type=int, default=32)
    args = parser.parse_args(argv)
    args.output.mkdir(parents=True, exist_ok=False)
    jobs = plan(args.kind, args.voice, speaker_count(args.max_speakers), args.per_speaker, args.output, args.seed)
    with ProcessPoolExecutor(args.workers) as pool:
        for job, error in zip(jobs, pool.map(_synthesize, jobs, chunksize=16)):
            job["error"] = error
    (args.output / "clips.json").write_text(json.dumps(jobs, ensure_ascii=False, indent=0))
    print("TTS_COMPLETE", len(jobs), "FAILED", sum(job["error"] is not None for job in jobs), flush=True)


if __name__ == "__main__":
    sys.exit(main())
