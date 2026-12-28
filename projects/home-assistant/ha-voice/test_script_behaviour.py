#!/usr/bin/env python3
from __future__ import annotations

import re
import unittest
from datetime import timedelta
from types import SimpleNamespace as State

from script_runner import NOW, Home
from test_ha_config import AUTOMATIONS, HA, INTENTS, SCRIPTS, load_yaml

PLAYER = "media_player.iandeks_stantsiia_midi"
SPEAKER = "media_player.iandeks_stantsiia_midi_media_player"
SATELLITE = "assist_satellite.iandeks_stantsiia_midi_assist_satellite"
RINGING = "input_boolean.alarm_ringing"
SCHEDULE_ID = "input_text.scheduler_active_schedule_id"
EVENT_ID = "input_text.scheduler_active_event_id"
PC = "binary_sensor.komp_v_seti"
OFF_AT = "input_datetime.komp_off_requested"
LIGHT = "binary_sensor.komp_podsvetka"


def automation(name: str) -> dict:
    return next(item for item in AUTOMATIONS if item["id"] == name)


class ScenarioRunResultTests(unittest.TestCase):
    ROWS = {"status": 200, "content": {"scenarios": [{"id": "scn-work", "label": "Сел работать"}]}}

    def run_scenario(self, label="Сел работать", listed=ROWS, ran=None, endpoint="http://192.0.2.1:8080"):
        home = Home(SCRIPTS, {"input_text.scheduler_endpoint": endpoint})
        home.responses["rest_command.scenario_rpc"] = listed

        def next_answer(data: dict) -> None:
            if data["method"] == "ListScenarios":
                home.responses["rest_command.scenario_rpc"] = ran

        home.effects["rest_command.scenario_rpc"] = next_answer
        result = home.run_script("scenario_run", {"label": label})
        methods = [data["method"] for service, data in home.calls if service == "rest_command.scenario_rpc"]
        return result, methods

    def test_success_is_reported_only_after_the_scheduler_accepted_the_run(self):
        result, methods = self.run_scenario(label="сел работать", ran={"status": 200, "content": {}})
        self.assertEqual(result, {"status": "ok", "code": "", "label": "сел работать"})
        self.assertEqual(methods, ["ListScenarios", "RunScenario"])

    def test_each_failure_returns_its_own_code(self):
        listing, both = ["ListScenarios"], ["ListScenarios", "RunScenario"]
        for code, arguments, expected in (
            ("empty_label", {"label": " "}, []),
            ("not_configured", {"endpoint": "unknown"}, []),
            ("list_failed", {"listed": None}, listing),
            ("list_failed", {"listed": {"status": 503, "content": {}}}, listing),
            ("not_found", {"label": "Ужин"}, listing),
            ("run_failed", {"ran": {"status": 500, "content": {}}}, both),
            ("run_unconfirmed", {"ran": None}, both),
        ):
            with self.subTest(code=code, arguments=arguments):
                result, methods = self.run_scenario(**arguments)
                self.assertEqual((result["status"], result["code"]), ("error", code))
                self.assertEqual(methods, expected)


