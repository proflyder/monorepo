#!/usr/bin/env python3
from __future__ import annotations

import json
import re
import unittest
from datetime import datetime, timedelta
from pathlib import Path
from zoneinfo import ZoneInfo

import yaml
from jinja2.nativetypes import NativeEnvironment

ROOT = Path(__file__).resolve().parents[3]
HA = ROOT / "projects" / "home-assistant" / "ha-voice"


class UniqueKeyLoader(yaml.SafeLoader):
    def construct_mapping(self, node, deep=False):
        mapping = {}
        for key_node, value_node in node.value:
            key = self.construct_object(key_node, deep=deep)
            if key in mapping:
                raise yaml.constructor.ConstructorError(
                    "while constructing a mapping",
                    node.start_mark,
                    f"found duplicate key {key!r}",
                    key_node.start_mark,
                )
            mapping[key] = self.construct_object(value_node, deep=deep)
        return mapping


UniqueKeyLoader.add_constructor("!secret", lambda loader, node: "__SECRET__")
UniqueKeyLoader.add_constructor("!include", lambda loader, node: ["__INCLUDE__"])


def load(path: Path):
    return yaml.load(path.read_text(encoding="utf-8"), Loader=UniqueKeyLoader)


SCRIPTS = load(HA / "scripts.yaml")
INTENTS = load(HA / "intent_scripts.yaml")
AUTOMATIONS = load(HA / "automations.yaml")
REST = load(HA / "rest_commands.yaml")
INPUT_TEXT = load(HA / "input_text.yaml")
DASHBOARD = load(HA / "schedules_dashboard.yaml")
SENTENCES = yaml.safe_load(
    (HA / "custom_sentences" / "ru" / "station_alarm.yaml").read_text(encoding="utf-8")
)

NOW = datetime(2026, 10, 29, 6, 0, 0, tzinfo=ZoneInfo("Asia/Almaty"))


def _timestamp_custom(value, fmt="%Y-%m-%d", local=True, default=""):
    try:
        tz = NOW.tzinfo if local else None
        return datetime.fromtimestamp(int(float(value)), tz=tz).strftime(fmt)
    except (TypeError, ValueError, OSError):
        return default


def _from_json(value, default=None):
    try:
        return json.loads(value)
    except (TypeError, ValueError, json.JSONDecodeError):
        return default


def _bool_filter(value, default=False):
    if isinstance(value, bool):
        return value
    if value is None:
        return default
    if isinstance(value, str):
        lowered = value.strip().lower()
        if lowered in ("1", "true", "yes", "on"):
            return True
        if lowered in ("0", "false", "no", "off", ""):
            return False
        return default
    return bool(value)


ENV = NativeEnvironment()
ENV.filters.update(
    timestamp_custom=_timestamp_custom,
    to_json=lambda value: json.dumps(value, ensure_ascii=False, separators=(",", ":")),
    from_json=_from_json,
    bool=_bool_filter,
    regex_replace=lambda value, find, repl="", ignorecase=False: re.sub(
        find, repl, str(value), flags=re.I if ignorecase else 0
    ),
)
ENV.globals.update(now=lambda: NOW, timedelta=timedelta)


class _Context:
    def __init__(self, context_id="ctx-test-1"):
        self.id = context_id


BASE_CONTEXT = {
    "context": _Context(),
    "states": lambda entity_id: "",
    "is_state": lambda entity_id, state: False,
    "as_timestamp": lambda value: 0,
    "as_datetime": lambda value: NOW,
}


def render(template, context):
    return ENV.from_string(str(template)).render(**context)


def render_variables(script, wanted: str, context: dict) -> dict:
    for step in script["sequence"]:
        variables = step.get("variables")
        if not isinstance(variables, dict) or wanted not in variables:
            continue
        rendered = dict(context)
        for name, value in variables.items():
            rendered[name] = render(value, rendered) if isinstance(value, str) else value
        return rendered
    raise KeyError(f"{wanted} not found")


def render_first_variables(script, marker: str, context: dict) -> dict:
    for step in script["sequence"]:
        variables = step.get("variables") or {}
        if marker in variables:
            rendered = dict(context)
            for name, value in variables.items():
                rendered[name] = render(value, rendered) if isinstance(value, str) else value
            return rendered
    raise KeyError(marker)


