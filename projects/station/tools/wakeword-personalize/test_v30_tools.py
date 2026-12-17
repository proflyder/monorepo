import importlib.util
import math
import random
import unittest
from pathlib import Path


def _load(name, filename):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(filename))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


asr_screen = _load("asr_screen_under_test", "asr_screen.py")
stress_check = _load("stress_check_under_test", "stress_check.py")
qwen_positives = _load("qwen_positives_under_test", "qwen_positives.py")
far_rirs = _load("far_rirs_under_test", "far_rirs.py")
synthetic_features = _load("synthetic_features_under_test", "synthetic_features.py")
manifest_audit = _load("manifest_audit_under_test", "manifest_audit.py")
finetune = _load("finetune_v30_under_test", "finetune.py")
HAS_NUMPY = importlib.util.find_spec("numpy") is not None


class WakeWordFilterTest(unittest.TestCase):
    def test_accepts_only_the_two_spellings(self):
        self.assertTrue(asr_screen.has_wake_word("рикардо"))
        self.assertTrue(asr_screen.has_wake_word("Рекардо, ты меня слышишь"))
        self.assertTrue(asr_screen.has_wake_word("рикардё".replace("ё", "о")))
        for text in ("рекарда", "рикарды", "трикардо", "ричард", "", None):
            self.assertFalse(asr_screen.has_wake_word(text), text)


class StressCheckTest(unittest.TestCase):
    def test_segments_run_from_vowel_to_next_letter(self):
        starts = [10, 12, 15, 18, 25, 28, 31]
        self.assertEqual(stress_check.vowel_segments(starts, 40), {"i": (12, 15), "a": (18, 25), "o": (31, 40)})

    def test_longer_and_louder_vowel_wins(self):
        energy = [1e-4] * 40
        for frame in range(18, 25):
            energy[frame] = 1e-2
        scores = stress_check.stress_scores({"i": (12, 15), "a": (18, 25), "o": (31, 34)}, energy)
        self.assertEqual(max(scores, key=scores.get), "a")
        self.assertEqual(stress_check.verdict(scores, 1.0)[0], "a")

    def test_small_gap_is_uncertain_and_large_gap_is_wrong(self):
        self.assertEqual(stress_check.verdict({"i": 1.2, "a": 1.0, "o": 0.0}, 1.0)[0], "uncertain")
        self.assertEqual(stress_check.verdict({"i": 2.5, "a": 1.0, "o": 0.0}, 1.0)[0], "i")


class QwenPromptTest(unittest.TestCase):
    def test_prompts_are_reproducible_and_mark_stress(self):
        first = [qwen_positives.design_prompt(random.Random(5)) for _ in range(3)]
        second = [qwen_positives.design_prompt(random.Random(5)) for _ in range(3)]
        self.assertEqual(first, second)
        for prompt in first:
            self.assertTrue(prompt["text"].startswith("Рикардо"))
            self.assertIn("ri-KAR-do", prompt["instruct"])
            self.assertIn(prompt["delivery"], {"normal", "quiet", "whisper"})
        acute = qwen_positives.design_prompt(random.Random(5), qwen_positives.SPELLINGS["acute"])
        self.assertTrue(acute["text"].startswith("Рика\u0301рдо"))

    def test_split_is_stable_and_close_to_share(self):
        splits = [qwen_positives.split_for(f"design-{i:05d}", 0.1) for i in range(4000)]
        self.assertEqual(splits[:50], [qwen_positives.split_for(f"design-{i:05d}", 0.1) for i in range(50)])
        self.assertAlmostEqual(splits.count("val") / len(splits), 0.1, delta=0.02)


class FarRoomTest(unittest.TestCase):
    def test_distance_and_positions_stay_in_range(self):
        rng = random.Random(1)
        for _ in range(200):
            plan = far_rirs.room_plan(rng)
            self.assertGreaterEqual(plan["distance"], 2.0)
            self.assertLessEqual(plan["distance"], 5.0 + 1e-9)
            for axis in range(3):
                self.assertTrue(0 < plan["mic"][axis] < plan["size"][axis])
                self.assertTrue(0 < plan["source"][axis] < plan["size"][axis])
            self.assertAlmostEqual(plan["distance"], math.dist(plan["mic"], plan["source"]))


