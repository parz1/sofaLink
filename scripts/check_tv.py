"""Black-box checks of the real host process, with or without the TV AVD."""
import argparse
from contextlib import contextmanager
import json
from pathlib import Path
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import unittest
from xml.etree import ElementTree

from package_fixture import unpack

ROOT = Path(__file__).resolve().parents[1]


@contextmanager
def host(root):
    if ARCHIVE:
        with unpack(ARCHIVE) as (exe, cwd, env):
            profile = Path(env["LOCALAPPDATA"]) / "sofaLink-emulator"
            from check_panel import panel
            with panel(exe.with_name("sofaLink.exe"), profile, cwd, env) as result:
                yield result
                result[3]("idle")
            if (profile / "local/host-pairing.json").exists():
                raise AssertionError("Emulator pairing persisted")
            played = 0
            for log in (profile / "local/sessions").glob("*.jsonl"):
                rows = [json.loads(line) for line in log.read_text(encoding="utf-8").splitlines()]
                if rows and rows[0].get("backend") == "direct" and any(
                    r.get("type") == "client" and r["metrics"]["rendered"] > 0 and
                    r["metrics"]["audioPlayedFrames"] > 0 and r["metrics"].get("decoderMode") == "async"
                    for r in rows
                ):
                    played += 1
            if played < 4:
                raise AssertionError("Expected Direct playback, disconnect recovery and a new desktop-controlled stop")
            print(f"Verified {played} packaged Direct media sessions")
    else:
        with process_host([HOST, "--root", root], root) as result:
            yield (*result, None)


@contextmanager
def process_host(command, root, **options):
    # No production pairing or LAN listener, even when an existing config is present.
    with subprocess.Popen([*command, "--emulator-test"], **options,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          text=True, encoding="utf-8") as process:
        try:
            code = re.fullmatch(r"sofaLink pairing code: (\d{6}) .*", process.stdout.readline().strip())
            address = re.fullmatch(r"sofaLink host listening on 127\.0\.0\.1:(\d+)",
                                   process.stdout.readline().strip())
            if not code or not address:
                raise RuntimeError("Expected a fresh pairing code and a loopback listener")
            yield int(address[1]), code[1], root / "local" / f"host-state-{process.pid}.jsonl"
        finally:
            process.stdin.close()
            try:
                process.wait(timeout=35)
            except subprocess.TimeoutExpired:
                process.kill()
                raise
        if process.returncode:
            raise RuntimeError(f"Host cleanup failed ({process.returncode})")


def exchange(port, op, *, delay=0, **fields):
    data = json.dumps(dict(version=1, device_id="test-tv", op=op, **fields)).encode()
    with socket.create_connection(("127.0.0.1", port), timeout=4) as connection:
        if delay:
            time.sleep(delay)
        connection.sendall(len(data).to_bytes(4, "big") + data)
        with connection.makefile("rb") as stream:
            size = int.from_bytes(stream.read(4), "big")
            if not 0 < size <= 65536:
                raise ValueError("Invalid reply size")
            return json.loads(stream.read(size))