def render_alarm_stop_result(context: dict):
    script = SCRIPTS["schedule_alarm_stop"]
    outcome = find_variable_template(script, "stop_outcome")
    guard = find_variable_template(script, "stop_expired_local_ok")
    result = find_variable_template(script, "stop_result", "исполнитель не подтвердил")
    if outcome is None or guard is None or result is None:
        raise KeyError("alarm stop templates")
    rendered = dict(context)
    rendered["stop_outcome"] = render(outcome, rendered)
    rendered["stop_expired_local_ok"] = render(guard, rendered)
    return rendered, render(result, rendered)


def services(value):
    out = []
    if isinstance(value, dict):
        if isinstance(value.get("service"), str):
            out.append(value["service"])
        for nested in value.values():
            out.extend(services(nested))
    elif isinstance(value, list):
        for nested in value:
            out.extend(services(nested))
    return out


def dump(value) -> str:
    return yaml.safe_dump(value, allow_unicode=True)


def find_variable_template(value, name: str, needle: str = ""):
    if isinstance(value, dict):
        variables = value.get("variables")
        if isinstance(variables, dict) and name in variables and needle in str(variables[name]):
            return variables[name]
        for nested in value.values():
            found = find_variable_template(nested, name, needle)
            if found is not None:
                return found
    elif isinstance(value, list):
        for nested in value:
            found = find_variable_template(nested, name, needle)
            if found is not None:
                return found
    return None


class RestTransportTests(unittest.TestCase):
    def test_connect_command_uses_secret_bearer_and_rpc_path(self):
        command = REST["scheduler_rpc"]
        self.assertEqual(command["method"], "POST")
        self.assertIn("/home.v1.SchedulerService/{{ method }}", command["url"])
        self.assertIn("input_text.scheduler_endpoint", command["url"])
        self.assertEqual(command["headers"]["Authorization"], "__SECRET__")
        self.assertIn("payload_json", command["payload"])
        self.assertEqual(command["timeout"], 10)

    def test_no_endpoint_or_token_is_embedded_in_scripts_or_speech(self):
        text = dump(SCRIPTS)
        self.assertNotIn("scheduler_bearer", text)
        self.assertNotIn("Bearer ", text)
        self.assertIn("input_text.scheduler_endpoint", text)
        self.assertNotIn("http://192.0.2.10:8098/ricardo", text)

    def test_scheduler_endpoint_initial_comes_from_secret(self):
        self.assertEqual(INPUT_TEXT["scheduler_endpoint"]["initial"], "__SECRET__")
        readme = (HA / "README.md").read_text(encoding="utf-8")
        self.assertIn("scheduler_endpoint: \"http://<scheduler-node>:30098\"", readme)

    def test_endpoint_and_active_occurrence_helpers_are_declared(self):
        for name in (
            "scheduler_endpoint",
            "scheduler_active_schedule_id",
            "scheduler_active_event_id",
            "scheduler_active_label",
            "scheduler_active_kind",
        ):
            self.assertIn(name, INPUT_TEXT)

    def test_rpc_helper_normalizes_success_and_connect_error(self):
        success = render_first_variables(
            SCRIPTS["scheduler_rpc"],
            "rpc_parsed",
            {
                **BASE_CONTEXT,
                "rpc_http": {
                    "status": 200,
                    "content": '{"schedules":[{"id":"s1","label":"Работа","nextDueUnix":"1761700000"}]}',
                },
            },
        )
        self.assertIsInstance(success["rpc_parsed"], dict)
        for step in SCRIPTS["scheduler_rpc"]["sequence"]:
            variables = step.get("variables") or {}
            for name, value in variables.items():
                if name in {"rpc_code", "rpc_message", "rpc_ok", "rpc_error_text", "rpc_result"}:
                    success[name] = render(value, success)
        self.assertEqual(success["rpc_result"]["status"], "ok")
        self.assertEqual(success["rpc_result"]["data"]["schedules"][0]["id"], "s1")

        failure = render_first_variables(
            SCRIPTS["scheduler_rpc"],
            "rpc_parsed",
            {
                **BASE_CONTEXT,
                "rpc_http": {
                    "status": 401,
                    "content": '{"code":"unauthenticated","message":"bad token"}',
                },
            },
        )
        for step in SCRIPTS["scheduler_rpc"]["sequence"]:
            variables = step.get("variables") or {}
            for name, value in variables.items():
                if name in {"rpc_code", "rpc_message", "rpc_ok", "rpc_error_text", "rpc_result"}:
                    failure[name] = render(value, failure)
        self.assertEqual(failure["rpc_result"]["status"], "error")
        self.assertEqual(failure["rpc_result"]["error_text"], "Планировщик отклонил доступ.")
        self.assertNotIn("bad token", failure["rpc_result"]["error_text"])

    def test_empty_success_response_is_an_empty_list_not_an_error(self):
        context = {**BASE_CONTEXT, "rpc_http": {"status": 200, "content": "{}"}}
        rendered = render_first_variables(SCRIPTS["scheduler_rpc"], "rpc_parsed", context)
        for step in SCRIPTS["scheduler_rpc"]["sequence"]:
            variables = step.get("variables") or {}
            for name, value in variables.items():
                if name in {"rpc_code", "rpc_message", "rpc_ok", "rpc_error_text", "rpc_result"}:
                    rendered[name] = render(value, rendered)
        self.assertEqual(rendered["rpc_result"]["status"], "ok")
        self.assertEqual(rendered["rpc_result"]["data"], {})

    def test_malformed_truncated_array_and_empty_bodies_are_protocol_errors(self):
        for content in ("{bad", '{"schedules": [', "[]", "", "   ", "<html>ok</html>"):
            with self.subTest(content=content):
                context = {**BASE_CONTEXT, "rpc_http": {"status": 200, "content": content}}
                rendered = render_first_variables(SCRIPTS["scheduler_rpc"], "rpc_parsed", context)
                for step in SCRIPTS["scheduler_rpc"]["sequence"]:
                    variables = step.get("variables") or {}
                    for name, value in variables.items():
                        if name in {"rpc_code", "rpc_message", "rpc_ok", "rpc_error_text", "rpc_result"}:
                            rendered[name] = render(value, rendered)
                self.assertEqual(rendered["rpc_result"]["status"], "error")
                self.assertIn("некорректный ответ", rendered["rpc_result"]["error_text"])
                self.assertEqual(rendered["rpc_result"]["data"], {})


