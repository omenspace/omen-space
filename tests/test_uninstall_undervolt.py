"""Uninstalling must not leave an undervolt in the BIOS without saying so."""
import json
from pathlib import Path
import re
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
SETUP = (ROOT / "setup.sh").read_text()


class SetupUninstall(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix="omen-uninstall-test-")
        self.bios = Path(self.tmp.name) / "cpu_core_voltage_offset_mv"
        self.config = Path(self.tmp.name) / "undervolt.json"

    def tearDown(self):
        self.tmp.cleanup()

    def uninstall(self, stored, **saved):
        if stored is not None:
            self.bios.write_text(f"{stored}\n")
        if saved:
            core = saved.pop("core")
            self.config.write_text(json.dumps({"offsets": {"core": core, "cache": 0}, **saved}, indent=2))
        return self.run_function()

    def run_function(self):
        function = re.search(r"(?ms)^reset_bios_undervolt\(\) \{.*?^\}", SETUP)
        self.assertIsNotNone(function, "setup.sh has no reset_bios_undervolt")
        result = subprocess.run(
            ["bash", "-s", str(self.bios), str(self.config)], text=True, capture_output=True,
            input=f'set -e\n{function.group(0)}\nreset_bios_undervolt "$1" "$2"\necho finished\n')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("finished", result.stdout)
        return result.stdout

    def test_offset_set_here_is_removed(self):
        out = self.uninstall(-120, core=-120, core_in_bios=True)
        self.assertEqual(self.bios.read_text().strip(), "0")
        self.assertIn("reboot", out.lower())
        self.assertNotIn("WARNING", out)

    def test_either_offset_of_an_unfinished_change_is_removed(self):
        for stored in (-120, -100):
            self.uninstall(stored, core=-120, core_in_bios=True, core_replacing=-100)
            self.assertEqual(self.bios.read_text().strip(), "0")

    def test_offset_from_another_tool_is_left_alone(self):
        for stored, saved in ((-125, {"core": -120, "core_in_bios": True}),
                              (-12, {"core": -120, "core_in_bios": True}),
                              (25, {"core": -120, "core_in_bios": True}),
                              (-125, {"core": -125, "core_in_bios": False}),
                              (-125, {})):
            self.config.unlink(missing_ok=True)
            out = self.uninstall(stored, **saved)
            self.assertEqual(self.bios.read_text().strip(), str(stored), saved)
            self.assertEqual(out, "finished\n", saved)

    def test_warns_when_the_bios_refuses(self):
        self.bios.write_text("-120\n")
        self.bios.chmod(0o444)
        self.config.write_text('{"offsets": {"core": -120}, "core_in_bios": true}')
        self.assertIn("WARNING", self.run_function())

    def test_warns_when_the_driver_is_not_loaded(self):
        out = self.uninstall(None, core=-120, core_in_bios=True)
        self.assertIn("WARNING", out)
        self.assertFalse(self.bios.exists())

    def test_runs_while_the_record_and_the_driver_are_still_there(self):
        body = re.search(r"(?ms)^do_uninstall\(\) \{.*?^\}", SETUP).group(0)
        steps = ["service_stop_daemon", "reset_bios_undervolt", "rm -rf /etc/omen-space", "./setup.sh uninstall"]
        for step in steps:
            self.assertIn(step, body)
        self.assertEqual(steps, sorted(steps, key=body.index))


class PackageRemoval(unittest.TestCase):
    def post_remove(self, core_in_bios):
        with tempfile.TemporaryDirectory(prefix="omen-uninstall-test-") as tmp:
            config = Path(tmp) / "undervolt.json"
            config.write_text(json.dumps({"core_in_bios": core_in_bios}, indent=2))
            script = (ROOT / "omen-space.install").read_text()
            script = script.replace("/etc/omen-space/undervolt.json", str(config))
            return subprocess.run(["bash", "-s"], input=script + "\npost_remove\n", check=True,
                                  text=True, capture_output=True).stdout

    def test_says_that_the_undervolt_stays(self):
        self.assertIn("BIOS", self.post_remove(True))
        self.assertNotIn("BIOS", self.post_remove(False))


if __name__ == "__main__":
    unittest.main()