class ScenarioOfflineDeviceTests(unittest.TestCase):
    NAMES = {
        "light.strip": "Лента",
        "light.lamp": "Лампа  Light",
        "switch.fan": "Вентилятор",
        "script.evening": "Вечер",
        "scene.movie": "Кино",
        "button.komp_lock": "Блокировка",
    }

    def play(self, states, entries=("light.strip", "light.lamp"), ran="default", label="Блэкаут"):
        steps = [{"catalog": {"entryId": entry, "action": "turn_off", "paramsJson": "{}"}} for entry in entries]
        other = {"id": "scn-other", "label": "Другой", "steps": [{"catalog": {"entryId": "light.other"}}]}
        rows = [other, {"id": "scn-1", "label": label, "steps": [*steps, {"delay": {"seconds": 1}}]}]
        home = Home(
            SCRIPTS,
            {"input_text.scheduler_endpoint": "http://192.0.2.1:8080", "light.other": "unavailable", **states},
            {entity: {"friendly_name": name} for entity, name in self.NAMES.items()},
        )
        home.responses["rest_command.scenario_rpc"] = {"status": 200, "content": {"scenarios": rows}}

        def next_answer(data: dict) -> None:
            if data["method"] == "ListScenarios":
                home.responses["rest_command.scenario_rpc"] = {"status": 200} if ran == "default" else ran

        home.effects["rest_command.scenario_rpc"] = next_answer
        return home

    def result(self, *args, **kwargs):
        home = self.play(*args, **kwargs)
        result = home.run_script("scenario_run", {"label": "Блэкаут"})
        self.assertEqual([data["method"] for _, data in home.calls if "method" in data], ["ListScenarios", "RunScenario"])
        return result

    def test_reachable_devices_add_nothing_to_the_result(self):
        self.assertEqual(
            self.result({"light.strip": "on", "light.lamp": "off"}),
            {"status": "ok", "code": "", "label": "Блэкаут"},
        )

    def test_some_offline_devices_are_named_once_and_the_run_is_still_queued(self):
        for state in ("unavailable", "unknown"):
            with self.subTest(state=state):
                self.assertEqual(
                    self.result(
                        {"light.strip": state, "light.lamp": "on"},
                        entries=("light.strip", "light.lamp", "light.strip"),
                    ),
                    {"status": "ok", "code": "", "label": "Блэкаут", "offline": ["Лента"]},
                )

    def test_all_devices_offline_is_not_a_success(self):
        self.assertEqual(
            self.result({"light.strip": "unavailable", "light.lamp": "unavailable"}),
            {"status": "error", "code": "all_offline", "label": "Блэкаут", "offline": ["Лента", "Лампа"]},
        )

    def test_a_refused_run_keeps_its_code_when_devices_are_offline(self):
        states = {"light.strip": "unavailable", "light.lamp": "unavailable"}
        self.assertEqual(self.result(states, ran={"status": 500})["code"], "run_failed")
        self.assertEqual(self.result(states, ran=None)["code"], "run_unconfirmed")

    def test_unknown_is_offline_only_where_the_catalog_says_so(self):
        for entry, offline in (
            ("switch.fan", True),
            ("script.evening", True),
            ("scene.movie", False),
            ("button.komp_lock", False),
            ("toggle.komp_lock", False),
            ("volume.station", False),
            ("action.station_speak", False),
        ):
            with self.subTest(entry=entry):
                result = self.result({entry: "unknown"}, entries=(entry,))
                self.assertEqual(result["code"], "all_offline" if offline else "")
        for entry in ("scene.movie", "button.komp_lock"):
            with self.subTest(entry=entry):
                self.assertEqual(self.result({entry: "unavailable"}, entries=(entry,))["code"], "all_offline")

    def test_an_entry_that_cannot_be_checked_prevents_the_all_offline_claim(self):
        result = self.result({"light.strip": "unavailable"}, entries=("light.strip", "toggle.komp_light"))
        self.assertEqual((result["status"], result["offline"]), ("ok", ["Лента"]))

    def test_a_device_without_a_name_falls_back_to_its_id(self):
        result = self.result({"light.lamp": "on"}, entries=("light.lamp", "light.removed"))
        self.assertEqual(result["offline"], ["light.removed"])

    def test_speech_names_what_is_unreachable(self):
        for intent, label, verb in (
            ("StationWorkMode", "Сел работать", "Включаю"),
            ("StationBlackout", "Блэкаут", "Выключаю"),
        ):
            for strip, lamp, text in (
                ("on", "on", f"{verb} всё освещение в спальне."),
                ("unavailable", "on", f"{verb} остальной свет. Недоступно: Лента."),
                ("unavailable", "unavailable", "Свет недоступен, проверь питание."),
            ):
                with self.subTest(intent=intent, text=text):
                    home = self.play({"light.strip": strip, "light.lamp": lamp}, label=label)
                    self.assertEqual(home.intent(INTENTS[intent]), text)