class RequestContractTests(unittest.TestCase):

    def test_no_template_uses_a_range_above_ha_sandbox_limit(self):
        for value in re.findall(r"range\(\s*0\s*,\s*(\d+)\s*\)", dump(SCRIPTS)):
            self.assertLessEqual(int(value), 100000)


class SpeechTruthTests(unittest.TestCase):
    def test_stop_and_snooze_use_scheduler_scripts(self):
        stop = dump(INTENTS["StationAlarmStop"])
        self.assertIn("script.schedule_alarm_stop", stop)
        self.assertIn("media_player.media_stop", stop)
        snooze = dump(INTENTS["StationAlarmSnooze"])
        self.assertIn("script.schedule_alarm_snooze", snooze)
        for name in ("schedule_alarm_stop", "schedule_alarm_snooze"):
            self.assertIn(
                "script.scheduler_confirm_ring_stopped",
                dump(SCRIPTS[name]),
                name,
            )
        self.assertIn("SnoozeSchedule", dump(SCRIPTS["schedule_alarm_snooze"]))
        self.assertIn("StopSchedule", dump(SCRIPTS["schedule_alarm_stop"]))
        self.assertNotIn("script.alarm_snooze", dump(INTENTS["StationAlarmSnooze"]))
        self.assertNotIn("script.alarm_snooze", dump(SCRIPTS["schedule_alarm_snooze"]))
        confirm = dump(SCRIPTS["scheduler_confirm_ring_stopped"])
        self.assertIn("wait_template", confirm)
        self.assertIn("script.alarm_stop", confirm)
        self.assertIn("confirm_same_source", confirm)

    def test_snooze_lost_response_does_not_claim_repeat_was_not_scheduled(self):
        template = find_variable_template(
            SCRIPTS["schedule_alarm_snooze"],
            "snooze_result",
            "Звонок остановлен локально. Перенос",
        )
        self.assertIsNotNone(template)
        result = render(
            template,
            {
                **BASE_CONTEXT,
                "snooze_outcome": "local",
                "snooze_rpc": {
                    "status": "error",
                    "code": "unavailable",
                    "error_text": "Планировщик не отвечает.",
                },
            },
        )
        self.assertEqual(result["status"], "error")
        self.assertIn("Звонок остановлен локально", result["text"])
        self.assertIn("Перенос не подтверждён", result["text"])
        self.assertNotIn("не запланирован", result["text"])

        no_local = render(
            template,
            {
                **BASE_CONTEXT,
                "snooze_outcome": "executor",
                "snooze_rpc": {
                    "status": "error",
                    "code": "unavailable",
                    "error_text": "Планировщик не отвечает.",
                },
            },
        )
        self.assertIn("Перенос не подтверждён", no_local["text"])
        self.assertNotIn("Звонок остановлен", no_local["text"])

    def test_snooze_success_with_unconfirmed_executor_reports_local_stop(self):
        template = find_variable_template(
            SCRIPTS["schedule_alarm_snooze"],
            "snooze_result",
            "Будильник отложен. Звонок остановлен локально",
        )
        self.assertIsNotNone(template)
        result = render(
            template,
            {
                **BASE_CONTEXT,
                "snooze_outcome": "local",
                "snooze_rpc": {"status": "ok", "code": "", "error_text": ""},
            },
        )
        self.assertEqual(result["status"], "ok")
        self.assertIn("Будильник отложен", result["text"])
        self.assertIn("Звонок остановлен локально", result["text"])

    def test_stop_captures_ringing_before_api_and_survives_state_change(self):
        actions = INTENTS["StationAlarmStop"]["action"]
        capture = actions[0]["variables"]["was_ringing"]
        self.assertEqual(actions[1]["service"], "script.schedule_alarm_stop")
        was_ringing = render(
            capture,
            {
                **BASE_CONTEXT,
                "is_state": lambda entity_id, state: entity_id == "input_boolean.alarm_ringing"
                and state == "on",
            },
        )
        self.assertIs(was_ringing, True)

        choose = next(action["choose"] for action in actions if "choose" in action)
        music_branch = choose[0]["conditions"][0]["value_template"]
        self.assertIn("not was_ringing", music_branch)
        self.assertIn("not_found", music_branch)

        after_fast_stop = {
            **BASE_CONTEXT,
            "was_ringing": was_ringing,
            "was_music_playing": True,
            "stop_result": {"status": "ok"},
            "is_state": lambda entity_id, state: False,
        }
        self.assertFalse(render(music_branch, after_fast_stop))

        after_music_only = {
            **BASE_CONTEXT,
            "was_ringing": False,
            "was_music_playing": True,
            "stop_result": {"status": "not_found"},
            "is_state": lambda entity_id, state: False,
        }
        self.assertTrue(render(music_branch, after_music_only))
        station_result = next(
            action["variables"]["station_stop_result"]
            for action in actions
            if "variables" in action and "station_stop_result" in action["variables"]
        )
        self.assertEqual(render(station_result, after_music_only)["text"], "Останавливаю музыку.")

    def test_transport_timeout_uses_same_source_guard_and_acknowledges_local_stop(self):
        script = dump(SCRIPTS["schedule_alarm_stop"])
        self.assertIn("scheduler_confirm_ring_stopped", script)
        self.assertNotIn("stop_rpc.http_status", script)
        template = find_variable_template(
            SCRIPTS["schedule_alarm_stop"], "stop_result", "исполнитель не подтвердил"
        )
        self.assertIsNotNone(template)
        local = render(
            template,
            {
                **BASE_CONTEXT,
                "stop_rpc": {"status": "error", "http_status": 0, "error_text": "Планировщик недоступен."},
                "stop_outcome": "local",
            },
        )
        self.assertIn("Звонок остановлен локально", local["text"])
        self.assertNotIn("не подтверждён", local["text"])

        other = render(
            template,
            {
                **BASE_CONTEXT,
                "stop_rpc": {"status": "error", "http_status": 0, "error_text": "Планировщик недоступен."},
                "stop_outcome": "other",
            },
        )
        self.assertIn("другой звонок", other["text"])
        self.assertNotIn("Звонок остановлен локально", other["text"])

    def test_transport_timeout_marker_change_does_not_silence_newer_alarm(self):
        same_source = find_variable_template(
            SCRIPTS["scheduler_confirm_ring_stopped"], "confirm_same_source"
        )
        self.assertFalse(
            render(
                same_source,
                {
                    **BASE_CONTEXT,
                    "confirm_schedule_id": "A",
                    "confirm_event_id": "eA",
                    "is_state": lambda entity_id, state: entity_id == "input_boolean.alarm_ringing"
                    and state == "on",
                    "states": lambda entity_id: {
                        "input_text.scheduler_active_schedule_id": "B",
                        "input_text.scheduler_active_event_id": "eB",
                    }.get(entity_id, ""),
                },
            )
        )

    def test_transport_down_snooze_uses_same_source_outcome_for_speech(self):
        script = dump(SCRIPTS["schedule_alarm_snooze"])
        self.assertIn("scheduler_confirm_ring_stopped", script)
        self.assertNotIn("snooze_rpc.http_status", script)
        template = find_variable_template(
            SCRIPTS["schedule_alarm_snooze"], "snooze_result", "Будильник отложен"
        )
        self.assertIsNotNone(template)
        local = render(
            template,
            {
                **BASE_CONTEXT,
                "snooze_rpc": {"status": "error", "http_status": 0, "error_text": "Планировщик недоступен."},
                "snooze_outcome": "local",
            },
        )
        self.assertIn("Звонок остановлен локально", local["text"])
        self.assertIn("Перенос не подтверждён", local["text"])
        other = render(
            template,
            {
                **BASE_CONTEXT,
                "snooze_rpc": {"status": "error", "http_status": 0, "error_text": "Планировщик недоступен."},
                "snooze_outcome": "other",
            },
        )
        self.assertIn("другой звонок", other["text"])
        self.assertNotIn("Звонок остановлен локально", other["text"])

    def test_stop_success_but_ringing_stays_on_uses_same_source_local_stop(self):
        confirm = SCRIPTS["scheduler_confirm_ring_stopped"]
        confirm_dump = dump(confirm)
        self.assertIn("wait_template", confirm_dump)
        self.assertIn("script.alarm_stop", confirm_dump)
        same_source = find_variable_template(confirm, "confirm_same_source")
        self.assertIsNotNone(same_source)
        self.assertTrue(
            render(
                same_source,
                {
                    **BASE_CONTEXT,
                    "confirm_schedule_id": "s1",
                    "confirm_event_id": "e1",
                    "is_state": lambda entity_id, state: entity_id == "input_boolean.alarm_ringing"
                    and state == "on",
                    "states": lambda entity_id: {
                        "input_text.scheduler_active_schedule_id": "s1",
                        "input_text.scheduler_active_event_id": "e1",
                    }.get(entity_id, ""),
                },
            )
        )
        self.assertFalse(
            render(
                same_source,
                {
                    **BASE_CONTEXT,
                    "confirm_schedule_id": "s1",
                    "confirm_event_id": "e1",
                    "is_state": lambda entity_id, state: entity_id == "input_boolean.alarm_ringing"
                    and state == "on",
                    "states": lambda entity_id: {
                        "input_text.scheduler_active_schedule_id": "s2",
                        "input_text.scheduler_active_event_id": "e2",
                    }.get(entity_id, ""),
                },
            )
        )
        result_template = find_variable_template(
            SCRIPTS["schedule_alarm_stop"], "stop_result", "исполнитель не подтвердил"
        )
        self.assertIsNotNone(result_template)
        result = render(
            result_template,
            {
                **BASE_CONTEXT,
                "stop_rpc": {"status": "ok", "code": "", "error_text": ""},
                "stop_outcome": "local",
            },
        )
        self.assertEqual(result["status"], "ok")
        self.assertIn("Звонок остановлен локально", result["text"])
        self.assertNotIn("Останавливаю.", result["text"])

    def test_expired_scheduler_window_with_same_confirmed_local_stop_is_success(self):
        stop = SCRIPTS["schedule_alarm_stop"]
        first_variables = stop["sequence"][0]["variables"]
        self.assertIn("scheduler_active_schedule_id", first_variables["stop_captured_schedule_id"])
        self.assertIn("scheduler_active_event_id", first_variables["stop_captured_event_id"])

        context = {
            **BASE_CONTEXT,
            "stop_active": {"status": "ok", "id": "s1"},
            "stop_captured_schedule_id": "s1",
            "stop_captured_event_id": "e1",
            "stop_confirm": {"outcome": "local"},
            "stop_rpc": {
                "status": "error",
                "code": "failed_precondition",
                "error_text": "Это действие сейчас недоступно.",
            },
        }
        rendered, result = render_alarm_stop_result(context)
        self.assertTrue(rendered["stop_expired_local_ok"])
        self.assertEqual(result, {"status": "ok", "text": "Останавливаю."})
        self.assertNotIn("недоступно", result["text"])

    def test_expired_window_never_claims_newer_or_unconfirmed_occurrence(self):
        base = {
            **BASE_CONTEXT,
            "stop_active": {"status": "ok", "id": "s1"},
            "stop_captured_schedule_id": "s1",
            "stop_captured_event_id": "e1",
            "stop_rpc": {
                "status": "error",
                "code": "failed_precondition",
                "error_text": "Это действие сейчас недоступно.",
            },
        }

        changed, changed_result = render_alarm_stop_result(
            {**base, "stop_confirm": {"outcome": "other"}}
        )
        self.assertFalse(changed["stop_expired_local_ok"])
        self.assertEqual(changed_result["status"], "error")
        self.assertIn("другой звонок", changed_result["text"])

        no_event, no_event_result = render_alarm_stop_result(
            {
                **base,
                "stop_captured_event_id": "",
                "stop_confirm": {"outcome": "local"},
            }
        )
        self.assertFalse(no_event["stop_expired_local_ok"])
        self.assertEqual(no_event_result["status"], "error")

        for code in ("unavailable", "unauthenticated"):
            failed, failed_result = render_alarm_stop_result(
                {
                    **base,
                    "stop_confirm": {"outcome": "local"},
                    "stop_rpc": {
                        "status": "error",
                        "code": code,
                        "error_text": "Планировщик не отвечает.",
                    },
                }
            )
            self.assertFalse(failed["stop_expired_local_ok"])
            self.assertEqual(failed_result["status"], "error")
            self.assertIn("Звонок остановлен локально", failed_result["text"])

    def test_active_and_idempotent_stop_still_answer_success(self):
        for outcome in ("executor", "not_ringing"):
            rendered, result = render_alarm_stop_result(
                {
                    **BASE_CONTEXT,
                    "stop_active": {"status": "ok", "id": "s1"},
                    "stop_captured_schedule_id": "s1",
                    "stop_captured_event_id": "e1",
                    "stop_confirm": {"outcome": outcome},
                    "stop_rpc": {"status": "ok", "code": "", "error_text": ""},
                }
            )
            self.assertFalse(rendered["stop_expired_local_ok"])
            self.assertEqual(result, {"status": "ok", "text": "Останавливаю."})


