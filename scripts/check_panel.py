"""Windows UI Automation against the extracted, loopback-only desktop host."""
from contextlib import contextmanager
import json
import os
from pathlib import Path
import re
import subprocess
import time

from package_fixture import unpack

DRIVER = Path(__file__).parent / "fixtures/panel.ps1"
SHELL = Path(os.environ["SYSTEMROOT"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"


@contextmanager
def panel(exe, profile, cwd, env, live_updates=False):
    # Keep the UI driver in the test environment. Only the installed app gets the isolated one.
    args = [exe, "--emulator-test"]
    process = subprocess.Popen(args, cwd=cwd, env=env)

    def action(name):
        output = subprocess.run([SHELL, "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass",
                                 "-File", DRIVER, str(process.pid), name], capture_output=True,
                                encoding="utf-8", errors="replace", timeout=24 if name == "updates-live" else 8)
        if output.returncode:
            raise RuntimeError(f"Panel action {name} unavailable")
        return json.loads(output.stdout) if name in ("read", "updates", "updates-live") else None

    def wait(condition, description):
        deadline = time.monotonic() + 16
        while time.monotonic() < deadline:
            if process.poll() is not None:
                raise RuntimeError(f"Panel exited early ({process.returncode})")
            try:
                info = action("read")
            except RuntimeError:
                time.sleep(.25)
                continue
            if condition(info):
                return info
            time.sleep(.2)
        raise AssertionError(f"Timed out waiting for {description}")

    def playable(info):
        return (info.get("Headline") == "正在串流" and info.get("Resolution") == "1280 × 720"
                and "fps" in info.get("Fps", "") and "ms" in info.get("Delay", "")
                # WPF may expose a collapsed TextBlock to UI Automation.
                and info.get("Code", "") in ("", "—"))

    def session(name):
        if name == "idle":
            wait(lambda i: i.get("Headline") == "电视已配对", "paired home")
        else:
            wait(playable, "live video, FPS and latency")
            if name == "stop":
                action("stop")

    def pairing(info):
        return (re.fullmatch(r"\d{3} \d{3}", info.get("Code", "")) and
                info.get("GpuMark") == "可用" and info.get("Address", "").startswith("10.0.2.2:"))

    try:
        first = wait(pairing, "loopback address, code and NVENC")
        updates = action("updates-live" if live_updates else "updates")
        properties = (DRIVER.parents[2] / "version.properties").read_text().splitlines()
        version = dict(line.split("=", 1) for line in properties)["version"]
        if updates["version"].split()[-1] != version:
            raise AssertionError("Wrong version in update window")
        if live_updates and not updates["result"].startswith(("此渠道暂时没有", "有新版本 ")):
            raise AssertionError(f"GitHub check failed: {updates['result']}")
        action("renew")
        second = wait(lambda i: pairing(i) and i["Code"] != first["Code"], "new pairing code")
        port = int(second["Address"].split(":")[1])
        from check_tv import exchange
        if "paired_key" in exchange(port, "pair", pair_code=first["Code"].replace(" ", "")):
            raise AssertionError("Old code accepted after local renewal")
        action("hide")
        time.sleep(.35)
        try:
            action("read")
        except RuntimeError:
            pass
        else:
            raise AssertionError("Panel is still visible")
        if process.poll() is not None or not exchange(port, "poll")["pairing_required"]:
            raise AssertionError("Hidden host lost its listener")
        subprocess.run(args, cwd=cwd, env=env, check=True, timeout=7)
        wait(lambda i: pairing(i) and i["Code"] == second["Code"], "original instance restored")
        logs = list((profile / "local").glob("host-state-*.jsonl"))
        if len(logs) != 1:
            raise AssertionError("Expected a single host")
        yield port, second["Code"].replace(" ", ""), logs[0], session
    finally:
        if process.poll() is None:
            try:
                action("exit")
                process.wait(timeout=35)
            finally:
                if process.poll() is None:
                    process.kill()
                    process.wait()
        if process.returncode:
            raise RuntimeError(f"Panel shutdown failed ({process.returncode})")
        deadline = time.monotonic() + 5
        while list((profile / "local").glob("host-state-*.jsonl")) and time.monotonic() < deadline:
            try:
                with (profile / "local/host.lock").open("rb"):
                    break
            except PermissionError:
                time.sleep(.1)
        else:
            raise AssertionError("Host ownership was not released")


if __name__ == "__main__":
    import sys
    with unpack(Path(sys.argv[1])) as (binary, cwd, env):
        profile = Path(env["LOCALAPPDATA"]) / "sofaLink-emulator"
        with panel(binary.with_name("sofaLink.exe"), profile, cwd, env, "--live" in sys.argv[2:]):
            print("PASS desktop pairing, updates, GPU, tray, duplicate launch")