class ScenarioIntentSpeechTests(unittest.TestCase):
    ROWS = [{"id": "scn-1", "label": "Сел работать"}, {"id": "scn-2", "label": "Блэкаут"}]

    def speak(self, intent, listed="default", ran=None, endpoint="http://192.0.2.1:8080"):
        home = Home(SCRIPTS, {"input_text.scheduler_endpoint": endpoint})
        home.responses["rest_command.scenario_rpc"] = (
            {"status": 200, "content": {"scenarios": self.ROWS}} if listed == "default" else listed
        )

        def next_answer(data: dict) -> None:
            if data["method"] == "ListScenarios":
                home.responses["rest_command.scenario_rpc"] = ran

        home.effects["rest_command.scenario_rpc"] = next_answer
        return home.intent(INTENTS[intent])

    def test_an_accepted_run_is_announced(self):
        accepted = {"status": 200, "content": {}}
        self.assertEqual(self.speak("StationWorkMode", ran=accepted), "Включаю всё освещение в спальне.")
        self.assertEqual(self.speak("StationBlackout", ran=accepted), "Выключаю всё освещение в спальне.")

    def test_a_failed_run_is_never_announced_as_done(self):
        empty = {"status": 200, "content": {"scenarios": []}}
        for arguments, text in (
            ({"endpoint": "unknown"}, "Планировщик не отвечает, свет не изменён."),
            ({"listed": None}, "Планировщик не отвечает, свет не изменён."),
            ({"listed": empty}, None),
            ({"ran": {"status": 500, "content": {}}}, "Не удалось запустить сценарий."),
            ({"ran": None}, "Планировщик не подтвердил запуск. Сценарий мог сработать, проверь свет."),
        ):
            for intent, label in (("StationWorkMode", "Сел работать"), ("StationBlackout", "Блэкаут")):
                with self.subTest(intent=intent, arguments=arguments):
                    self.assertEqual(
                        self.speak(intent, **arguments), text or f"Сценарий «{label}» не найден."
                    )

    def test_a_script_without_an_answer_is_a_failure(self):
        for intent in ("StationWorkMode", "StationBlackout"):
            template = Home(SCRIPTS, {}).env.from_string(INTENTS[intent]["speech"]["text"])
            self.assertEqual(template.render().strip(), "Не удалось запустить сценарий.")


