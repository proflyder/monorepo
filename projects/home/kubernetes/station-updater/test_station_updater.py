import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))

import station_updater as su


class FakeClock:
    def __init__(self):
        self.now = 0.0

    def __call__(self):
        return self.now

    def sleep(self, seconds):
        self.now += max(seconds, 1.0)


class FakeHa:
    def __init__(self, installed="v0.5.10", offered="v0.5.10", motion="192.0.2.5"):
        self.installed = installed
        self.offered = offered
        self.motion = motion
        self.button = "2026-12-01T00:00:00+00:00"
        self.calls = []
        self.on_install = None
        self.unavailable = False
        self.entity_state = "off"

    def state(self, entity):
        if entity == "update.station":
            return {"state": "unavailable" if self.unavailable else self.entity_state,
                    "attributes": {"installed_version": self.installed, "latest_version": self.offered}}
        if entity == "input_button.station_update":
            return {"state": self.button}
        if entity == "text.station_motion_allow_list":
            return {"state": self.motion}
        raise su.UpdateError("unknown entity")

    def call(self, domain, service, payload):
        self.calls.append((domain, service, payload))
        if (domain, service) == ("update", "install") and self.on_install:
            self.on_install(self)
        if (domain, service) == ("text", "set_value"):
            self.motion = payload["value"]

    def device_entities(self, entity):
        return ["update.station", "text.station_motion_allow_list"]


class FakeKube:
    def __init__(self, tag, stored=None):
        self.tag = tag
        self.scans = []
        self.stored = su.encode_failed(set(stored or ()))
        self.writes = 0

    def read_failed(self, namespace, name):
        return su.decode_failed(self.stored)

    def write_failed(self, namespace, name, failed):
        self.writes += 1
        self.stored = su.encode_failed(failed)

    def latest_tag(self, policy):
        return self.tag

    def request_scan(self, repository, now):
        self.scans.append((repository, now))


def updater(ha, kube, **overrides):
    clock = FakeClock()
    overrides.setdefault("state_namespace", "home-assistant")
    overrides.setdefault("state_name", "station-updater-state")
    settings = su.Settings(entity="update.station", motion_allow="192.0.2.5, 192.0.2.6",
                           button="input_button.station_update", poll=6.0, offer_timeout=30,
                           install_timeout=30, stability=10, unavailable_tolerance=5, motion_timeout=10,
                           **overrides)
    return su.Updater(ha=ha, kube=kube, settings=settings, clock=clock, sleep=clock.sleep)


class Versions(unittest.TestCase):
    def test_parse(self):
        self.assertEqual(su.parse_version("v0.5.1001"), (0, 5, 1001))
        self.assertEqual(su.parse_version("1.2.3"), (1, 2, 3))
        self.assertIsNone(su.parse_version("latest"))
        self.assertIsNone(su.parse_version(None))

    def test_decide(self):
        self.assertEqual(su.decide("v0.5.11", "v0.5.10", set()), "install")
        self.assertEqual(su.decide("v0.5.10", "v0.5.10", set()), "up-to-date")
        self.assertEqual(su.decide("v0.5.9", "v0.5.10", set()), "newer-installed")
        self.assertEqual(su.decide("v0.5.11", None, set()), "install")
        self.assertEqual(su.decide(None, "v0.5.10", set()), "no-release")
        self.assertEqual(su.decide("v0.5.11", "v0.5.10", {"v0.5.11"}), "failed-before")
        self.assertEqual(su.decide("v0.6.0", "v0.5.99", set()), "install")

    def test_canonical_allow_and_motion_entity(self):
        self.assertEqual(su.canonical_allow(" 192.0.2.5,bad, 192.0.2.6 "), "192.0.2.5,192.0.2.6")
        self.assertEqual(su.pick_motion_entity(["text.a_motion_allow", "update.x"]), "text.a_motion_allow")
        self.assertIsNone(su.pick_motion_entity(["text.other"]))
        with self.assertRaises(su.UpdateError):
            su.pick_motion_entity(["text.a_motion_allow", "text.b_motion_allow"])


class Settings(unittest.TestCase):
    def test_from_env_validates(self):
        ok = su.Settings.from_env({"ENTITY_ID": "update.station", "MOTION_ALLOW": "192.0.2.5"})
        self.assertEqual(ok.policy, "pulsar-firmware")
        with self.assertRaises(su.UpdateError):
            su.Settings.from_env({"ENTITY_ID": "bad", "MOTION_ALLOW": "192.0.2.5"})
        with self.assertRaises(su.UpdateError):
            su.Settings.from_env({"ENTITY_ID": "update.station", "MOTION_ALLOW": "nope"})