class AlarmStopIdentityGuardTests(unittest.TestCase):

    ORDER = [
        "stop_expected_source",
        "stop_expected_event",
        "stop_ringing_now",
        "stop_stored_source",
        "stop_stored_event",
        "stop_identity_required",
        "stop_identity_match",
        "stop_identity_known",
        "stop_identity_unproven",
        "stop_identity_noop",
        "stop_identity_skip",
        "stop_identity_reason",
    ]

    def render_guard(self, *, expected_source="", expected_event="", ringing=False,
                     stored_source="", stored_event=""):
        script = SCRIPTS["alarm_stop"]
        variables = script["sequence"][0]["variables"]
        for name in self.ORDER:
            self.assertIn(name, variables, f"alarm_stop guard variable {name}")

        def states(entity_id):
            return {
                "input_text.scheduler_active_schedule_id": stored_source,
                "input_text.scheduler_active_event_id": stored_event,
            }.get(entity_id, "")

        def is_state(entity_id, want):
            return entity_id == "input_boolean.alarm_ringing" and ringing == (want == "on")

        rendered = {
            **BASE_CONTEXT,
            "states": states,
            "is_state": is_state,
            "expected_source_id": expected_source,
            "expected_event_id": expected_event,
        }
        for name in self.ORDER:
            rendered[name] = render(variables[name], rendered)
        return rendered

    def test_declares_expected_identity_fields(self):
        fields = SCRIPTS["alarm_stop"]["fields"]
        self.assertIn("expected_source_id", fields)
        self.assertIn("expected_event_id", fields)
        self.assertEqual(fields["expected_source_id"].get("default", ""), "")
        self.assertEqual(fields["expected_event_id"].get("default", ""), "")

    def test_guard_runs_before_any_audio_side_effect(self):
        sequence = SCRIPTS["alarm_stop"]["sequence"]
        self.assertIn("stop_identity_skip", sequence[0]["variables"])
        guard = sequence[1]
        rendered = json.dumps(guard, ensure_ascii=False)
        self.assertIn("stop_identity_skip", rendered)
        self.assertTrue(any(isinstance(step, dict) and "stop" in step for step in guard["then"]))
        self.assertEqual(sequence[2]["service"], "input_boolean.turn_off")

    def test_matching_fire_identity_allows_the_stop(self):
        rendered = self.render_guard(
            expected_source="s1", expected_event="e1",
            stored_source="s1", stored_event="e1", ringing=True,
        )
        self.assertFalse(rendered["stop_identity_unproven"])
        self.assertFalse(rendered["stop_identity_skip"])
        self.assertEqual(rendered["stop_identity_reason"], "")

    def test_stale_occurrence_is_never_silenced(self):
        rendered = self.render_guard(
            expected_source="s1", expected_event="e1",
            stored_source="s1", stored_event="e2", ringing=True,
        )
        self.assertTrue(rendered["stop_identity_unproven"])
        self.assertTrue(rendered["stop_identity_skip"])
        self.assertEqual(rendered["stop_identity_reason"], "stale_occurrence")

    def test_unknown_ringing_identity_fails_closed(self):
        for stored_source, stored_event in (("", ""), ("s1", ""), ("", "e1")):
            with self.subTest(stored_source=stored_source, stored_event=stored_event):
                rendered = self.render_guard(
                    expected_source="s1", expected_event="e1",
                    stored_source=stored_source, stored_event=stored_event,
                    ringing=True,
                )
                self.assertTrue(rendered["stop_identity_unproven"])
                self.assertTrue(rendered["stop_identity_skip"])
                self.assertEqual(rendered["stop_identity_reason"], "unknown_active_identity")

    def test_expected_stop_after_ring_ends_skips_all_side_effects(self):
        script = SCRIPTS["alarm_stop"]
        for stored_source, stored_event in (("s1", "e1"), ("", ""), ("s1", "e2")):
            with self.subTest(stored_source=stored_source, stored_event=stored_event):
                rendered = self.render_guard(
                    expected_source="s1", expected_event="e1",
                    stored_source=stored_source, stored_event=stored_event,
                    ringing=False,
                )
                self.assertTrue(rendered["stop_identity_noop"])
                self.assertTrue(rendered["stop_identity_skip"])
                self.assertEqual(rendered["stop_identity_reason"], "already_silent")

        sequence = script["sequence"]
        guard = sequence[1]
        self.assertIn("stop_identity_skip", guard["if"][0]["value_template"])
        self.assertEqual([step for step in guard["then"] if "stop" in step], guard["then"])
        remaining_services = services(sequence[2:])
        self.assertIn("input_boolean.turn_off", remaining_services)
        self.assertIn("media_player.media_stop", remaining_services)

    def test_manual_stop_without_identity_always_runs(self):
        for ringing in (True, False):
            with self.subTest(ringing=ringing):
                rendered = self.render_guard(
                    stored_source="s1", stored_event="e1", ringing=ringing,
                )
                self.assertFalse(rendered["stop_identity_required"])
                self.assertFalse(rendered["stop_identity_skip"])
                self.assertEqual(rendered["stop_identity_reason"], "")

    def test_partial_identity_is_fail_closed(self):
        rendered = self.render_guard(
            expected_source="s1", expected_event="",
            stored_source="s1", stored_event="e1", ringing=True,
        )
        self.assertTrue(rendered["stop_identity_required"])
        self.assertFalse(rendered["stop_identity_match"])
        self.assertTrue(rendered["stop_identity_skip"])
        self.assertEqual(rendered["stop_identity_reason"], "unknown_active_identity")