class AlarmRingTests(unittest.TestCase):
    def home(self, **states: str) -> Home:
        return Home(
            SCRIPTS,
            {
                RINGING: "off",
                PLAYER: "playing",
                SPEAKER: "idle",
                "input_boolean.alarm_music_was_playing": "off",
                "input_number.alarm_volume": "0.45",
                "input_number.alarm_previous_volume": "0.3",
                "input_text.alarm_previous_source": "",
                SCHEDULE_ID: "",
                EVENT_ID: "",
                "input_text.scheduler_active_label": "",
                "input_text.scheduler_active_kind": "",
                **states,
            },
            {PLAYER: {"volume_level": 0.2, "source": "Spotify Connect"}},
        )

    def test_a_second_alarm_keeps_what_the_first_one_saved(self):
        home = self.home()
        home.run_script("alarm_start", {"source_id": "first", "event_id": "e1"})
        home.states[PLAYER] = "paused"
        home.run_script("alarm_start", {"source_id": "second", "event_id": "e2"})
        self.assertEqual(home.states[SCHEDULE_ID], "second")
        self.assertEqual(home.states["input_number.alarm_previous_volume"], "0.2")
        self.assertEqual(home.states["input_boolean.alarm_music_was_playing"], "on")

        home.run_script("alarm_stop", {"expected_source_id": "second", "expected_event_id": "e2"})
        self.assertEqual(home.states[RINGING], "off")
        self.assertEqual(home.attributes[PLAYER]["volume_level"], 0.2)
        self.assertIn("media_player.media_play", home.services())

    def test_a_player_without_a_source_does_not_lose_the_saved_volume(self):
        home = self.home()
        home.attributes[PLAYER] = {"volume_level": 0.2}
        home.run_script("alarm_start", {"source_id": "first", "event_id": "e1"})
        home.run_script("alarm_start", {"source_id": "second", "event_id": "e2"})
        self.assertEqual(home.states["input_number.alarm_previous_volume"], "0.2")

    def test_ring_state_survives_a_restart_as_a_whole(self):
        texts = load_yaml(HA / "input_text.yaml")
        numbers = load_yaml(HA / "input_number.yaml")
        for name in (
            "scheduler_active_schedule_id",
            "scheduler_active_event_id",
            "scheduler_active_label",
            "scheduler_active_kind",
            "alarm_previous_source",
        ):
            self.assertNotIn("initial", texts[name], name)
        self.assertNotIn("initial", numbers["alarm_previous_volume"])

    def restarted(self, listing: dict) -> Home:
        home = self.home(**{RINGING: "on", SCHEDULE_ID: "s1", EVENT_ID: "e1",
                            "input_boolean.alarm_music_was_playing": "on"})
        home.responses["script.scheduler_list"] = listing
        action = automation("alarm_recover_after_restart")
        self.assertEqual(action["trigger"], [{"platform": "homeassistant", "event": "start"}])
        home.run(action["condition"] + action["action"], {})
        return home

    @staticmethod
    def listing(schedule_id: str, until: timedelta) -> dict:
        return {
            "status": "ok",
            "schedules": [
                {
                    "id": schedule_id,
                    "activeOccurrenceUnix": str(int(NOW.timestamp())),
                    "activeUntilUnix": str(int((NOW + until).timestamp())),
                }
            ],
        }

    def started(self, home: Home) -> list[str]:
        return [data["entity_id"] for service, data in home.calls if service == "script.turn_on"]

    def test_a_ring_continues_after_a_restart(self):
        for listing in (
            self.listing("s1", timedelta(minutes=5)),
            {"status": "error", "schedules": []},
        ):
            with self.subTest(status=listing["status"]):
                home = self.restarted(listing)
                self.assertEqual(self.started(home), ["script.alarm_ramp", "script.alarm_loop"])
                self.assertEqual(home.states[RINGING], "on")
                home.run_script("alarm_stop", {"expected_source_id": "s1", "expected_event_id": "e1"})
                self.assertEqual(home.states[RINGING], "off")

    def test_a_ring_that_ended_during_the_restart_is_cleared_silently(self):
        for listing in (
            self.listing("s1", timedelta(minutes=-5)),
            self.listing("other", timedelta(minutes=5)),
            {"status": "ok", "schedules": []},
        ):
            with self.subTest(listing=listing):
                home = self.restarted(listing)
                self.assertEqual(self.started(home), [])
                self.assertEqual(home.states[RINGING], "off")
                self.assertEqual(home.states[SCHEDULE_ID], "")
                self.assertNotIn("media_player.media_play", home.services())

    def test_button_automations_ignore_the_event_restored_on_reconnect(self):
        for name, event in (("alarm_button_stop", "action"), ("station_voice_previous", "voice_previous")):
            condition = automation(name)["condition"][0]["value_template"]
            home = self.home()

            def fires(before, event_type=event):
                trigger = State(
                    from_state=before and State(state=before),
                    to_state=State(state="2026-12-23T10:00:00", attributes=State(event_type=event_type)),
                )
                return home.render(condition, {"trigger": trigger})

            with self.subTest(automation=name):
                self.assertTrue(fires("2026-12-23T09:00:00"))
                self.assertTrue(fires("unknown"))
                self.assertFalse(fires("unavailable"))
                self.assertFalse(fires(None))
                self.assertFalse(fires("2026-12-23T09:00:00", "other"))


class RestoredHelperTests(unittest.TestCase):
    def test_choices_of_the_owner_survive_a_restart(self):
        selects = load_yaml(HA / "input_select.yaml")
        for name, first in (("ricardo_voice_profile", "Личный"), ("music_route", "Spotify Connect")):
            self.assertNotIn("initial", selects[name])
            self.assertEqual(selects[name]["options"][0], first)
        self.assertNotIn("initial", load_yaml(HA / "input_number.yaml")["alarm_volume"])


