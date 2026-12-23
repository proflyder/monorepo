from __future__ import annotations

import json
import re
from ast import literal_eval
from datetime import datetime, timedelta
from typing import Any
from zoneinfo import ZoneInfo

from jinja2.nativetypes import NativeEnvironment

NOW = datetime(2026, 10, 29, 6, 0, 0, tzinfo=ZoneInfo("Asia/Almaty"))


class Stop(Exception):
    def __init__(self, response: Any = None) -> None:
        super().__init__("stop")
        self.response = response


def _entity_ids(value: Any) -> list[str]:
    return [value] if isinstance(value, str) else list(value or [])


class Home:
    def __init__(self, scripts: dict, states: dict[str, str], attributes: dict | None = None) -> None:
        self.scripts = scripts
        self.states = dict(states)
        self.attributes = {key: dict(value) for key, value in (attributes or {}).items()}
        self.calls: list[tuple[str, dict]] = []
        self.responses: dict[str, Any] = {}
        self.effects: dict[str, Any] = {}
        self.background = False
        self.env = NativeEnvironment()
        self.env.filters.update(
            to_json=lambda value: json.dumps(value, ensure_ascii=False),
            from_json=json.loads,
            regex_replace=lambda value, find, repl="": re.sub(find, repl, str(value)),
        )
        self.env.globals.update(
            now=lambda: NOW,
            timedelta=timedelta,
            states=lambda entity: self.states.get(entity, "unknown"),
            is_state=lambda entity, state: self.states.get(entity, "unknown") == state,
            state_attr=lambda entity, name: self.attributes.get(entity, {}).get(name),
            as_timestamp=self._timestamp,
        )

    @staticmethod
    def _timestamp(value: Any) -> float:
        if isinstance(value, datetime):
            return value.timestamp()
        return datetime.strptime(str(value), "%Y-%m-%d %H:%M:%S").replace(tzinfo=NOW.tzinfo).timestamp()

    def render(self, value: Any, variables: dict) -> Any:
        if isinstance(value, dict):
            return {key: self.render(item, variables) for key, item in value.items()}
        if isinstance(value, list):
            return [self.render(item, variables) for item in value]
        if not isinstance(value, str) or ("{{" not in value and "{%" not in value):
            return value
        result = self.env.from_string(value.strip()).render(**variables)
        if isinstance(result, str):
            result = result.strip()
            try:
                return literal_eval(result)
            except (ValueError, SyntaxError):
                return result
        return result

    def services(self) -> list[str]:
        return [service for service, _ in self.calls]

    def run_script(self, name: str, variables: dict | None = None) -> Any:
        return self.run(self.scripts[name]["sequence"], dict(variables or {}))

    def run(self, sequence: list, variables: dict) -> Any:
        try:
            self._sequence(sequence, variables)
        except Stop as stop:
            return stop.response
        return None

    def intent(self, intent: dict, slots: dict | None = None) -> str:
        variables = dict(slots or {})
        response = self.run(intent["action"], dict(variables))
        if response is not None:
            variables["action_response"] = response
        text = self.env.from_string(intent["speech"]["text"]).render(**variables)
        return " ".join(str(text).split())

    def _holds(self, condition: Any, variables: dict) -> bool:
        if isinstance(condition, list):
            return all(self._holds(item, variables) for item in condition)
        if condition["condition"] == "state":
            return self.states.get(condition["entity_id"], "unknown") == condition["state"]
        return self.render(condition["value_template"], variables) is True

    def _sequence(self, sequence: list, variables: dict) -> None:
        for step in sequence:
            self._step(step, variables)

    def _step(self, step: dict, variables: dict) -> None:
        if "service" in step:
            self._call(step, variables)
        elif "variables" in step:
            for name, value in step["variables"].items():
                variables[name] = self.render(value, variables)
        elif "stop" in step:
            raise Stop(variables.get(step.get("response_variable")))
        elif "if" in step:
            self._sequence(step["then"] if self._holds(step["if"], variables) else step.get("else", []), variables)
        elif "choose" in step:
            for option in step["choose"]:
                if self._holds(option["conditions"], variables):
                    self._sequence(option["sequence"], variables)
                    return
            self._sequence(step.get("default", []), variables)
        elif "condition" in step:
            if not self._holds(step, variables):
                raise Stop()
        elif "wait_template" in step or "delay" in step:
            return
        else:
            raise AssertionError(f"unsupported step {step}")

    def _call(self, step: dict, variables: dict) -> None:
        service = self.render(step["service"], variables)
        data = {**self.render(step.get("target") or {}, variables), **self.render(step.get("data") or {}, variables)}
        self.calls.append((service, data))
        domain, name = service.split(".")
        response = self.responses.get(service)
        if service == "script.turn_on" and self.background:
            for entity in _entity_ids(data["entity_id"]):
                self.run_script(entity.split(".")[1], data.get("variables"))
        elif domain == "script" and name in self.scripts and response is None:
            response = self.run_script(name, data)
        for entity in _entity_ids(data.get("entity_id")):
            self._apply(domain, name, entity, data)
        if service in self.effects:
            self.effects[service](data)
        if "response_variable" in step:
            variables[step["response_variable"]] = response

    def _apply(self, domain: str, name: str, entity: str, data: dict) -> None:
        if domain == "input_boolean":
            self.states[entity] = name.removeprefix("turn_")
        elif domain in ("input_text", "input_number"):
            self.states[entity] = str(data["value"])
        elif domain == "input_datetime":
            self.states[entity] = data["datetime"]
        elif name == "volume_set":
            self.attributes.setdefault(entity, {})["volume_level"] = data["volume_level"]
