#!/usr/bin/env python3
from __future__ import annotations

import re
import unittest
from pathlib import Path

import yaml

HA = Path(__file__).resolve().parent
SENTENCES_DIR = HA / "custom_sentences" / "ru"

BUILTIN_PLAY = {
    "intent": "HassMediaSearchAndPlay",
    "template": "<play> {search_query}",
    "play": "(включи|поставь|запусти|вруби|играй)",
}

TIME_INTENTS = (
    "StationTimeRouteAlarm",
    "StationTimeRouteTimer",
    "StationTimeRouteReminder",
    "StationTimeRouteWake",
    "StationTimeRouteRemind",
)


def normalize(text: str) -> str:
    text = text.lower().replace("ё", "е")
    text = re.sub(r"[,.!?]", " ", text)
    return " ".join(text.split())


def load_sentences() -> tuple[dict, dict, dict, dict]:
    lists: dict[str, dict] = {}
    intents: dict[str, list[str]] = {}
    fixed: dict[tuple[str, str], dict] = {}
    rules: dict[str, str] = {"play": BUILTIN_PLAY["play"]}
    for path in sorted(SENTENCES_DIR.glob("*.yaml")):
        data = yaml.safe_load(path.read_text(encoding="utf-8"))
        lists.update(data.get("lists") or {})
        rules.update(data.get("expansion_rules") or {})
        for intent, body in (data.get("intents") or {}).items():
            for item in body.get("data", []):
                intents.setdefault(intent, []).extend(item.get("sentences", []))
                for sentence in item.get("sentences", []):
                    fixed[(intent, sentence)] = {key: str(value) for key, value in (item.get("slots") or {}).items()}
    return lists, intents, fixed, rules


LISTS, INTENTS, FIXED_SLOTS, RULES = load_sentences()


def _slot_regex(slot: str, alias: str | None) -> tuple[str, bool]:
    name = alias or slot
    spec = LISTS.get(slot)
    if spec is None or spec.get("wildcard"):
        return rf"(?P<{name}>.+?)", True
    if "range" in spec:
        return rf"(?P<{name}>\d+)", False
    values = [normalize(str(value["in"])) for value in spec.get("values", [])]
    if not values:
        raise AssertionError(f"list {slot!r} has no values and is not a wildcard")
    values.sort(key=len, reverse=True)
    return rf"(?P<{name}>(?:{'|'.join(re.escape(v) for v in values)}))", False


def _normalized_values() -> dict[str, str]:
    mapping: dict[str, str] = {}
    for slot, spec in LISTS.items():
        for value in spec.get("values", []):
            key = normalize(str(value["in"]))
            mapped = str(value["out"])
            if key in mapping and mapping[key] != mapped:
                raise AssertionError(
                    f"conflicting list values for {key!r}: {mapping[key]!r} vs {mapped!r}"
                )
            mapping[key] = mapped
    return mapping


IN_TO_OUT = _normalized_values()


def compile_template(template: str) -> tuple[re.Pattern, list[str]]:
    template = re.sub(r"<(\w+)>", lambda rule: f"({RULES[rule[1]]})", template)
    pattern: list[str] = []
    wildcards: list[str] = []
    index = 0
    while index < len(template):
        char = template[index]
        if char == "[":
            pattern.append("(?:")
        elif char == "]":
            pattern.append(")?")
        elif char == "(":
            pattern.append("(?:")
        elif char in "|)":
            pattern.append(char)
        elif char == "{":
            end = template.index("}", index)
            raw = template[index + 1 : end]
            slot, _, alias = raw.partition(":")
            regex, is_wildcard = _slot_regex(slot, alias or None)
            pattern.append(regex)
            if is_wildcard:
                wildcards.append(alias or slot)
            index = end
        elif char == "<":
            raise AssertionError(f"unexpanded expansion rule in {template!r}")
        elif char == " ":
            pattern.append(r"\s*")
        else:
            pattern.append(re.escape(char))
        index += 1
    return re.compile("^" + "".join(pattern) + "$"), wildcards