class KompTests(unittest.TestCase):
    def home(self, online: bool, off_age: int | None = None) -> Home:
        off_at = "unknown" if off_age is None else (NOW - timedelta(seconds=off_age)).strftime("%Y-%m-%d %H:%M:%S")
        home = Home(
            SCRIPTS,
            {PC: "on" if online else "off", OFF_AT: off_at, "input_text.komp_ssh_target": "user@host"},
        )
        switch = next(
            entity
            for item in load_yaml(HA / "templates.yaml")
            for entity in item.get("switch", [])
            if entity["unique_id"] == "komp"
        )
        home.effects["switch.turn_on"] = lambda _: home.run(switch["turn_on"], {})
        return home

    def test_turning_off_offers_to_cancel_once(self):
        home = self.home(online=True)
        self.assertEqual(
            home.intent(INTENTS["KompOff"]),
            "Выключу комп через минуту. Скажите «отмени выключение компа», если передумали.",
        )
        self.assertEqual(home.intent(INTENTS["KompOff"]), "Комп уже выключается.")
        self.assertEqual(home.services().count("shell_command.komp_shutdown"), 1)
        self.assertEqual(self.home(online=False).intent(INTENTS["KompOff"]), "Комп уже выключен.")
        self.assertEqual(
            self.home(online=True, off_age=180).intent(INTENTS["KompOff"]),
            "Выключу комп через минуту. Скажите «отмени выключение компа», если передумали.",
        )

    def test_turning_on_cancels_a_shutdown_that_has_not_started(self):
        home = self.home(online=True)
        home.intent(INTENTS["KompOff"])
        self.assertEqual(home.intent(INTENTS["KompOn"]), "Отменил выключение компа.")
        self.assertIn("shell_command.komp_cancel_shutdown", home.services())
        self.assertNotIn("wake_on_lan.send_magic_packet", home.services())
        self.assertNotIn("rest_command.wakegrant_issue", home.services())
        self.assertEqual(home.intent(INTENTS["KompOn"]), "Комп уже включён.")

    def test_turning_on_wakes_a_pc_that_is_off_or_going_off(self):
        for online, off_age in ((False, None), (False, 30), (True, 120)):
            with self.subTest(online=online, off_age=off_age):
                home = self.home(online, off_age)
                self.assertEqual(
                    home.intent(INTENTS["KompOn"]), "Включаю комп. Он загрузится примерно за минуту."
                )
                self.assertEqual(
                    home.services(),
                    ["switch.turn_on", "rest_command.wakegrant_issue", "wake_on_lan.send_magic_packet"],
                )

    def test_a_running_pc_is_left_alone(self):
        for off_age in (None, 600):
            home = self.home(True, off_age)
            self.assertEqual(home.intent(INTENTS["KompOn"]), "Комп уже включён.")
            self.assertEqual(home.calls, [])


class KompLightTests(unittest.TestCase):
    def home(self, online: bool = True, returncode: int | None = 0, **states: str) -> Home:
        home = Home(SCRIPTS, {PC: "on" if online else "off", "input_text.komp_ssh_target": "user@host", **states})
        if returncode is not None:
            for power in ("on", "off"):
                home.responses[f"shell_command.komp_light_{power}"] = {"returncode": returncode}
        return home

    def test_the_command_is_followed_by_a_state_refresh(self):
        for intent, power, text in (
            ("KompLightOn", "on", "Включил подсветку компа."),
            ("KompLightOff", "off", "Выключил подсветку компа."),
        ):
            with self.subTest(intent=intent):
                home = self.home()
                self.assertEqual(home.intent(INTENTS[intent]), text)
                self.assertEqual(
                    home.calls,
                    [
                        ("script.komp_light", {"power": power}),
                        (f"shell_command.komp_light_{power}", {}),
                        ("homeassistant.update_entity", {"entity_id": LIGHT}),
                    ],
                )

    def test_a_failed_command_is_not_reported_as_done(self):
        for returncode in (1, 255, None):
            with self.subTest(returncode=returncode):
                home = self.home(returncode=returncode)
                self.assertEqual(home.intent(INTENTS["KompLightOn"]), "Не удалось включить подсветку компа.")
                self.assertEqual(home.intent(INTENTS["KompLightOff"]), "Не удалось выключить подсветку компа.")
                self.assertEqual(home.services().count("homeassistant.update_entity"), 2)

    def test_a_pc_that_is_off_gets_no_ssh(self):
        for intent in ("KompLightOn", "KompLightOff"):
            home = self.home(online=False)
            self.assertEqual(home.intent(INTENTS[intent]), "Комп выключен.")
            self.assertEqual(home.services(), ["script.komp_light"])

    def test_the_state_question_is_honest_about_an_unknown_state(self):
        for online, state, text in (
            (True, "on", "Подсветка компа включена."),
            (True, "off", "Подсветка компа выключена."),
            (True, "unknown", "Не удалось узнать состояние подсветки компа."),
            (False, "on", "Комп выключен."),
        ):
            with self.subTest(online=online, state=state):
                home = self.home(online=online, **{LIGHT: state})
                self.assertEqual(home.intent(INTENTS["KompLightStatus"]), text)
                self.assertEqual(home.calls, [])