class Control(unittest.TestCase):
    def test_focus_supervisor_uses_real_pipes_and_requires_playback_and_exit(self):
        with tempfile.TemporaryDirectory(prefix="sofalink focus ") as folder:
            root = Path(folder)
            script = root / "experiments" / "stream" / "host.py"
            script.parent.mkdir(parents=True)
            (root / "local" / "game-space").mkdir(parents=True)
            shutil.copy(ROOT / "scripts/fixtures/focus-host.py", script)
            helper = HOST.with_name("sofalink-focus-media.exe")

            # Exercise the PowerShell adapter, without ADB, a driver or a game.
            space = root / "experiments" / "game-space"
            space.mkdir()
            shutil.copy(ROOT / "experiments/game-space/run-focus.ps1", space)
            shutil.copy(ROOT / "experiments/stream/session-lock.ps1", script.parent)
            (root / "target/debug").mkdir(parents=True)
            shutil.copy(helper, root / "target/debug")
            (space / "display-probe.ps1").write_text(
                """'{"displays":[{"primary":false,"width":1920,"height":1080,"handle":456}]}'""")
            (space / "game-window.ps1").write_text("""'{"pid":123,"monitor_handle":456}'""")
            (root / "fixture-adb.ps1").write_text("""
$global:LASTEXITCODE=0
"$args" | Add-Content ./adb-commands.txt
if ($args[3] -eq 'pidof') { '567' }
""")
            subprocess.run(["pwsh", "-NoProfile", "-File", ROOT / "scripts/fixtures/focus-run.ps1",
                            sys.executable], cwd=root, timeout=20, check=True)
            commands = (root / "adb-commands.txt").read_text()
            self.assertIn(".MainActivity", commands)
            self.assertIn(".LauncherActivity", commands)
            self.assertTrue((root / "stop.request").exists())
            self.assertTrue((root / "host-stopped").exists())

    def test_pair_and_reject_stale_commands_without_touching_saved_tv(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            saved = root / "local" / "host-pairing.json"
            saved.parent.mkdir()
            saved.write_bytes(b"existing TV")
            with host(root) as (port, code, _, _):
                self.assertTrue(exchange(port, "poll", delay=0.1)["pairing_required"])
                key = exchange(port, "pair", pair_code=code)["paired_key"]
                reply = exchange(port, "poll", key=key)
                state = reply["snapshot"]
                self.assertEqual(state["phase"], "idle")
                self.assertEqual(state["application"]["target"], "desktop")
                self.assertFalse(state["host_audio"]["enabled"])
                command = dict(key=key, command=state["available_commands"][0],
                               expected_instance=reply["instance"], expected_token=state["token"])
                for change, error in [
                    (dict(expected_instance="old"), "Stale host command"),
                    (dict(expected_token=dict(session=1, generation=1)), "Stale session command"),
                ]:
                    result = exchange(port, "command", **(command | change))
                    self.assertEqual(result["error"], error)
                self.assertEqual(exchange(port, "poll", key=key)["snapshot"]["phase"], "idle")
                # A game-space runner can still be cleaning up after its overlay exited.
                with (root / "local/focus-runner.lock").open("wb"):
                    exchange(port, "command", **command)
                    deadline = time.monotonic() + 5
                    while time.monotonic() < deadline:
                        blocked = exchange(port, "poll", key=key)["snapshot"]
                        if blocked["phase"] == "faulted":
                            break
                        time.sleep(.05)
                    self.assertEqual(blocked["phase"], "faulted")
                    self.assertIn("串流控制权", blocked["message"])
                    self.assertEqual(blocked["resources"], {"host": "stopped", "client": "stopped"})
            self.assertEqual(saved.read_bytes(), b"existing TV")


PACKAGE = "dev.livingroom.streamlab"


def shell(*args):
    result = subprocess.run([ADB, "-s", "emulator-5580", "shell", *args],
                            capture_output=True, timeout=15, encoding="utf-8")
    if result.returncode:
        raise RuntimeError(f"TV command failed: {args[0]}")
    return result.stdout


def wait_ui(text, focused=False):
    deadline = time.monotonic() + 18
    while time.monotonic() < deadline:
        path = "/data/local/tmp/sofalink-ui.xml"
        if "dumped to" not in shell("uiautomator", "dump", path):
            time.sleep(.3)
            continue
        xml = shell("cat", path)
        if "</hierarchy>" in xml:
            tree = ElementTree.fromstring(xml.split("</hierarchy>")[0] + "</hierarchy>")
            for node in tree.iter("node"):
                if (node.get("package") == PACKAGE and node.get("text") == text
                        and node.get("enabled") == "true"
                        and (not focused or node.get("focused") == "true")):
                    return
        time.sleep(.3)
    raise AssertionError(f"TV did not show {text!r} (focus={focused})")


def wait_state(log, phase, after=-1):
    deadline = time.monotonic() + 40
    last = "no state"
    with log.open(encoding="utf-8") as stream:
        while time.monotonic() < deadline:
            offset = stream.tell()
            line = stream.readline()
            if not line.endswith("\n"):
                stream.seek(offset)
                time.sleep(.15)
                continue
            state = json.loads(line)["snapshot"]
            if state["revision"] <= after:
                continue
            last = state["phase"]
            if last == "faulted":
                raise AssertionError(state["message"])
            if last == phase:
                return state
    raise AssertionError(f"Expected {phase}, last phase was {last}")


class Launcher(unittest.TestCase):
    def test_remote_pair_play_stop_and_return_home(self):
        with host(ROOT) as (port, code, log, panel_action):
            shell("am", "start", "-W", "-n", PACKAGE + "/.LauncherActivity")
            wait_ui("连接并配对")
            shell("input", "text", f"10.0.2.2:{port}")
            shell("input", "keyevent", "TAB")
            shell("input", "text", code)
            shell("input", "keyevent", "TAB")
            wait_ui("连接并配对", focused=True)
            shell("input", "keyevent", "DPAD_CENTER")
            wait_ui("开始游戏", focused=True)
            # Require a new process to recover the address and pairing without user input.
            shell("am", "force-stop", PACKAGE)
            shell("am", "start", "-W", "-n", PACKAGE + "/.LauncherActivity")
            wait_ui("开始游戏", focused=True)
            shell("input", "keyevent", "DPAD_CENTER")
            playing = wait_state(log, "playing")
            self.assertGreater(playing["metrics"]["rendered_frames"], 0)
            self.assertGreater(playing["metrics"]["audio_played_frames"], 0)
            self.assertEqual(playing["stream_request"]["video"], dict(width=1280, height=720, fps=30))
            if ARCHIVE:
                panel_action("playing")
                shell("am", "force-stop", PACKAGE)
                lost = wait_state(log, "degraded", playing["revision"])
                shell("am", "start", "-W", "-n", PACKAGE + "/.LauncherActivity")
                # First disconnect should resume without another click. A second
                # loss in the same session must keep the explicit recovery action.
                playing = wait_state(log, "playing", lost["revision"])
                self.assertEqual(playing["token"]["generation"], 1)
                shell("am", "force-stop", PACKAGE)
                lost = wait_state(log, "degraded", playing["revision"])
                shell("am", "start", "-W", "-n", PACKAGE + "/.LauncherActivity")
                wait_ui("恢复连接", focused=True)
                shell("input", "keyevent", "DPAD_CENTER")
                playing = wait_state(log, "playing", lost["revision"])
                self.assertEqual(playing["token"]["generation"], 2)
                self.assertGreater(playing["metrics"]["rendered_frames"], 0)
                self.assertGreater(playing["metrics"]["audio_played_frames"], 0)
            shell("input", "keyevent", "MENU")
            wait_ui("继续游玩", focused=True)
            shell("input", "keyevent", "DPAD_DOWN")
            wait_ui("结束会话", focused=True)
            if ARCHIVE:
                # The confirm key must operate on the focused action after moving back, too.
                shell("input", "keyevent", "DPAD_UP")
                wait_ui("继续游玩", focused=True)
                shell("input", "keyevent", "DPAD_DOWN")
                wait_ui("结束会话", focused=True)
            shell("input", "keyevent", "DPAD_CENTER")
            idle = wait_state(log, "idle", playing["revision"])
            self.assertEqual(idle["resources"], {"host": "stopped", "client": "stopped"})
            wait_ui("开始游戏", focused=True)
            if panel_action:
                shell("input", "keyevent", "DPAD_CENTER")
                again = wait_state(log, "playing", idle["revision"])
                panel_action("stop")
                ended = wait_state(log, "idle", again["revision"])
                self.assertEqual(ended["resources"], {"host": "stopped", "client": "stopped"})
                wait_ui("开始游戏", focused=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("host", type=Path)
    parser.add_argument("--adb", type=Path)
    parser.add_argument("--package", type=Path)
    args = parser.parse_args()
    HOST = args.host.resolve(strict=True)
    ADB = args.adb
    ARCHIVE = args.package
    if ARCHIVE and not ADB:
        parser.error("--package requires --adb")
    unittest.main(argv=[__file__, "Launcher" if ADB else "Control"], verbosity=2)