class Flow(unittest.TestCase):
    def test_up_to_date_does_nothing(self):
        ha = FakeHa()
        u = updater(ha, FakeKube("v0.5.10"))
        self.assertEqual(u.tick("t"), "up-to-date")
        self.assertFalse([c for c in ha.calls if c[1] == "install"])

    def test_new_release_is_installed_and_motion_applied(self):
        ha = FakeHa(offered="v0.5.11")

        def install(fake):
            fake.installed = "v0.5.11"

        ha.on_install = install
        u = updater(ha, FakeKube("v0.5.11"))
        self.assertEqual(u.tick("t"), "installed")
        self.assertEqual(ha.motion, "192.0.2.5,192.0.2.6")
        self.assertEqual(u.tick("t"), "up-to-date")

    def test_device_rollback_marks_the_release_failed_and_stops_retrying(self):
        ha = FakeHa(offered="v0.5.11")
        state = {"n": 0}

        def install(fake):
            fake.installed = "v0.5.11"

        original = ha.state

        def state_after(entity):
            doc = original(entity)
            if entity == "update.station" and ha.installed == "v0.5.11":
                state["n"] += 1
                if state["n"] > 2:
                    ha.installed = "v0.5.10"
            return doc

        ha.on_install = install
        ha.state = state_after
        u = updater(ha, FakeKube("v0.5.11"))
        self.assertEqual(u.tick("t"), "failed")
        self.assertIn("v0.5.11", u.failed)
        self.assertEqual(u.tick("t"), "failed-before")

    def test_a_release_that_is_not_offered_yet_is_tried_again(self):
        ha = FakeHa(offered="v0.5.10")
        u = updater(ha, FakeKube("v0.5.11"))
        self.assertEqual(u.tick("t"), "unfinished")
        self.assertFalse([c for c in ha.calls if c[1] == "install"])
        self.assertEqual(u.failed, set())
        ha.offered = "v0.5.11"
        ha.on_install = lambda fake: setattr(fake, "installed", "v0.5.11")
        self.assertEqual(u.tick("t"), "installed")

    def test_a_station_that_keeps_the_old_version_is_failed(self):
        u = updater(FakeHa(offered="v0.5.11"), FakeKube("v0.5.11"))
        self.assertEqual(u.tick("t"), "failed")
        self.assertEqual(u.failed, {"v0.5.11"})

    def test_an_unavailable_station_after_the_install_is_failed(self):
        ha = FakeHa(offered="v0.5.11")
        ha.on_install = lambda fake: fake.__dict__.update(installed="v0.5.11", unavailable=True)
        u = updater(ha, FakeKube("v0.5.11"))
        self.assertEqual(u.tick("t"), "failed")

    def outage(self, installed_during, until):
        ha = FakeHa(offered="v0.5.11")
        u = updater(ha, FakeKube("v0.5.11"))
        original = ha.state
        window = {}

        def install(fake):
            fake.installed = installed_during
            window["start"] = u.clock()

        def state(entity):
            if "start" in window and window["start"] + 2 <= u.clock() < window["start"] + until:
                raise su.UpdateError("Home Assistant is away")
            return original(entity)

        ha.on_install = install
        ha.state = state
        return ha, u

    def test_a_short_home_assistant_outage_during_the_watch_is_ignored(self):
        ha, u = self.outage("v0.5.11", 9)
        self.assertEqual(u.tick("t"), "installed")
        self.assertEqual(u.failed, set())

    def test_a_long_home_assistant_outage_is_resumed_without_a_second_install(self):
        ha, u = self.outage("v0.5.11", 40)
        self.assertEqual(u.tick("t"), "unfinished")
        self.assertEqual(u.failed, set())
        u.clock.now += 100
        self.assertEqual(u.tick("t"), "installed")
        self.assertEqual(ha.motion, "192.0.2.5,192.0.2.6")
        self.assertEqual(len([c for c in ha.calls if c[1] == "install"]), 1)

    def test_an_outage_during_the_whole_install_is_not_a_failed_release(self):
        ha, u = self.outage("v0.5.10", 200)
        self.assertEqual(u.tick("t"), "unfinished")
        self.assertEqual(u.failed, set())

    def test_a_rejected_motion_list_is_not_a_failed_release(self):
        ha = FakeHa(offered="v0.5.11")
        ha.on_install = lambda fake: setattr(fake, "installed", "v0.5.11")
        call = ha.call

        def refuse(domain, service, payload):
            if domain == "text":
                raise TimeoutError("away")
            call(domain, service, payload)

        ha.call = refuse
        u = updater(ha, FakeKube("v0.5.11"))
        self.assertEqual(u.tick("t"), "unfinished")
        self.assertEqual(u.failed, set())
        ha.call = call
        self.assertEqual(u.tick("t"), "installed")

    def test_a_success_forgets_failed_versions_that_are_not_newer(self):
        ha = FakeHa(offered="v0.5.11")
        ha.on_install = lambda fake: setattr(fake, "installed", "v0.5.11")
        kube = FakeKube("v0.5.11", stored={"v0.5.9", "v0.5.12"})
        u = updater(ha, kube)
        u.load_failed()
        self.assertEqual(u.tick("t"), "installed")
        self.assertEqual(su.decode_failed(kube.stored), {"v0.5.12"})
        self.assertIn("station_updater_failed_versions 1", u.metrics.render())

    def test_an_old_press_read_after_an_outage_is_not_a_new_press(self):
        for first in ("unavailable", "unknown"):
            with self.subTest(first=first):
                ha = FakeHa()
                pressed, ha.button = ha.button, first
                u = updater(ha, FakeKube("v0.5.10", stored={"v0.5.11"}))
                u.load_failed()
                self.assertFalse(u.check_button("t0"))
                ha.button = pressed
                self.assertFalse(u.check_button("t1"))
                self.assertEqual(u.failed, {"v0.5.11"})

    def test_button_press_requests_a_scan_and_clears_failures(self):
        ha = FakeHa()
        kube = FakeKube("v0.5.10")
        u = updater(ha, kube)
        u.failed.add("v0.5.9")
        self.assertFalse(u.check_button("t0"))
        ha.button = "2026-12-02T00:00:00+00:00"
        self.assertTrue(u.check_button("t1"))
        self.assertEqual(kube.scans, [("pulsar-firmware", "t1")])
        self.assertEqual(u.failed, set())
        self.assertFalse(u.check_button("t2"))


