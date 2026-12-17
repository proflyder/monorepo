import argparse
import hashlib
import json
import random
import sys
import time
from pathlib import Path

SPELLINGS = {"plain": "Рикардо", "acute": "Рика\u0301рдо"}
ENDINGS = ["!", "?", ".", "...", ",", "!!", ""]
GENDERS = {"male": ["man", "boy"], "female": ["woman", "girl"]}
AGES = [("child", "of {n}", (6, 10)), ("teen", "of {n}", (13, 17)), ("young", "in his twenties", None),
        ("adult", "of {n}", (30, 49)), ("middle", "in his fifties", None), ("senior", "of {n}", (60, 69)),
        ("elderly", "in his late seventies", None)]
TIMBRES = ["deep", "bright", "husky", "nasal", "soft", "hoarse", "breathy", "clear", "raspy", "warm",
           "thin", "low", "high-pitched", "gravelly", "smooth", "slightly lisping", "booming", "gentle"]
PACES = ["slowly", "at a moderate pace", "quickly", "lazily", "briskly"]
INTENTS = ["calling someone from another room", "with a questioning rising intonation",
           "in a short commanding tone", "tiredly", "cheerfully", "impatiently", "sleepily",
           "absent-mindedly while busy with something else", "affectionately", "sternly",
           "hesitantly", "loudly as if across the hall", "matter-of-factly", "with irritation"]
DELIVERIES = [("normal", 0.6, "at a normal conversational volume"),
              ("quiet", 0.25, "very quietly and softly, almost under the breath"),
              ("whisper", 0.15, "in a true breathy whisper with no voiced sound")]


def pick_delivery(rng):
    roll, total = rng.random(), 0.0
    for name, share, phrase in DELIVERIES:
        total += share
        if roll < total:
            return name, phrase
    return DELIVERIES[0][0], DELIVERIES[0][2]


def design_prompt(rng, wake=SPELLINGS["plain"]):
    gender = rng.choice(list(GENDERS))
    tag, template, years = rng.choice(AGES)
    person = GENDERS[gender][1 if tag == "child" else 0]
    if tag == "teen":
        person = "teenage " + GENDERS[gender][1]
    age = template.format(n=rng.randint(*years)) if years else template
    if gender == "female":
        age = age.replace("his", "her")
    timbre = rng.sample(TIMBRES, 2)
    delivery, phrase = pick_delivery(rng)
    intent = rng.choice(INTENTS)
    pace = rng.choice(PACES)
    instruct = (f"A Russian {person} {age} with a {timbre[0]}, {timbre[1]} voice. "
                f"Speaking Russian {phrase}, {pace}, saying the name {intent}. "
                f"The stress is on the second syllable: ri-KAR-do.")
    return {"gender": gender, "age": tag, "timbre": timbre, "delivery": delivery, "intent": intent,
            "pace": pace, "instruct": instruct, "text": wake + rng.choice(ENDINGS)}


def split_for(key, val_share):
    digest = int(hashlib.sha256(key.encode()).hexdigest()[:8], 16)
    return "val" if digest % 1000 < val_share * 1000 else "train"


def main(argv=None):
    parser = argparse.ArgumentParser(description="Generate wake-word positives with Qwen3-TTS (VoiceDesign and clones)")
    parser.add_argument("--models", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--design", type=int, default=4000)
    parser.add_argument("--clone-refs", type=Path, help="Text file with reference WAVs (train-day station positives)")
    parser.add_argument("--clones-per-ref", type=int, default=10)
    parser.add_argument("--batch", type=int, default=32)
    parser.add_argument("--val-share", type=float, default=0.1)
    parser.add_argument("--seed", type=int, default=20261217)
    parser.add_argument("--max-new-tokens", type=int, default=72)
    parser.add_argument("--max-seconds", type=float, default=4.0)
    parser.add_argument("--spelling", choices=sorted(SPELLINGS), default="plain")
    args = parser.parse_args(argv)
    wake = SPELLINGS[args.spelling]
    import numpy as np
    import soundfile
    import torch
    from qwen_tts import Qwen3TTSModel

    rng = random.Random(args.seed)
    torch.manual_seed(args.seed)
    (args.output / "wav").mkdir(parents=True, exist_ok=True)
    listing = args.output / "clips.jsonl"
    done = {json.loads(line)["id"] for line in listing.read_text().splitlines() if line} if listing.exists() else set()
    meta = listing.open("a")

    def save(rows, wavs, rate, elapsed):
        audio = sum(len(w) for w in wavs) / rate
        for row, wav in zip(rows, wavs):
            if len(wav) / rate > args.max_seconds:
                row.update(seconds=round(len(wav) / rate, 3), file=None, rejected="too long")
                meta.write(json.dumps(row, ensure_ascii=False) + "\n")
                continue
            path = args.output / "wav" / (row["id"] + ".wav")
            soundfile.write(path, np.asarray(wav, dtype=np.float32), rate)
            row.update(seconds=round(len(wav) / rate, 3), file=str(path))
            meta.write(json.dumps(row, ensure_ascii=False) + "\n")
        meta.flush()
        print("QWEN_BATCH", len(rows), "audio_s", round(audio, 1), "gen_s", round(elapsed, 2), flush=True)

    model = Qwen3TTSModel.from_pretrained(str(args.models / "Qwen3-TTS-12Hz-1.7B-VoiceDesign"), device_map="cuda:0",
                                          dtype=torch.bfloat16, attn_implementation="sdpa")
    for start in range(0, args.design, args.batch):
        rows = []
        for index in range(start, min(args.design, start + args.batch)):
            row = design_prompt(rng, wake)
            row.update(id=f"design-{index:05d}", source="qwen-design")
            row["split"] = split_for(row["id"], args.val_share)
            rows.append(row)
        rows = [row for row in rows if row["id"] not in done]
        if not rows:
            continue
        began = time.time()
        wavs, rate = model.generate_voice_design(text=[r["text"] for r in rows], language=["Russian"] * len(rows),
                                                 instruct=[r["instruct"] for r in rows],
                                                 max_new_tokens=args.max_new_tokens)
        save(rows, wavs, rate, time.time() - began)
    del model
    torch.cuda.empty_cache()
    if args.clone_refs:
        model = Qwen3TTSModel.from_pretrained(str(args.models / "Qwen3-TTS-12Hz-1.7B-Base"), device_map="cuda:0",
                                              dtype=torch.bfloat16, attn_implementation="sdpa")
        refs = [Path(line.strip()) for line in args.clone_refs.read_text().splitlines() if line.strip()]
        for ref in refs:
            prompt = model.create_voice_clone_prompt(ref_audio=str(ref), x_vector_only_mode=True)
            rows = [{"id": f"clone-{ref.stem}-{k:02d}", "source": "qwen-clone", "reference": ref.stem,
                     "delivery": "normal", "text": wake + rng.choice(ENDINGS)} for k in range(args.clones_per_ref)]
            for row in rows:
                row["split"] = split_for(ref.stem, args.val_share)
            rows = [row for row in rows if row["id"] not in done]
            if not rows:
                continue
            began = time.time()
            wavs, rate = model.generate_voice_clone(text=[r["text"] for r in rows], language=["Russian"] * len(rows),
                                                    voice_clone_prompt=prompt * len(rows) if isinstance(prompt, list) else prompt,
                                                    max_new_tokens=args.max_new_tokens)
            save(rows, wavs, rate, time.time() - began)
    print("QWEN_COMPLETE", flush=True)


if __name__ == "__main__":
    sys.exit(main())