class Match:
    def __init__(self, intent: str, template: str, text: str) -> None:
        pattern, self.wildcards = compile_template(template)
        match = pattern.match(text)
        assert match is not None
        slots: dict[str, str] = {}
        literal = len(text)
        wildcard_chars = 0
        for key, value in match.groupdict().items():
            if value is None:
                continue
            literal -= len(value)
            if key in self.wildcards:
                wildcard_chars += len(value)
                slots[key] = value
                continue
            slots[key] = value if value.isdigit() else IN_TO_OUT[normalize(value)]
        for key, value in FIXED_SLOTS.get((intent, template), {}).items():
            slots.setdefault(key, value)
        self.intent = intent
        self.slots = slots
        builtin = intent.startswith("Hass")
        self.score = (builtin, len(self.wildcards), -literal, wildcard_chars, intent)


def best_match(phrase: str) -> Match | None:
    text = normalize(phrase)
    candidates = [(intent, template) for intent, templates in INTENTS.items() for template in templates]
    candidates.append((BUILTIN_PLAY["intent"], BUILTIN_PLAY["template"]))
    matches: list[Match] = []
    for intent, template in candidates:
        pattern, _ = compile_template(template)
        if pattern.match(text):
            matches.append(Match(intent, template, text))
    if not matches:
        return None
    return sorted(matches, key=lambda match: match.score)[0]


TIME_PHRASES: dict[str, dict[str, str]] = {
    "поставь будильник на двадцать два ноль ноль": {},
    "поставь будильник на двадцать два ноль-ноль": {},
    "поставь будильник на 22:00": {},
    "разбуди меня в двадцать два ноль ноль": {},
    "разбуди меня в семь утра": {},
    "будильник на семь утра": {},
    "поставь будильник работа на 7:00": {},
    "поставь будильник на десять вечера": {},
    "поставь будильник на полночь": {},
    "поставь будильник пораньше": {},
    "сделай будильник в десять": {},
    "поставь будильник через час": {},
    "поставь будильник через полчаса": {},
    "поставь будильник через полтора часа": {},
    "поставь будильник через 2 часа 30 минут": {},
    "поставь будильник через сутки": {},
    "разбуди меня через полчаса": {},
    "разбуди меня через пару часов": {},
    "будильник через 10 минут": {},
    "поставь будильник на семь по будням": {},
    "поставь будильник на 8:00 каждый день": {},
    "поставь будильник на девять по выходным": {},
    "какие будильники": {"command": "какие"},
    "какой у меня будильник": {"command": "какой"},
    "когда будильник": {"command": "когда"},
    "во сколько будильник": {"command": "во сколько"},
    "покажи будильники": {"command": "покажи"},
    "отмени будильник": {"command": "отмени"},
    "удали будильники": {"command": "удали"},
    "перенеси будильник на 8:00": {"command": "перенеси"},
    "выключи будильник на семь": {"command": "выключи"},
    "поставь таймер на 5 минут": {"command": "поставь"},
    "поставь таймер пицца на 10 минут": {"command": "поставь"},
    "таймер на семь минут": {},
    "поставь таймер через час": {"command": "поставь"},
    "какие таймеры": {"command": "какие"},
    "сколько осталось на таймере": {},
    "отмени таймер": {"command": "отмени"},
    "поставь таймер на паузу": {"command": "поставь"},
    "продолжи таймер": {"command": "продолжи"},
    "напомни завтра в 9:00 позвонить маме": {},
    "напомни мне через два часа выключить духовку": {},
    "какие напоминания": {"command": "какие"},
    "покажи напоминания": {"command": "покажи"},
    "удали напоминание про молоко": {"command": "удали"},
}


