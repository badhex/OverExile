"""Headless process-level checks for the KDE host's private JSON protocol."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
HOST = Path(os.environ.get("OVEREXILE_KDE_HOST", ROOT / "target/kde-overlay/overexile-kde-host"))


class HostProtocolTest(unittest.TestCase):
    def run_host(self, commands):
        self.assertTrue(HOST.is_file(), f"Native helper has not been built: {HOST}")
        env = dict(os.environ, QT_QPA_PLATFORM="xcb")
        return subprocess.run(
            ["xvfb-run", "-a", str(HOST)],
            input="".join(json.dumps(command) + "\n" for command in commands),
            text=True,
            capture_output=True,
            timeout=20,
            env=env,
        )

    def test_wrong_origin_is_rejected_before_profile_creation(self):
        with tempfile.TemporaryDirectory() as tmp:
            for url in (
                "https://app.solvedexile.com.not-the-site.example/",
                "https://app.solvedexile.com@not-the-site.example/",
                "http://app.solvedexile.com/poe2",
            ):
                with self.subTest(url=url):
                    profile = Path(tmp) / "profile"
                    proc = self.run_host([{
                        "cmd": "init", "url": url, "data_dir": str(profile),
                        "script": "", "planner_only": False,
                    }])
                    self.assertNotEqual(proc.returncode, 0, proc.stderr)
                    self.assertFalse(profile.exists())
                    self.assertIn({"kind": "closed"}, self.events(proc))

    def test_configure_emits_logical_geometry_and_quit_exits(self):
        with tempfile.TemporaryDirectory() as tmp:
            proc = self.run_host([
                {"cmd": "init", "url": "https://app.solvedexile.com/poe2",
                 "data_dir": tmp, "script": "", "planner_only": False},
                {"cmd": "configure", "x": 40, "y": 30, "width": 900, "height": 600},
                {"cmd": "ready", "ready": False},
                {"cmd": "regions", "rects": []},
                {"cmd": "show", "visible": False},
                {"cmd": "quit"},
            ])
            self.assertEqual(proc.returncode, 0, proc.stderr)
            events = self.events(proc)
            # The release worker must not count a merely spawned helper as
            # ready. Only a successfully initialized native browser reports it.
            self.assertEqual(events.count({"kind": "initialized"}), 1, events)
            self.assertTrue(any(e.get("kind") == "geometry"
                                and e.get("width") == 900
                                and e.get("height") == 600
                                and e.get("scale") == 1
                                for e in events), events)
            self.assertIn({"kind": "closed"}, events)
            self.assertTrue(Path(tmp, "storage").is_dir())

    def test_eof_without_init_exits(self):
        proc = self.run_host([])
        self.assertEqual(proc.returncode, 0, proc.stderr)
        self.assertIn({"kind": "closed"}, self.events(proc))

    def test_configure_rejects_invalid_target_id(self):
        # The optional XWayland window ID is not a script fragment, a
        # fractional ID, or an out-of-range 32-bit window reference.
        with tempfile.TemporaryDirectory() as tmp:
            for target in ("42", -1, 2.5, 4294967296):
                with self.subTest(target=target):
                    proc = self.run_host([
                        {"cmd": "init", "url": "https://app.solvedexile.com/poe2",
                         "data_dir": tmp, "script": "", "planner_only": False},
                        {"cmd": "configure", "x": 0, "y": 0, "width": 900, "height": 600,
                         "target_id": target},
                        {"cmd": "quit"},
                    ])
                    self.assertNotEqual(proc.returncode, 0, proc.stderr)

    @staticmethod
    def events(proc):
        return [json.loads(line) for line in proc.stdout.splitlines()]


if __name__ == "__main__":
    unittest.main()
