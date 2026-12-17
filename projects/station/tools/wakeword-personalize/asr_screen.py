import argparse
import json
import re
import sys
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

WAKE_FORMS = frozenset({"рикардо", "рекардо"})
SAMPLE_RATE = 16000
PAD_SECONDS = 1.0


def words(text):
    return re.findall(r"[а-яё]+", (text or "").lower().replace("ё", "е"))


def has_wake_word(text):
    return any(word in WAKE_FORMS for word in words(text))


def server_like_pcm(path):
    import numpy as np
    import soundfile
    import soxr

    audio, rate = soundfile.read(str(path), dtype="float32", always_2d=True)
    audio = audio[:, 0]
    if rate != SAMPLE_RATE:
        audio = soxr.resample(audio, rate, SAMPLE_RATE)
    pcm = (np.clip(audio, -1, 1) * 32767).astype(np.int16)
    pad = np.zeros(int(PAD_SECONDS * SAMPLE_RATE), np.int16)
    return np.concatenate([pad, pcm, pad]).astype(np.float32) / 32767


_MODEL = None


def _init(threads):
    global _MODEL
    import onnx_asr
    import onnxruntime

    options = onnxruntime.SessionOptions()
    options.intra_op_num_threads = threads
    options.inter_op_num_threads = 1
    _MODEL = onnx_asr.load_model("gigaam-v3-ctc", quantization="int8",
                                 providers=["CPUExecutionProvider"], sess_options=options)


def _transcribe(path):
    try:
        return str(path), _MODEL.recognize(server_like_pcm(path), language="ru"), None
    except Exception as error:
        return str(path), None, repr(error)


def iter_inputs(paths):
    for path in paths:
        path = Path(path)
        if path.is_dir():
            yield from sorted(path.glob("*.wav"))
        elif path.suffix == ".txt":
            yield from (Path(line.strip()) for line in path.read_text().splitlines() if line.strip())
        else:
            yield path


def main(argv=None):
    parser = argparse.ArgumentParser(description="Transcribe WAVs with GigaAM v3 CTC as the home STT server does")
    parser.add_argument("inputs", nargs="+", help="WAV files, directories or .txt lists")
    parser.add_argument("--output", required=True, type=Path, help="JSONL; existing entries are kept and skipped")
    parser.add_argument("--workers", type=int, default=8)
    parser.add_argument("--threads", type=int, default=2)
    args = parser.parse_args(argv)
    done = set()
    if args.output.exists():
        done = {json.loads(line)["file"] for line in args.output.read_text().splitlines() if line}
    todo = [str(p) for p in iter_inputs(args.inputs) if str(p) not in done]
    print("ASR_TODO", len(todo), "DONE", len(done), flush=True)
    with args.output.open("a") as out, ProcessPoolExecutor(args.workers, initializer=_init, initargs=(args.threads,)) as pool:
        for index, (path, text, error) in enumerate(pool.map(_transcribe, todo, chunksize=32), 1):
            row = {"file": path, "text": text, "wake": has_wake_word(text) if error is None else None}
            if error:
                row["error"] = error
            out.write(json.dumps(row, ensure_ascii=False) + "\n")
            if index % 2000 == 0:
                out.flush()
                print("ASR_PROGRESS", index, len(todo), flush=True)
    print("ASR_COMPLETE", len(todo), flush=True)


if __name__ == "__main__":
    sys.exit(main())