class TimeRouteTests(unittest.TestCase):
    def test_at_least_thirty_time_phrases_route_to_the_assistant(self) -> None:
        self.assertGreaterEqual(len(TIME_PHRASES), 30)
        for phrase, slots in TIME_PHRASES.items():
            with self.subTest(phrase=phrase):
                match = best_match(phrase)
                self.assertIsNotNone(match, phrase)
                assert match is not None
                self.assertIn(match.intent, TIME_INTENTS, f"{phrase}: {match.intent} {match.slots}")
                self.assertNotEqual(match.intent, BUILTIN_PLAY["intent"], phrase)
                for key, value in slots.items():
                    self.assertEqual(match.slots.get(key), value, phrase)

    def test_router_never_parses_a_clock_time(self) -> None:
        for phrase in TIME_PHRASES:
            match = best_match(phrase)
            assert match is not None
            for slot in ("hour", "minute", "hours", "minutes", "period", "repeat", "day"):
                self.assertNotIn(slot, match.slots, phrase)

    def test_ring_commands_stay_local(self) -> None:
        for phrase, intent in {
            "стоп": "StationAlarmStop",
            "хватит": "StationAlarmStop",
            "остановись": "StationAlarmStop",
            "выключи звонок": "StationAlarmStop",
            "останови будильник": "StationAlarmStop",
            "отложи будильник": "StationAlarmSnooze",
            "отложи на девять минут": "StationAlarmSnooze",
        }.items():
            with self.subTest(phrase=phrase):
                match = best_match(phrase)
                assert match is not None
                self.assertEqual(match.intent, intent)

    def test_music_and_lights_are_not_stolen_by_the_router(self) -> None:
        for phrase, intent in {
            "включи музыку": "StationMusicPlay",
            "включи песню белые розы": "StationMusicPlayQuery",
            "выключи лампу": "StationLightOff",
            "какой профиль": "StationVoiceProfileQuery",
            "отмена": "StationCancel",
        }.items():
            with self.subTest(phrase=phrase):
                match = best_match(phrase)
                assert match is not None
                self.assertEqual(match.intent, intent)

        match = best_match("поставь queen")
        assert match is not None
        self.assertEqual(match.intent, BUILTIN_PLAY["intent"])


class KompLightSentenceTests(unittest.TestCase):
    def test_light_and_power_phrases_reach_their_own_intents(self) -> None:
        for phrase, intent in {
            "включи подсветку компа": "KompLightOn",
            "включи подсветку компьютера": "KompLightOn",
            "включи подсветку моего компа": "KompLightOn",
            "включи подсветку на компе": "KompLightOn",
            "выключи подсветку компа": "KompLightOff",
            "выключи подсветку компьютера": "KompLightOff",
            "горит подсветка компа": "KompLightStatus",
            "подсветка компьютера включена": "KompLightStatus",
            "включена ли подсветка компа?": "KompLightStatus",
            "включи комп": "KompOn",
            "выключи компьютер": "KompOff",
            "комп включён": "KompStatus",
            "включи лампу": "StationLightOn",
            "выключи светильник": "StationLightOff",
        }.items():
            with self.subTest(phrase=phrase):
                match = best_match(phrase)
                assert match is not None
                self.assertEqual(match.intent, intent)

    def test_other_backlights_are_not_taken(self) -> None:
        for phrase in ("включи подсветку", "выключи подсветку", "выключи подсветку телевизора"):
            with self.subTest(phrase=phrase):
                match = best_match(phrase)
                self.assertFalse(match is not None and match.intent.startswith("Komp"))