class SyntheticWindowTest(unittest.TestCase):
    def test_windows_match_trainer_stride_plus_centre(self):
        self.assertEqual(synthetic_features.windows_per_variant(224), [0, 17, 10])
        self.assertEqual(synthetic_features.windows_per_variant(100), [0, 0])


class ManifestAuditTest(unittest.TestCase):
    def test_overlap_keeps_confirmed_false_over_near(self):
        records = [{"id": "20261101T100000Z-near-1", "station_origin": "near_miss"},
                   {"id": "20261101T100002Z-hit-2", "station_origin": "confirmed_false"},
                   {"id": "20261101T110000Z-near-3", "station_origin": "near_miss"}]
        self.assertEqual(manifest_audit.overlapping(records), {"20261101T100000Z-near-1": "20261101T100002Z-hit-2"})

    def test_station_positive_target_ends_before_detection(self):
        record = manifest_audit.station_positive({"id": "x", "pre_ms": 3000, "asr": "рикардо"}, "train", "f" * 64, 4.0)
        target = record["targets"][0]
        self.assertAlmostEqual(target["end"], 2.82)
        self.assertAlmostEqual(target["end"] - target["start"], 0.8)
        self.assertEqual((record["source_split"], target["partition"], target["speech_style"]), ("train", "train", "station"))
        self.assertNotIn("station_false_positive", record)
        self.assertEqual(record["augment_variants"], manifest_audit.STATION_POSITIVE_VARIANTS)

    def test_outside_checks_interval_overlap(self):
        self.assertTrue(manifest_audit.outside(0, 3, [(3, 5)]))
        self.assertFalse(manifest_audit.outside(2, 4, [(3, 5)]))

    @unittest.skipUnless(HAS_NUMPY, "NumPy required for audio checks")
    def test_audio_problems(self):
        import numpy as np
        loud = (np.sin(np.arange(64000) / 5) * 8000).astype(np.int16)
        self.assertEqual(manifest_audit.audio_problems(loud, 16000, "hit"), [])
        self.assertTrue(manifest_audit.audio_problems(loud[:16000], 16000, "hit")[0].startswith("truncated"))
        self.assertIn("silence", " ".join(manifest_audit.audio_problems(np.ones(64000, np.int16), 16000, "hit")))
        holed = loud.copy()
        holed[1000:20000] = 0
        self.assertIn("dropout", " ".join(manifest_audit.audio_problems(holed, 16000, "hit")))
        self.assertEqual(manifest_audit.longest_zero_run(holed), 19000)


class QuietFarTest(unittest.TestCase):
    def test_rejects_inconsistent_configuration(self):
        with self.assertRaises(ValueError):
            finetune.QuietFar([], [], 0.5)
        with self.assertRaises(ValueError):
            finetune.QuietFar([[1.]], [[0.]], 1.5)
        with self.assertRaises(ValueError):
            finetune.QuietFar([[1.]], [[0.]], 0.5, gain_db=(-10., -30.))
        self.assertEqual(finetune.QuietFar([], [], 0.).share, 0.)

    @unittest.skipUnless(HAS_NUMPY and importlib.util.find_spec("scipy"), "NumPy and SciPy required")
    def test_variant_is_quieter_and_validation_stays_clean(self):
        import numpy as np
        rng = np.random.default_rng(0)
        rir = np.zeros(800, np.float32)
        rir[0], rir[400] = 1., .3
        bed = rng.normal(0, .1, 32000).astype(np.float32)
        degrader = finetune.QuietFar([rir], [bed], 1.)
        speech = (np.sin(np.arange(48000) / 7) * 9000).astype(np.float32)
        out = degrader.apply(speech, rng)
        self.assertLess(float(np.sqrt(np.mean(out ** 2))), float(np.sqrt(np.mean(speech ** 2))) * 10 ** (-9 / 20))
        requests = [{"end": 2.5, "partition": "train"}, {"end": 2.5, "partition": "val"}]
        seen = list(finetune.continuous_examples(speech.astype(np.int16), requests,
                                                 lambda a: np.zeros((len(a) // 160, 40), np.float32),
                                                 rng, variants=4, quiet_far=degrader))
        self.assertEqual(sum(r["partition"] == "val" for r, _ in seen), 1)
        self.assertEqual(sum(r["partition"] == "train" for r, _ in seen), 4)


if __name__ == "__main__":
    unittest.main()
