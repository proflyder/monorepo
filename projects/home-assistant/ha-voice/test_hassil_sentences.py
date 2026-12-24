#!/usr/bin/env python3
from __future__ import annotations

import unittest

from hassil_sentences import Sentences
from test_custom_sentences import BUILTIN_BY_DESIGN, BUILTIN_COLLISIONS, TIME_INTENTS, TIME_PHRASES


class HassilTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.sentences = Sentences()

    def test_every_pinned_phrase_matches_the_same_intent_in_home_assistant(self) -> None:
        for phrase, (intent, slots) in BUILTIN_COLLISIONS.items():
            with self.subTest(phrase=phrase):
                match = self.sentences.match(phrase)
                assert match is not None
                self.assertEqual(match[0], intent)
                self.assertEqual({key: match[1].get(key) for key in slots}, slots)
        for phrase in TIME_PHRASES:
            with self.subTest(phrase=phrase):
                match = self.sentences.match(phrase)
                assert match is not None
                self.assertIn(match[0], TIME_INTENTS)
        for phrase in BUILTIN_BY_DESIGN:
            with self.subTest(phrase=phrase):
                self.assertIsNone(self.sentences.match(phrase))

    def test_volume_accepts_spoken_numbers_with_and_without_the_word_percent(self) -> None:
        for phrase, slots in {
            "громкость пять": {"level": "5"},
            "громкость десять": {"level": "10"},
            "громкость одиннадцать": {"percent": "11"},
            "громкость двадцать пять": {"percent": "25"},
            "громкость 25": {"percent": "25"},
            "поставь громкость на сорок": {"percent": "40"},
            "громкость двадцать пять процентов": {"percent": "25"},
            "громкость пять процентов": {"percent": "5"},
        }.items():
            with self.subTest(phrase=phrase):
                self.assertEqual(self.sentences.match(phrase), ("StationVolumeSet", slots))
        self.assertIsNone(self.sentences.match("громкость двести"))

    def test_missing_spaces_do_not_match(self) -> None:
        for phrase in ("включилампу", "громкостьпять", "яселработать"):
            with self.subTest(phrase=phrase):
                self.assertIsNone(self.sentences.match(phrase))


if __name__ == "__main__":
    unittest.main(verbosity=2)