class MediaUrlReachabilityTests(unittest.TestCase):

    def test_local_media_uses_reachable_base(self) -> None:
        text = (HA / "scripts.yaml").read_text(encoding="utf-8")
        urls = re.findall(r"media_content_id:\s*\"([^\"]+)\"", text)
        media = [u for u in urls if "/local/alarm_" in u]
        self.assertGreaterEqual(len(media), 2)
        for url in media:
            self.assertTrue(
                url.startswith("http://127.0.0.1:8123/local/"),
                f"unreachable media URL: {url}",
            )

    def test_no_test_net_in_media_urls(self) -> None:
        text = (HA / "scripts.yaml").read_text(encoding="utf-8")
        self.assertNotIn("192.0.2.", text)

    def test_bluetooth_phrases_use_the_pulsar_switch(self) -> None:
        intents = (HA / "intent_scripts.yaml").read_text(encoding="utf-8")
        for intent, service in (("On", "turn_on"), ("Off", "turn_off")):
            body = intents.split(f"StationBluetooth{intent}:", 1)[1]
            body = re.split(r"(?m)^\w", body, maxsplit=1)[0]
            self.assertIn(f"service: switch.{service}", body)
            self.assertIn(
                "entity_id: switch.spalnia_iandeks_stantsiia_midi_bluetooth_speaker", body
            )
        rest = (HA / "rest_commands.yaml").read_text(encoding="utf-8")
        self.assertNotIn("/bluetooth/", rest)

    def test_station_control_base_is_not_test_net(self) -> None:
        rest = (HA / "rest_commands.yaml").read_text(encoding="utf-8")
        self.assertNotIn("192.0.2.", rest)
        for path in ("gateway/on", "gateway/off"):
            self.assertIn(
                f"states('input_text.station_base_url')"
                f" | trim | regex_replace('/+$', '') }}}}/{path}",
                rest,
            )
        inputs = (HA / "input_text.yaml").read_text(encoding="utf-8")
        self.assertIn("station_base_url:", inputs)
        self.assertIn("initial: !secret station_base_url", inputs)


