import argparse
import importlib.util
import tempfile
import unittest
from pathlib import Path


def _load(name, filename):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(filename))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


tts = _load("tts_neighbors_under_test", "tts_neighbors.py")
ensemble = _load("ensemble_export_under_test", "ensemble_export.py")
synthetic_features = _load("synthetic_features_v32_under_test", "synthetic_features.py")
finetune = _load("finetune_v32_under_test", "finetune.py")


def speakers(voice):
    return 3 if "libritts" in voice else 1


class NeighborPlanTest(unittest.TestCase):
    def test_negatives_use_words_for_russian_and_phonemes_elsewhere(self):
        jobs = tts.plan("negative", ["v/ru_RU-irina-medium.onnx", "v/en_US-libritts_r-medium.onnx"],
                        speakers, 2, "out", 1)
        russian = [job for job in jobs if "ru_RU" in job["voice"]]
        english = [job for job in jobs if "en_US" in job["voice"]]
        self.assertEqual(len(russian), 2 * tts.SINGLE_SPEAKER_REPEAT)
        self.assertEqual(len(english), 3 * 2)
        self.assertTrue(all(job["text"] in tts.NEIGHBOR_WORDS and job["speaker"] is None for job in russian))
        self.assertTrue(all(job["text"] == "[[ " + job["item"] + " ]]" for job in english))
        self.assertTrue(all(job["item"] in tts.NEIGHBOR_PHONEMES for job in english))
        self.assertEqual({job["speaker"] for job in english}, {0, 1, 2})

    def test_neighbors_never_contain_the_wake_word(self):
        for word in tts.NEIGHBOR_WORDS:
            self.assertNotIn("рикардо", word.lower())
        positives = {item for item, _ in tts.POSITIVE_PHONEMES}
        self.assertFalse(positives & set(tts.NEIGHBOR_PHONEMES))

    def test_positives_prefer_reduced_final_vowel(self):
        reduced = sum(weight for item, weight in tts.POSITIVE_PHONEMES if item.endswith(("ə", "ɐ")))
        total = sum(weight for _, weight in tts.POSITIVE_PHONEMES)
        self.assertGreater(reduced / total, .8)

    def test_positive_plan_rejects_russian_voices(self):
        with self.assertRaises(ValueError):
            tts.plan("positive", ["v/ru_RU-irina-medium.onnx"], speakers, 1, "out", 1)

    def test_plan_is_reproducible_and_prosody_in_range(self):
        first = tts.plan("positive", ["v/en_US-libritts_r-medium.onnx"], speakers, 4, "out", 7)
        self.assertEqual(first, tts.plan("positive", ["v/en_US-libritts_r-medium.onnx"], speakers, 4, "out", 7))
        for job in first:
            self.assertTrue(tts.LENGTH_SCALE[0] <= job["length_scale"] <= tts.LENGTH_SCALE[1])
            self.assertTrue(job["wav"].startswith("out/positive-en_US-libritts_r-medium-"))


class EnsembleMembersTest(unittest.TestCase):
    def test_member_argument(self):
        self.assertEqual(ensemble.parse_member("a/config.json:b/w.h5"), (Path("a/config.json"), Path("b/w.h5")))
        for bad in ("only.json", ":w.h5", "c.json:"):
            with self.assertRaises(argparse.ArgumentTypeError):
                ensemble.parse_member(bad)

    def test_members_must_share_streaming_shape(self):
        base = {"stride": 3, "spectrogram_length": 204, "pointwise_filters": "128,128,128,128"}
        ensemble.check_members([base, dict(base, pointwise_filters="64,64,64,64")])
        with self.assertRaises(ValueError):
            ensemble.check_members([base])
        with self.assertRaises(ValueError):
            ensemble.check_members([base, dict(base, stride=2)])


class NegativesOnlyArgumentsTest(unittest.TestCase):
    def test_positive_sets_still_need_val_and_negatives(self):
        with tempfile.TemporaryDirectory() as tmp, self.assertRaises(SystemExit):
            synthetic_features.main(["--trainer", tmp, "--config", tmp, "--output", tmp + "/out",
                                     "--train", tmp + "/list.txt:2"])


if __name__ == "__main__":
    unittest.main()


class DistillTargetTest(unittest.TestCase):
    def test_target_mixes_hard_label_and_teacher(self):
        self.assertAlmostEqual(finetune.distill_target(1., .6, .5), .8)
        self.assertAlmostEqual(finetune.distill_target(0., .9, .5), .45)
        self.assertAlmostEqual(finetune.distill_target(0., .9, 1.), .9)

    def test_kept_hard_negatives_ignore_the_teacher(self):
        self.assertEqual(finetune.distill_target(0., .9, .5, kept=1.), 0.)
        self.assertEqual(finetune.batch_label("station_train_neg", 0, True), finetune.KEPT_HARD_OFFSET)
        self.assertEqual(finetune.batch_label("hard_train_neg", 0, False), 0)
        self.assertEqual(finetune.batch_label("train_neg", 0, True), 0)

    def test_alpha_outside_unit_interval_is_rejected(self):
        for alpha in (0., -.1, 1.5):
            with self.assertRaises(ValueError):
                finetune.teacher_targets(None, [], alpha)