class Offline(unittest.TestCase):
    def test_unavailable_or_unknown_station_skips_the_tick_without_failing(self):
        for state in ("unavailable", "unknown"):
            ha = FakeHa(offered="v0.5.11")
            ha.entity_state = state
            kube = FakeKube("v0.5.11")
            u = updater(ha, kube)
            self.assertEqual(u.tick("t"), "station-unavailable")
            self.assertEqual(u.failed, set())
            self.assertFalse(ha.calls)
            self.assertEqual(kube.writes, 0)
            self.assertIn("station_updater_station_unavailable 1", u.metrics.render())


class Persistence(unittest.TestCase):
    def test_failed_tags_survive_a_restart(self):
        ha = FakeHa(offered="v0.5.11")
        kube = FakeKube("v0.5.11")
        first = updater(ha, kube)
        first.load_failed()
        self.assertEqual(first.tick("t"), "failed")
        self.assertEqual(su.decode_failed(kube.stored), {"v0.5.11"})
        second = updater(FakeHa(offered="v0.5.11"), kube)
        second.load_failed()
        self.assertEqual(second.tick("t"), "failed-before")

    def test_button_clears_the_stored_set(self):
        ha = FakeHa()
        kube = FakeKube("v0.5.10", stored={"v0.5.9"})
        u = updater(ha, kube)
        u.load_failed()
        self.assertEqual(u.failed, {"v0.5.9"})
        u.check_button("t0")
        ha.button = "2026-12-02T00:00:00+00:00"
        self.assertTrue(u.check_button("t1"))
        self.assertEqual(su.decode_failed(kube.stored), set())

    def test_decode_ignores_garbage(self):
        self.assertEqual(su.decode_failed("not json"), set())
        self.assertEqual(su.decode_failed('{"a": 1}'), set())
        self.assertEqual(su.decode_failed('["v0.5.1", "latest", 3]'), {"v0.5.1"})
        self.assertEqual(su.encode_failed({"v0.5.10", "v0.5.9"}), '["v0.5.9", "v0.5.10"]')


class MetricsExport(unittest.TestCase):
    def test_install_failure_is_counted_and_listed(self):
        ha = FakeHa(offered="v0.5.11")
        u = updater(ha, FakeKube("v0.5.11"))
        u.tick("t")
        text = u.metrics.render()
        self.assertIn("station_updater_install_failed_total 1", text)
        self.assertIn('station_updater_failed_version{tag="v0.5.11"} 1', text)
        self.assertIn("station_updater_failed_versions 1", text)


if __name__ == "__main__":
    unittest.main()