class SingleWriterTests(unittest.TestCase):
    CANONICAL = ("schedule_alarm_stop", "schedule_alarm_snooze")

    def test_canonical_scripts_do_not_write_legacy_todo_or_timer_helpers(self):
        for name in self.CANONICAL:
            text = dump(SCRIPTS[name])
            self.assertNotIn("todo.add_item", text, name)
            self.assertNotIn("todo.update_item", text, name)
            self.assertNotIn("todo.remove_item", text, name)
            self.assertNotIn("timer.start", text, name)
            self.assertNotIn("timer.pause", text, name)
            self.assertNotIn("timer.cancel", text, name)

    def test_every_canonical_write_calls_a_scheduler_rpc(self):
        for name in self.CANONICAL:
            text = dump(SCRIPTS[name])
            self.assertTrue(
                "script.scheduler_rpc" in text or "script.scheduler_list" in text,
                name,
            )

    def test_notes_remain_home_assistant_todo(self):
        for name in ("schedule_note_add", "schedule_note_search", "schedule_note_delete"):
            self.assertIn("todo.", dump(SCRIPTS[name]))
        dashboard = dump(DASHBOARD)
        self.assertIn("todo.notes", dashboard)
        self.assertNotIn("todo.alarms", dashboard)
        self.assertNotIn("todo.reminders", dashboard)
        self.assertNotIn("timer.taimer_", dashboard)
        self.assertNotIn("alarm_ui_create", SCRIPTS)

    def test_legacy_schedule_automations_are_removed(self):
        automation_ids = {automation["id"] for automation in AUTOMATIONS}
        for legacy in (
            "alarm_scheduler",
            "schedule_alarm_tick",
            "schedule_reminder_tick",
            "schedule_timer_finished",
        ):
            self.assertNotIn(legacy, automation_ids)

    def test_button_stop_uses_the_confirming_scheduler_script(self):
        automation = next(a for a in AUTOMATIONS if a["id"] == "alarm_button_stop")
        self.assertEqual(services(automation), ["script.schedule_alarm_stop"])
        self.assertIn(
            "script.scheduler_confirm_ring_stopped",
            dump(SCRIPTS["schedule_alarm_stop"]),
        )
        self.assertIn(
            "script.alarm_stop",
            dump(SCRIPTS["scheduler_confirm_ring_stopped"]),
        )

