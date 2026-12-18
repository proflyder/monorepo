#!/usr/bin/env python3
import argparse
import importlib.util
import json
import sys
from pathlib import Path

ARCHITECTURE_KEYS = ("pointwise_filters", "first_conv_filters", "first_conv_kernel_size", "mixconv_kernel_sizes",
                     "repeat_in_block", "residual_connection", "stride", "spectrogram_length")


def parse_member(text):
    config, sep, weights = str(text).partition(":")
    if not sep or not config or not weights:
        raise argparse.ArgumentTypeError("member must be CONFIG_JSON:WEIGHTS_H5")
    return Path(config), Path(weights)


def check_members(configs):
    if len(configs) < 2:
        raise ValueError("An ensemble needs at least two members")
    first = {key: configs[0].get(key) for key in ARCHITECTURE_KEYS}
    for config in configs[1:]:
        other = {key: config.get(key) for key in ARCHITECTURE_KEYS}
        if other["stride"] != first["stride"] or other["spectrogram_length"] != first["spectrogram_length"]:
            raise ValueError("Members must share stride and spectrogram length")
    return first


def representative(positives, steps, limit=500):
    import numpy as np
    samples = np.array(positives[:limit], copy=True)
    samples[0][0, 0] = 0.0
    samples[0][0, 1] = 26.0
    for sample in samples:
        for start in range(0, sample.shape[0] - steps, steps):
            yield [sample[start:start + steps].astype(np.float32)[np.newaxis]]


def load_trainer(trainer_root):
    spec = importlib.util.spec_from_file_location("trainer", Path(trainer_root) / "train_mww.py")
    trainer = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(trainer)
    return trainer


def export(trainer_root, members, positives, output):
    import numpy as np
    import tensorflow as tf
    from microwakeword.layers.modes import Modes
    from microwakeword.utils import to_streaming_inference

    configs = [json.loads(config.read_text()) for config, _ in members]
    check_members(configs)
    trainer = load_trainer(trainer_root)
    streams = []
    for index, (config, (_, weights)) in enumerate(zip(configs, members)):
        model = trainer._build_model(config)
        model.load_weights(str(weights))
        stream = to_streaming_inference(model, {"spectrogram_length": config["spectrogram_length"],
                                                "features_length": config["spectrogram_length"],
                                                "stride": config["stride"]},
                                        mode=Modes.STREAM_INTERNAL_STATE_INFERENCE)
        stream._name = "member" + str(index)
        streams.append(stream)
    shape = streams[0].input.shape
    features = tf.keras.Input(shape=shape[1:], batch_size=shape[0], name="features")
    average = tf.keras.layers.Average(name="ensemble")([stream(features) for stream in streams])
    model = tf.keras.Model(features, average, name="ensemble")
    saved = output.with_suffix(".saved_model")
    archive = tf.keras.export.ExportArchive()
    archive.track(model)
    archive.add_endpoint(name="serve", fn=model.call,
                         input_signature=[tf.TensorSpec(shape=model.input.shape, dtype=tf.float32)])
    archive.write_out(str(saved))
    converter = tf.lite.TFLiteConverter.from_saved_model(str(saved))
    converter.optimizations = {tf.lite.Optimize.DEFAULT}
    converter._experimental_variable_quantization = True
    converter.target_spec.supported_ops = {tf.lite.OpsSet.TFLITE_BUILTINS_INT8}
    converter.inference_input_type = tf.int8
    converter.inference_output_type = tf.uint8
    pool = np.load(positives, mmap_mode="r")
    converter.representative_dataset = tf.lite.RepresentativeDataset(lambda: representative(pool, shape[1]))
    output.write_bytes(converter.convert())
    interpreter = tf.lite.Interpreter(model_path=str(output))
    interpreter.allocate_tensors()
    source, target = interpreter.get_input_details()[0], interpreter.get_output_details()[0]
    if list(source["shape"]) != [1, 3, 40] or source["dtype"] != np.int8 or target["dtype"] != np.uint8:
        raise RuntimeError("Ensemble is not station-compatible int8 [1,3,40] -> uint8")
    return {"output": str(output), "bytes": output.stat().st_size, "members": [str(w) for _, w in members]}


def main(argv=None):
    parser = argparse.ArgumentParser(
        description="Average several microWakeWord models into one streaming TFLite with the station signature")
    parser.add_argument("--trainer", required=True, type=Path)
    parser.add_argument("--member", required=True, action="append", type=parse_member,
                        help="CONFIG_JSON:WEIGHTS_H5 of one member; repeat for each")
    parser.add_argument("--positives", required=True, type=Path,
                        help="positive_train.npy used as the quantization representative set")
    parser.add_argument("--output", required=True, type=Path)
    args = parser.parse_args(argv)
    result = export(args.trainer.resolve(), [(c.resolve(), w.resolve()) for c, w in args.member],
                    args.positives.resolve(), args.output.resolve())
    print("ENSEMBLE_EXPORTED", json.dumps(result), flush=True)


if __name__ == "__main__":
    sys.exit(main())
