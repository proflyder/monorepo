import argparse
import json
import math
import random
import sys
from pathlib import Path

SAMPLE_RATE = 16000


def room_plan(rng, distance_range=(2.0, 5.0)):
    for _ in range(1000):
        size = [rng.uniform(3.5, 8.0), rng.uniform(3.0, 6.5), rng.uniform(2.5, 3.2)]
        distance = rng.uniform(*distance_range)
        mic = [rng.uniform(0.4, size[0] - 0.4), rng.uniform(0.4, size[1] - 0.4), rng.uniform(0.7, 1.2)]
        height = rng.uniform(1.1, 1.8)
        angle = rng.uniform(0, 2 * math.pi)
        horizontal = math.sqrt(max(distance ** 2 - (height - mic[2]) ** 2, 0.0))
        source = [mic[0] + horizontal * math.cos(angle), mic[1] + horizontal * math.sin(angle), height]
        if all(0.3 < source[axis] < size[axis] - 0.3 for axis in range(3)):
            actual = math.dist(mic, source)
            return {"size": size, "mic": mic, "source": source, "distance": actual,
                    "rt60": rng.uniform(0.25, 0.8)}
    raise RuntimeError("Could not place source and microphone in a room")


def render(plan):
    import numpy as np
    import pyroomacoustics as pra

    absorption, max_order = pra.inverse_sabine(plan["rt60"], plan["size"])
    room = pra.ShoeBox(plan["size"], fs=SAMPLE_RATE, materials=pra.Material(absorption),
                       max_order=min(max_order, 40), air_absorption=True)
    room.add_source(plan["source"])
    room.add_microphone(plan["mic"])
    room.compute_rir()
    rir = np.asarray(room.rir[0][0], dtype=np.float32)
    return rir / (np.abs(rir).max() or 1.0)


def main(argv=None):
    parser = argparse.ArgumentParser(description="Simulate room impulse responses at 2-5 m speaker distance")
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--count", type=int, default=300)
    parser.add_argument("--seed", type=int, default=20261217)
    args = parser.parse_args(argv)
    import soundfile

    rng = random.Random(args.seed)
    args.output.mkdir(parents=True, exist_ok=True)
    plans = []
    for index in range(args.count):
        plan = room_plan(rng)
        soundfile.write(args.output / f"far-{index:04d}.wav", render(plan), SAMPLE_RATE)
        plans.append({"file": f"far-{index:04d}.wav", **plan})
    (args.output / "rooms.json").write_text(json.dumps(plans, indent=1))
    print("FAR_RIRS", len(plans), flush=True)


if __name__ == "__main__":
    sys.exit(main())