class NoteDeleteTests(unittest.TestCase):
    def delete(self, query: str, *summaries: str) -> tuple[str, list[str]]:
        home = Home(SCRIPTS, {})
        home.responses["todo.get_items"] = {
            "todo.notes": {
                "items": [
                    {"uid": f"uid-{index}", "summary": summary, "description": "note"}
                    for index, summary in enumerate(summaries)
                ]
            }
        }
        text = home.intent(INTENTS["StationNoteDelete"], {"query": query})
        listed = next(data for service, data in home.calls if service == "todo.get_items")
        self.assertEqual(listed["status"], "needs_action")
        return text, [data["item"] for service, data in home.calls if service == "todo.remove_item"]

    def test_a_single_match_is_deleted_and_named(self):
        self.assertEqual(
            self.delete("молоко", "Купить молоко", "Позвонить"), ("Заметка «Купить молоко» удалена.", ["uid-0"])
        )

    def test_nothing_is_reported_as_deleted_without_a_match(self):
        self.assertEqual(self.delete("хлеб", "Купить молоко"), ("Такой заметки нет.", []))

    def test_several_matches_delete_nothing(self):
        text, removed = self.delete("молоко", "Купить молоко", "Вернуть молоко")
        self.assertEqual(removed, [])
        self.assertEqual(
            text,
            "Подходят несколько заметок: Купить молоко; Вернуть молоко. Скажите точнее, какую удалить.",
        )

    def test_an_exact_text_wins_over_partial_matches(self):
        self.assertEqual(self.delete("молоко", "Купить молоко", "Молоко")[1], ["uid-1"])


class TimeRouteTests(unittest.TestCase):
    INTENT_SLOTS = {
        "StationTimeRouteAlarm": ({"command": "поставь"}, "поставь будильник"),
        "StationTimeRouteTimer": ({"command": "поставь"}, "поставь таймер"),
        "StationTimeRouteReminder": ({"command": "создай"}, "создай напоминание"),
        "StationTimeRouteWake": ({"time_phrase": "утром"}, "разбуди меня утром"),
        "StationTimeRouteRemind": ({"time_phrase": "позвонить"}, "напомни мне позвонить"),
    }

    def ask(self, intent: str, slots: dict, speech: str, asks: bool, satellite: str) -> tuple[str, Home]:
        home = Home(SCRIPTS, {SATELLITE: satellite})
        home.background = True
        home.responses["conversation.process"] = {
            "response": {"speech": {"plain": {"speech": speech}}},
            "conversation_id": "c1",
            "continue_conversation": asks,
        }
        return home.intent(INTENTS[intent], slots), home

    def test_a_question_reopens_the_microphone(self):
        for intent, (slots, text) in self.INTENT_SLOTS.items():
            with self.subTest(intent=intent):
                spoken, home = self.ask(intent, slots, "На какое время?", True, "processing")
                self.assertEqual(spoken, "")
                calls = dict(home.calls)
                self.assertEqual(calls["conversation.process"]["text"], text)
                question = calls["assist_satellite.start_conversation"]
                self.assertEqual(question["entity_id"], SATELLITE)
                self.assertEqual(question["start_message"], "На какое время?")
                self.assertIn(text, question["extra_system_prompt"])

    def test_a_statement_is_spoken_by_the_intent(self):
        spoken, home = self.ask("StationTimeRouteAlarm", {"command": "поставь"}, "Готово.", False, "processing")
        self.assertEqual(spoken, "Готово.")
        self.assertNotIn("assist_satellite.start_conversation", home.services())

    def test_a_text_request_never_makes_the_station_speak(self):
        spoken, home = self.ask("StationTimeRouteAlarm", {"command": "поставь"}, "На какое время?", True, "idle")
        self.assertEqual(spoken, "На какое время?")
        self.assertNotIn("assist_satellite.start_conversation", home.services())


