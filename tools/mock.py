"""Run the real OMEN clients on a disposable Linux D-Bus with simulated devices."""

import argparse
import json
import os
from pathlib import Path
import select
import subprocess
import tempfile
import time
from contextlib import contextmanager


ROOT = Path(__file__).resolve().parents[1]


@contextmanager
def service(args, env):
    with subprocess.Popen(args, env=env, stdout=subprocess.PIPE, text=True) as proc:
        try:
            if not select.select([proc.stdout], [], [], 10)[0]:
                raise TimeoutError(f"{args[0]} did not start")
            line = proc.stdout.readline().strip()
            if not line:
                raise RuntimeError(f"{args[0]} exited before startup")
            yield line
        finally:
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    proc.kill()


def preview_env(directory, address):
    if not address.startswith("unix:"):
        raise ValueError("Expected a private Unix bus")
    return dict(
        os.environ,
        OMEN_MOCK_BUS=address,
        DBUS_SESSION_BUS_ADDRESS=address,
        DBUS_SYSTEM_BUS_ADDRESS=address,
        XDG_CONFIG_HOME=str(directory / "config"),
        XDG_CACHE_HOME=str(directory / "cache"),
        XDG_DATA_HOME=str(directory / "data"),
        XDG_STATE_HOME=str(directory / "state"),
    )


def seed_history(directory):
    # Give the monitor a visible trend on the first launch, with a short gap.
    path = directory / "data/omen-space/battery-health.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    today = int(time.time() // 86400)
    history = {today - n: round(92.5 + n / 10, 1) for n in range(1, 30) if n not in (9, 10)}
    path.write_text(json.dumps(["MOCK-BAT0", history]), encoding="utf-8")


def smoke_test(cli, env):
    for command, expected in [
        (["battery"], "92.5%"),
        (["fan", "mode"], "Fan Mode: auto"),
        (["fan", "set-mode", "max"], "Response: OK"),
        (["fan", "mode"], "Fan Mode: max"),
        (["fan", "info"], "5400"),
        (["fan", "set-mode", "bogus"], "Response: FAIL"),
        (["fan", "mode"], "Fan Mode: max"),
        (["power", "set-profile", "performance"], "Response: OK"),
    ]:
        result = subprocess.check_output([cli, *command], env=env, text=True, timeout=10)
        if expected not in result:
            raise RuntimeError(f"{command}: expected {expected!r}, got {result!r}")
    print("Mock D-Bus smoke tests passed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=["check", "gui", "cli"])
    parser.add_argument("command", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    if args.mode == "cli" and (
        not args.command or args.command[0] not in ("fan", "power", "battery", "compatibility")
    ):
        parser.error("Choose fan, power, battery or compatibility")
    os.chdir(ROOT)
    metadata = subprocess.check_output(
        ["cargo", "metadata", "--no-deps", "--format-version=1", "--locked"], text=True
    )
    target = Path(json.loads(metadata)["target_directory"]) / "debug"
    subprocess.run(["cargo", "build", "--locked", "-p", "omen-cli", "--bin", "omen-cli",
                    "--example", "mock-hardware"], check=True)
    if args.mode == "gui":
        subprocess.run(["cargo", "build", "--locked", "-p", "omen-gui"], check=True)
    cli = target / "omen-cli"
    with tempfile.TemporaryDirectory(prefix="omen-mock-") as tmp:
        directory = Path(tmp)
        bus = ["dbus-daemon", "--session", "--nofork", "--print-address=1"]
        with service(bus, os.environ) as address:
            env = preview_env(directory, address)
            with service([target / "examples/mock-hardware"], env) as ready:
                if ready != "READY":
                    raise RuntimeError("Mock hardware did not start")
                print("OMEN Space · Simulated hardware", flush=True)
                if args.mode == "check":
                    smoke_test(cli, env)
                elif args.mode == "gui":
                    seed_history(directory)
                    subprocess.run([target / "omen-gui"], env=env, check=True)
                else:
                    subprocess.run([cli, *args.command], env=env, check=True)


if __name__ == "__main__":
    main()
