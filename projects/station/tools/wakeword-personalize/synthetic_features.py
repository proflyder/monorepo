import argparse
import importlib.util
import json
import os
import random
import sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

SPEC_LENGTH = 204
STRIDE = SPEC_LENGTH // 12
NEGATIVES = ("negative_train", "negative_val")

_STATE = {}


def windows_per_variant(frame_count, spec_length=SPEC_LENGTH, stride=STRIDE):
    stop = max(1, frame_count - spec_length + 1)
    return list(range(0, stop, stride)) + [max(0, (frame_count - spec_length) // 2)]


def _init(trainer_root, config, rir_dir, background_dir, quiet_gain, seed):
    import numpy as np
    sys.path.insert(0, str(Path(__file__).parent))
    spec = importlib.util.spec_from_file_location("trainer", Path(trainer_root) / "train_mww.py")
    trainer = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(trainer)
    os.chdir(trainer_root)
    trainer.configure_channel_augmentation(config)
    from finetune import QuietFar
    worker_seed = seed + os.getpid()
    random.seed(worker_seed)
    np.random.seed(worker_seed % 2 ** 32)
    _STATE.update(trainer=trainer, rng=np.random.default_rng(worker_seed),
                  quiet_far=QuietFar.from_dirs(rir_dir, background_dir, 1.0, tuple(quiet_gain)) if rir_dir else None)


def _features(job):
    import numpy as np
    import scipy.io.wavfile as wavfile
    import scipy.signal
    path, augments, quiet_far, stride = job
    trainer = _STATE["trainer"]
    try:
        rate, audio = wavfile.read(path)
        audio = audio[:, 0] if audio.ndim > 1 else audio
        if np.issubdtype(audio.dtype, np.floating):
            audio = np.clip(audio * 32767, -32768, 32767)
        if rate != 16000:
            audio = scipy.signal.resample(audio, int(len(audio) * 16000 / rate))
        audio = audio.astype(np.int16)
        variants = trainer._augment_audio(audio, augments) if augments else [audio]
        if quiet_far and _STATE["quiet_far"] is not None:
            degraded = _STATE["quiet_far"].apply(audio.astype(np.float32), _STATE["rng"])
            variants.append(np.clip(degraded, -32768, 32767).astype(np.int16))
        pad_target = (SPEC_LENGTH + 20) * trainer.CHUNK_SAMPLES
        out = []
        for variant in variants:
            if trainer._CHANNEL is not None:
                variant = np.clip(trainer._CHANNEL.pad_to(variant.astype(np.float32), pad_target),
                                  -32768, 32767).astype(np.int16)
            frames = trainer.extract_all_frames(variant)
            starts = windows_per_variant(len(frames), stride=stride) if stride else [max(0, (len(frames) - SPEC_LENGTH) // 2)]
            for start in starts:
                window = trainer._get_window(frames, start, SPEC_LENGTH)
                if not stride or window.mean() >= 0.5 or start == starts[-1]:
                    out.append(window)
        return path, np.asarray(out, dtype=np.float32), None
    except Exception as error:
        return path, None, repr(error)


def read_list(path):
    return [line.strip() for line in Path(path).read_text().splitlines() if line.strip()]


def build(name, jobs, output, workers, initargs):
    import numpy as np
    parts, failures = [], []
    with ProcessPoolExecutor(workers, initializer=_init, initargs=initargs) as pool:
        for index, (path, array, error) in enumerate(pool.map(_features, jobs, chunksize=16), 1):
            if error:
                failures.append({"file": path, "error": error})
            elif len(array):
                parts.append(array)
            if index % 2000 == 0:
                print("FEATURES", name, index, len(jobs), flush=True)
    total = sum(len(p) for p in parts)
    target = np.lib.format.open_memmap(output / (name + ".npy"), mode="w+", dtype=np.float32,
                                       shape=(total, SPEC_LENGTH, 40))
    offset = 0
    for part in parts:
        target[offset:offset + len(part)] = part
        offset += len(part)
    target.flush()
    return {"windows": total, "clips": len(jobs), "failed": failures}


def main(argv=None):
    parser = argparse.ArgumentParser(description="Build a synthetic positive feature set for finetune --synthetic-features, "
                                                 "or with --negatives-only a negative_train.npy for --neighbor-features")
    parser.add_argument("--trainer", required=True, type=Path)
    parser.add_argument("--config", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--train", nargs="+", required=True, help="LIST:AUGMENTS pairs of WAV list files")
    parser.add_argument("--val", nargs="+", default=[], help="LIST files for validation positives")
    parser.add_argument("--negatives-from", type=Path)
    parser.add_argument("--negatives-only", action="store_true",
                        help="Treat --train lists as negatives and write only negative_train.npy")
    parser.add_argument("--far-rir-dir", type=Path)
    parser.add_argument("--background-dir", type=Path)
    parser.add_argument("--quiet-gain-db", type=float, nargs=2, default=(-30., -10.))
    parser.add_argument("--workers", type=int, default=16)
    parser.add_argument("--seed", type=int, default=20261217)
    args = parser.parse_args(argv)
    if not args.negatives_only and (not args.val or not args.negatives_from):
        parser.error("positive sets need --val and --negatives-from")
    import yaml
    config = yaml.safe_load(args.config.read_text())
    args.output.mkdir(parents=True, exist_ok=False)
    initargs = (str(args.trainer.resolve()), config, str(args.far_rir_dir.resolve()) if args.far_rir_dir else None,
                str(args.background_dir.resolve()) if args.background_dir else None, list(args.quiet_gain_db), args.seed)
    train_jobs = []
    for item in args.train:
        listing, augments = item.rsplit(":", 1)
        train_jobs += [(path, int(augments), args.far_rir_dir is not None, STRIDE) for path in read_list(listing)]
    if args.negatives_only:
        report = {"negative_train": build("negative_train", train_jobs, args.output, args.workers, initargs),
                  "train_lists": args.train}
        (args.output / "neighbor-features.json").write_text(json.dumps(report, indent=1))
        print("NEGATIVES_COMPLETE", report["negative_train"]["windows"], flush=True)
        return
    val_jobs = [(path, 2, False, 0) for listing in args.val for path in read_list(listing)]
    report = {"train": build("positive_train", train_jobs, args.output, args.workers, initargs),
              "val": build("positive_val", val_jobs, args.output, args.workers, initargs)}
    for name in NEGATIVES:
        (args.output / (name + ".npy")).symlink_to((args.negatives_from / (name + ".npy")).resolve())
    report.update(train_lists=args.train, val_lists=args.val, negatives_from=str(args.negatives_from),
                  quiet_far={"rir_dir": str(args.far_rir_dir) if args.far_rir_dir else None,
                             "gain_db": list(args.quiet_gain_db)})
    (args.output / "synthetic-features.json").write_text(json.dumps(report, indent=1))
    print("SYNTHETIC_COMPLETE", report["train"]["windows"], report["val"]["windows"], flush=True)


if __name__ == "__main__":
    sys.exit(main())
