from __future__ import annotations

from pathlib import Path

import yaml
from hassil import Intents, recognize_best
from hassil.util import merge_dict

SENTENCES_DIR = Path(__file__).resolve().parent / "custom_sentences" / "ru"


def load() -> Intents:
    merged: dict = {}
    for path in sorted(SENTENCES_DIR.glob("*.yaml")):
        merge_dict(merged, yaml.safe_load(path.read_text(encoding="utf-8")))
    return Intents.from_dict(merged)


class Sentences:
    def __init__(self) -> None:
        self.intents = load()

    def match(self, phrase: str) -> tuple[str, dict[str, str]] | None:
        result = recognize_best(phrase, self.intents, language="ru")
        if result is None:
            return None
        return result.intent.name, {name: _text(entity.value) for name, entity in result.entities.items()}


def _text(value: object) -> str:
    return str(int(value)) if isinstance(value, float) and value.is_integer() else str(value)