BUILTIN_COLLISIONS: dict[str, tuple[str, dict[str, str]]] = {
    "поставь музыку на паузу": ("StationMusicPause", {}),
    "поставь песню на паузу": ("StationMusicPause", {}),
    "поставь трек на паузу": ("StationMusicPause", {}),
    "поставить на паузу": ("StationMusicPause", {}),
    "останови песню": ("StationMusicPause", {}),
    "приостанови воспроизведение": ("StationMusicPause", {}),
    "остановить трек": ("StationMusicPause", {}),
    "сними с паузы": ("StationMusicResume", {}),
    "сними музыку с паузы": ("StationMusicResume", {}),
    "возобнови воспроизведение": ("StationMusicResume", {}),
    "продолжай воспроизведение": ("StationMusicResume", {}),
    "включи следующую песню": ("StationMusicNext", {}),
    "переключи на следующий": ("StationMusicNext", {}),
    "включи следующий трек": ("StationMusicNext", {}),
    "включи предыдущую песню": ("StationMusicPrevious", {}),
    "верни прошлую песню": ("StationMusicPrevious", {}),
    "переключи на прошлый трек": ("StationMusicPrevious", {}),
    "сделай погромче": ("StationVolumeUp", {}),
    "прибавь звук": ("StationVolumeUp", {}),
    "увеличь громкость на 20 процентов": ("StationVolumeUp", {"step": "20"}),
    "сделай потише": ("StationVolumeDown", {}),
    "убавь звук": ("StationVolumeDown", {}),
    "уменьши громкость на 10%": ("StationVolumeDown", {"step": "10"}),
    "установи громкость на 50 процентов": ("StationVolumeSet", {"percent": "50"}),
    "громкость 30%": ("StationVolumeSet", {"percent": "30"}),
    "сделай уровень звука 5": ("StationVolumeSet", {"level": "5"}),
    "поменяй громкость на 7": ("StationVolumeSet", {"level": "7"}),
    "громкость 25": ("StationVolumeSet", {"percent": "25"}),
    "поставь громкость на 40": ("StationVolumeSet", {"percent": "40"}),
    "забей": ("StationCancel", {}),
    "проехали": ("StationCancel", {}),
    "сыграй песню белые розы": ("StationMusicPlayQuery", {"media_type": "track", "query": "белые розы"}),
    "воспроизведи альбом abbey road": ("StationMusicPlayQuery", {"media_type": "album", "query": "abbey road"}),
    "проиграй исполнителя queen": ("StationMusicPlayQuery", {"media_type": "artist", "query": "queen"}),
    "включи музыку битлз": ("StationMusicPlayQuery", {"media_type": "track", "query": "битлз"}),
    "хочу послушать плейлист новогодний": ("StationMusicPlayQuery", {"media_type": "playlist"}),
    "хочу послушать кино": ("StationMusicPlayQuery", {"media_type": "track", "query": "кино"}),
    "включи какой нибудь новогодний плейлист": ("StationMusicPlayQuery", {"media_type": "playlist", "query": "новогодний"}),
    "запусти таймер на 5 минут": ("StationTimeRouteTimer", {"command": "запусти"}),
    "задай таймер на 10 минут": ("StationTimeRouteTimer", {"command": "задай"}),
    "установить таймер на 1 час": ("StationTimeRouteTimer", {"command": "установи"}),
    "останови таймер": ("StationTimeRouteTimer", {"command": "останови"}),
    "отключи таймер на 5 минут": ("StationTimeRouteTimer", {"command": "отключи"}),
    "отмени все таймеры": ("StationTimeRouteTimer", {"command": "отмени"}),
    "выключи все таймеры": ("StationTimeRouteTimer", {"command": "выключи"}),
    "приостанови мой таймер": ("StationTimeRouteTimer", {"command": "приостанови"}),
    "останови мой 5 минутный таймер": ("StationTimeRouteTimer", {"command": "останови"}),
    "возобнови молоко таймер": ("StationTimeRouteTimer", {"command": "возобнови"}),
    "пауза таймера": ("StationTimeRouteTimer", {"command": "приостанови"}),
    "сними таймер с паузы": ("StationTimeRouteTimer", {"command": "продолжи"}),
    "сколько времени осталось на таймере": ("StationTimeRouteTimer", {"command": "статус"}),
    "сколько осталось у таймера пицца": ("StationTimeRouteTimer", {"command": "статус"}),
    "какое состояние таймеров": ("StationTimeRouteTimer", {"command": "статус"}),
    "что с таймером": ("StationTimeRouteTimer", {"command": "статус"}),
    "добавь 5 минут к таймеру": ("StationTimeRouteTimer", {"command": "добавь", "form": "adjust"}),
    "уменьши таймер на 2 минуты": ("StationTimeRouteTimer", {"command": "уменьши", "form": "adjust"}),
    "отними 30 секунд от таймера пицца": ("StationTimeRouteTimer", {"command": "отними", "form": "adjust"}),
    "добавь 2 минуты к 5 минутному таймеру": ("StationTimeRouteTimer", {"command": "добавь", "form": "adjust"}),
    "добавь 5 минутный таймер на 2 минуты": ("StationTimeRouteTimer", {"command": "добавь", "form": "adjust"}),
    "повысь громкость": ("StationVolumeUp", {}),
    "понизь звук": ("StationVolumeDown", {}),
    "остановить музыку": ("StationMusicStop", {}),
    "следующий песня": ("StationMusicNext", {}),
}

