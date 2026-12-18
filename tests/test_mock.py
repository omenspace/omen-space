"""Portable tests for the mock launcher's isolation and sample data."""

import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import mock as launcher


class MockPreview(unittest.TestCase):
    def test_overrides_both_buses_only_for_children(self):
        with patch.dict(os.environ, DBUS_SYSTEM_BUS_ADDRESS="real", DBUS_SESSION_BUS_ADDRESS="user"):
            child = launcher.preview_env(Path("scratch"), "unix:path=/private")
            for key in ("DBUS_SYSTEM_BUS_ADDRESS", "DBUS_SESSION_BUS_ADDRESS", "OMEN_MOCK_BUS"):
                self.assertEqual(child[key], "unix:path=/private")
            self.assertEqual(os.environ["DBUS_SYSTEM_BUS_ADDRESS"], "real")
            self.assertEqual(os.environ["DBUS_SESSION_BUS_ADDRESS"], "user")

    def test_rejects_missing_bus_instead_of_falling_back(self):
        for address in ("", "tcp:host=localhost"):
            with self.assertRaises(ValueError):
                launcher.preview_env(Path("scratch"), address)

    def test_seeded_history_is_temporary_and_has_a_gap(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            child = launcher.preview_env(root, "unix:path=/private")
            with patch.object(launcher.time, "time", return_value=100 * 86400):
                launcher.seed_history(root)
            path = Path(child["XDG_DATA_HOME"]) / "omen-space/battery-health.json"
            name, days = json.loads(path.read_text(encoding="utf-8"))
            self.assertEqual(name, "MOCK-BAT0")
            self.assertEqual(set(map(int, days)), set(range(71, 100)) - {90, 91})
            self.assertTrue(all(0 <= value <= 100 for value in days.values()))
        self.assertFalse(path.exists())


if __name__ == "__main__":
    unittest.main()