class ScenarioRunContractTests(unittest.TestCase):

    def _scenario_id(self, label: str, scenarios: list[dict]) -> str:
        context = {
            **BASE_CONTEXT,
            "scenario_label": label,
            "scenario_list_content": {"scenarios": scenarios},
        }
        return render_variables(SCRIPTS["scenario_run"], "scenario_id", context)[
            "scenario_id"
        ]

    def test_matches_the_exact_label_case_insensitively(self):
        rows = [
            {"id": "scn-blackout", "label": "Блэкаут"},
            {"id": "scn-work", "label": " Сел работать "},
        ]
        self.assertEqual(self._scenario_id("сел РАБОТАТЬ", rows), "scn-work")
        self.assertEqual(self._scenario_id("блэкаут", rows), "scn-blackout")

    def test_an_unknown_or_partial_label_returns_empty_instead_of_guessing(self):
        rows = [{"id": "scn-blackout", "label": "Блэкаут"}]
        self.assertEqual(self._scenario_id("блок аут", rows), "")
        self.assertEqual(self._scenario_id("Блэк", rows), "")

    def test_list_entries_without_id_are_not_a_match(self):
        rows = [{"label": "Блэкаут"}]
        self.assertEqual(self._scenario_id("Блэкаут", rows), "")

    def test_idempotency_key_comes_from_the_call_context(self):
        context = {**BASE_CONTEXT, "scenario_id": "scn-blackout"}
        rendered = render_variables(
            SCRIPTS["scenario_run"], "scenario_idempotency_key", context
        )["scenario_idempotency_key"]
        self.assertEqual(rendered, "voice-scenario-ctx-test-1")

    def test_run_request_is_connect_json_with_a_camel_case_key(self):
        context = {
            **BASE_CONTEXT,
            "scenario_id": "scn-blackout",
            "scenario_idempotency_key": "ctx-1",
        }
        script = SCRIPTS["scenario_run"]
        request = None
        for step in script["sequence"]:
            data = step.get("data") or {}
            if data.get("method") == "RunScenario":
                request = render(data["payload_json"], context)
        self.assertIsNotNone(request)
        if not isinstance(request, str):
            request = json.dumps(request)
        self.assertEqual(
            json.loads(request),
            {"id": "scn-blackout", "idempotencyKey": "ctx-1"},
        )


if __name__ == "__main__":
    unittest.main(verbosity=2)