BUILTIN_BY_DESIGN = (
    "поставь queen",
    "включи битлз",
)


class ScenarioSentenceTests(unittest.TestCase):
    def assert_intent(self, intent: str, phrases: tuple[str, ...]) -> None:
        for phrase in phrases:
            with self.subTest(phrase=phrase):
                match = best_match(phrase)
                self.assertIsNotNone(match, phrase)
                assert match is not None
                self.assertEqual(match.intent, intent)

    def test_work_mode_accepts_misheard_starts_and_corrections(self) -> None:
        self.assert_intent("StationWorkMode", (
            "Я сел работать.",
            "сел работать",
            "села за работу",
            "весел работать",
            "все сел работать",
            "всё, сел работать",
            "и сел работать",
            "ясел работать",
            "я съел работать",
            "нет говорю я сел работать",
            "Нет, я говорю, я сел работать.",
            "я сказал сел работать",
            "нет весел работать",
            "начинаю работать",
            "нет включи рабочий режим",
            "включи свет для работы",
        ))

    def test_blackout_accepts_misheard_names_and_corrections(self) -> None:
        self.assert_intent("StationBlackout", (
            "blackout",
            "black out",
            "black-out",
            "блэкаут",
            "блэк аут",
            "блек-аут",
            "блок аут",
            "блакаут",
            "нет блэкаут",
            "я говорю блок аут",
            "нет, я сказала, блэкаут",
            "выключи всё освещение",
            "нет выключи весь свет",
            "погаси свет в спальне",
        ))

    def test_other_sentences_do_not_start_a_scenario(self) -> None:
        for phrase in (
            "когда я сел работать",
            "напомни, когда я сяду работать",
            "напомни когда я сел работать",
            "я сел работать в восемь",
            "он сел работать",
            "все сели работать",
            "весело работать",
            "я съел работу",
            "я не сел работать",
            "нет",
            "говорю",
            "нет я говорю",
            "я сказал",
            "что такое блэкаут",
            "когда был блэкаут",
            "выключи свет",
        ):
            with self.subTest(phrase=phrase):
                match = best_match(phrase)
                self.assertNotIn(match and match.intent, ("StationWorkMode", "StationBlackout"))


class BuiltinCollisionTests(unittest.TestCase):
    def test_known_builtin_collisions_route_to_our_intents(self) -> None:
        for phrase, (intent, slots) in BUILTIN_COLLISIONS.items():
            with self.subTest(phrase=phrase):
                match = best_match(phrase)
                self.assertIsNotNone(match, phrase)
                assert match is not None
                self.assertEqual(match.intent, intent, f"{phrase}: {match.slots}")
                for key, value in slots.items():
                    self.assertEqual(match.slots.get(key), value, phrase)

    def test_bare_play_stays_with_the_builtin_search(self) -> None:
        for phrase in BUILTIN_BY_DESIGN:
            with self.subTest(phrase=phrase):
                match = best_match(phrase)
                assert match is not None
                self.assertEqual(match.intent, BUILTIN_PLAY["intent"])

    def test_play_query_does_not_swallow_control_phrases(self) -> None:
        for phrase in ("поставь музыку на паузу", "включи следующую песню", "включи предыдущий трек"):
            with self.subTest(phrase=phrase):
                match = best_match(phrase)
                assert match is not None
                self.assertNotEqual(match.intent, "StationMusicPlayQuery")

    def test_alarm_stop_is_not_taken_by_the_timer_router(self) -> None:
        match = best_match("останови будильник")
        assert match is not None
        self.assertEqual(match.intent, "StationAlarmStop")