class VolumeTests(unittest.TestCase):
    ROUTE = "input_select.music_route"

    def set_volume(self, route: str = "Music Assistant", **slots):
        home = Home(SCRIPTS, {self.ROUTE: route}, {PLAYER: {"volume_level": 0.2}})
        home.responses["rest_command.spotify_token"] = {"status": 200, "content": {"access_token": "token"}}
        speech = home.intent(INTENTS["StationVolumeSet"], slots)
        return speech, home

    def test_a_percent_is_set_and_spoken_as_said(self):
        for percent, speech in (
            (0, "Громкость 0 процентов"),
            (5, "Громкость 5 процентов"),
            (11, "Громкость 11 процентов"),
            (21, "Громкость 21 процент"),
            (33.0, "Громкость 33 процента"),
            (100, "Громкость 100 процентов"),
        ):
            with self.subTest(percent=percent):
                spoken, home = self.set_volume(percent=percent)
                self.assertEqual(spoken, speech)
                self.assertAlmostEqual(home.attributes[PLAYER]["volume_level"], percent / 100)

    def test_a_level_is_a_tenth_of_the_scale(self):
        spoken, home = self.set_volume(level="4")
        self.assertEqual(spoken, "Громкость 4")
        self.assertAlmostEqual(home.attributes[PLAYER]["volume_level"], 0.4)

    def test_spotify_gets_the_same_percent(self):
        _, home = self.set_volume("Spotify Connect", percent=25)
        self.assertIn(
            ("rest_command.spotify_volume", {"access_token": "token", "volume_percent": 25}), home.calls
        )

    def test_a_newer_volume_replaces_one_that_waits_for_spotify(self):
        self.assertEqual(SCRIPTS["spotify_connect_set_volume"]["mode"], "restart")


class MusicResultTests(unittest.TestCase):
    def home(self, starts: bool) -> Home:
        home = Home(SCRIPTS, {PLAYER: "idle"})
        home.responses["media_player.browse_media"] = {PLAYER: {"children": [{"title": "song"}]}}
        home.responses["rest_command.spotify_token"] = {"status": 200, "content": {"access_token": "token"}}
        if starts:
            home.effects["music_assistant.play_media"] = lambda data: home.states.update({PLAYER: "playing"})
        return home

    def test_favorites_are_announced_only_when_they_play(self):
        for starts, result in ((True, "ma_ok"), (False, "ma_fail")):
            with self.subTest(starts=starts):
                outcome = self.home(starts).run_script("music_play_favorites", {"route": "ma"})
                self.assertEqual(outcome["result"], result)
        spoken = INTENTS["StationPlayFavorites"]["speech"]["text"]
        rendered = Home({}, {}).env.from_string(spoken).render(action_response={"result": "ma_fail"})
        self.assertIn("Не удалось", rendered)

    def test_a_track_is_announced_only_when_it_plays(self):
        for starts, status in ((True, "ok"), (False, "play_error")):
            with self.subTest(starts=starts):
                outcome = self.home(starts).run_script(
                    "music_play_uri", {"uri": "library://track/1", "media_type": "track", "route": "ma"}
                )
                self.assertEqual(outcome["status"], status)

    def test_every_success_status_of_spotify_counts(self):
        for status in (200, 202, 204):
            with self.subTest(status=status):
                home = self.home(False)
                home.responses["rest_command.spotify_play_liked"] = {"status": status}
                home.responses["rest_command.spotify_play_track"] = {"status": status}
                self.assertEqual(home.run_script("spotify_connect_play_liked")["result"], "connect_ok")
                outcome = home.run_script("music_play_uri", {"uri": "spotify:track:1", "media_type": "track"})
                self.assertEqual(outcome["status"], "ok")

    def test_only_saved_candidates_can_be_chosen(self):
        sentences = load_yaml(HA / "custom_sentences" / "ru" / "station_music.yaml")
        saved = {str(index) for index in (1, 2)}
        self.assertEqual({item["out"] for item in sentences["lists"]["index"]["values"]}, saved)


class SecretsTests(unittest.TestCase):
    def test_the_readme_lists_every_secret_the_configuration_needs(self):
        used = {
            name
            for path in HA.rglob("*.yaml")
            for name in re.findall(r"!secret\s+([a-z0-9_]+)", path.read_text(encoding="utf-8"))
        }
        readme = (HA / "README.md").read_text(encoding="utf-8")
        block = readme.split("`secrets.yaml` (never committed):", 1)[1].split("```")[1]
        self.assertEqual(set(re.findall(r"(?m)^([a-z0-9_]+):", block)), used)


class WatchdogTests(unittest.TestCase):
    def test_the_watchdog_outlasts_the_longest_allowed_speech(self):
        trigger = automation("assist_satellite_responding_watchdog")["trigger"][0]
        hours, minutes, seconds = (int(part) for part in trigger["for"].split(":"))
        slowest_characters_per_second = 8
        self.assertGreater(hours * 3600 + minutes * 60 + seconds, 500 / slowest_characters_per_second)


if __name__ == "__main__":
    unittest.main(verbosity=2)