def time_intent_matches(phrase: str) -> list[str]:
    text = normalize(phrase)
    return [
        intent
        for intent in TIME_INTENTS
        for template in INTENTS.get(intent, [])
        if compile_template(template)[0].match(text)
    ]


class TimeRouterDoesNotStealTests(unittest.TestCase):
    def test_non_time_phrases_match_no_time_template(self) -> None:
        for phrase in (
            "поставь queen",
            "поставь музыку",
            "включи radiohead",
            "что",
            "статус",
            "сколько осталось",
            "сколько осталось до нового года",
            "поставь громкость на пять",
            "поставь на паузу",
        ):
            with self.subTest(phrase=phrase):
                self.assertEqual(time_intent_matches(phrase), [])


class TimeRouterScriptTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.intents = yaml.safe_load((HA / "intent_scripts.yaml").read_text(encoding="utf-8"))

    def test_router_forwards_to_the_assistant(self) -> None:
        scripts = yaml.safe_load((HA / "scripts.yaml").read_text(encoding="utf-8"))
        for name in TIME_INTENTS:
            calls = [step["service"] for step in self.intents[name]["action"] if "service" in step]
            self.assertEqual(calls, ["script.assistant_time_route"], name)
        route = scripts["assistant_time_route"]["sequence"][0]
        self.assertEqual(route["service"], "conversation.process")
        self.assertEqual(route["data"]["agent_id"], "conversation.assistant")

    def test_removed_time_intent_scripts_are_gone(self) -> None:
        for name in (
            "StationAlarmSet",
            "StationAlarmRelative",
            "StationAlarmRelativeUnclear",
            "StationAlarmUnclear",
            "StationAlarmStatus",
            "StationAlarmCancel",
            "StationAlarmDelete",
            "StationAlarmUpdate",
            "StationAlarmEnableOne",
            "StationAlarmDeleteOne",
            "StationAlarmDisableOne",
            "StationTimerStart",
            "StationTimerRelativeUnclear",
            "StationTimerUnclear",
            "StationTimerStatus",
            "StationTimerCancel",
            "StationTimerPause",
            "StationTimerResume",
            "StationReminderStatus",
            "StationReminderCreate",
            "StationReminderDelete",
        ):
            with self.subTest(intent=name):
                self.assertNotIn(name, self.intents)
                self.assertNotIn(name, INTENTS)

    def test_no_alarm_or_timer_time_lists_remain(self) -> None:
        for name in ("alarm_hour", "alarm_minute", "alarm_period", "alarm_day", "alarm_repeat", "timer_minutes", "timer_hours", "timer_seconds"):
            with self.subTest(list=name):
                self.assertNotIn(name, LISTS)


class SharedSentenceListTests(unittest.TestCase):

    def test_lists_with_the_same_name_are_identical(self) -> None:
        seen: dict[str, tuple[str, object]] = {}
        for path in sorted(SENTENCES_DIR.glob("*.yaml")):
            data = yaml.safe_load(path.read_text(encoding="utf-8"))
            for name, spec in (data.get("lists") or {}).items():
                if name not in seen:
                    seen[name] = (path.name, spec)
                    continue
                first_path, first_spec = seen[name]
                with self.subTest(list=name):
                    self.assertEqual(
                        spec,
                        first_spec,
                        f"{name} differs between {first_path} and {path.name}; "
                        "the last loaded file silently wins",
                    )


if __name__ == "__main__":
    unittest.main(verbosity=2)
