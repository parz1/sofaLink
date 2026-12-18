"""Windows preview package acceptance. Never use the operator's real pairing or Steam."""
import argparse
import json
from pathlib import Path
import re
import subprocess

from check_tv import exchange
from package_fixture import contents, unpack


def verify_panel_controls(exe, options):
    # The private pipe has no reason to emit a code during background updates.
    with subprocess.Popen([exe, "--panel", "--emulator-test", "--run-seconds", "10"],
                          stdin=subprocess.PIPE, **options) as child:
        def send(action, **fields):
            child.stdin.write(json.dumps(dict(action=action, **fields)) + "\n")
            child.stdin.flush()

        def wait_for(condition):
            for _ in range(12):
                frame = json.loads(child.stdout.readline())
                if condition(frame):
                    return frame
            raise AssertionError("Expected local state transition")

        try:
            first = wait_for(lambda f: True)
            if first.get("code") or first["paired"]:
                raise AssertionError("Unexpected credential in background status")
            send("show")
            code = wait_for(lambda f: f.get("code"))["code"]
            port = first["port"]
            key = exchange(port, "pair", pair_code=code)["paired_key"]
            exchange(port, "poll", key=key)
            ready = wait_for(lambda f: f["paired"] and f.get("token") is not None)
            if not ready["forget"] or key in json.dumps(ready) or ready.get("code"):
                raise AssertionError("Unexpected paired status")
            send("stop", token=dict(session=20, generation=20))
            stale = wait_for(lambda f: f.get("error"))
            if stale["phase"] != "idle":
                raise AssertionError("Stale stop changed session")
            send("forget")
            wait_for(lambda f: not f["paired"] and f.get("code"))
            if not exchange(port, "poll", key=key)["pairing_required"]:
                raise AssertionError("Revoked credentials were still accepted")
        finally:
            child.stdin.close()
            if child.wait(timeout=6):
                raise AssertionError("Control channel loss did not shut down cleanly")


def verify(archive):
    with unpack(archive) as (exe, cwd, env):
        home = Path(env["LOCALAPPDATA"]) / "sofaLink" / "local"
        direct = exe.with_name("sofalink-direct.exe")
        options = dict(cwd=cwd, env=env, text=True, encoding="utf-8", errors="replace",
                       stdout=subprocess.PIPE, stderr=subprocess.PIPE)

        def invoke(*args):
            return subprocess.run([exe, *args], timeout=20, **options)

        for asset in (direct, exe.parent / "scripts/windows-audio.cs"):
            asset.rename(cwd / asset.name)
            missing = invoke("--check")
            if not missing.returncode or asset.name not in missing.stderr:
                raise AssertionError(f"Missing {asset.name} must be reported even with a copy in cwd")
            (cwd / asset.name).rename(asset)
        initial = contents(exe.parent)
        expected = {"sofaLink.exe", "sofalink-host.exe", "sofalink-direct.exe", "LICENSE", "QUICKSTART.txt",
                    "SECURITY.md", "THIRD_PARTY_NOTICES.md", "scripts/steam-session.ps1",
                    "scripts/audio-mute.ps1", "scripts/audio-route.ps1", "scripts/windows-audio.cs"}
        if {name.as_posix() for name in initial} != expected:
            raise AssertionError("Unexpected or missing package files")
        check = invoke("--check")
        if check.returncode or "Direct" not in check.stdout:
            raise AssertionError(f"Package check failed {check.returncode} {check.stderr}")
        if (home / "host-pairing.json").exists():
            raise AssertionError("Self-test must not pair")
        shell = Path(env["SYSTEMROOT"]) / "System32/WindowsPowerShell/v1.0/powershell.exe"
        for helper in ("audio-mute.ps1", "steam-session.ps1"):
            inspection = subprocess.run(
                [shell, "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass",
                 "-File", exe.parent / "scripts" / helper, "-Action", "Inspect"],
                **(options | dict(env=env | {"SOFALINK_STATE_ROOT": str(home.parent)})), timeout=15)
            if inspection.returncode:
                raise AssertionError(f"Cannot inspect {helper}: {inspection.stderr}")
        if not (home / "audio-mute.lock").exists():
            raise AssertionError("PowerShell state is outside the profile")
        env.update(SOFALINK_MEDIA_BACKEND="Python", SOFALINK_RUST_HOST="missing",
                   LIVINGROOM_INPUT_WINDOW="invalid")
        verify_panel_controls(exe, options)
        launch = ["--bind", "127.0.0.1:0", "--run-seconds", "3"]
        with subprocess.Popen([exe, *launch], **options) as process:
            code = re.fullmatch(r"sofaLink pairing code: (\d{6}) .*", process.stdout.readline().strip())
            address = re.fullmatch(r"sofaLink host listening on 127\.0\.0\.1:(\d+)",
                                   process.stdout.readline().strip())
            if not code or not address:
                raise AssertionError("Missing initial pairing or listener")
            port = int(address[1])
            key = exchange(port, "pair", pair_code=code[1])["paired_key"]
            pairing = home / "host-pairing.json"
            saved = pairing.read_bytes()
            duplicate = invoke(*launch, "--reset-pairing")
            if not duplicate.returncode or "already running" not in duplicate.stderr or pairing.read_bytes() != saved:
                raise AssertionError("Second instance must not reset the running host")
            if "snapshot" not in exchange(port, "poll", key=key):
                raise AssertionError("Authenticated poll failed")
            if process.wait(timeout=10):
                raise AssertionError("Main instance failed")
        # Only kill this fixture's idle process. An interrupted lock must release,
        # and a new installation must reuse the profile rather than the old cwd.
        with subprocess.Popen([exe, *launch], **options) as idle:
            try:
                if "paired TV loaded" not in idle.stdout.readline():
                    raise AssertionError("Saved TV missing before simulated interruption")
                port = int(idle.stdout.readline().rsplit(":", 1)[-1])
                if "snapshot" not in exchange(port, "poll", key=key):
                    raise AssertionError("Saved credential rejected")
            finally:
                idle.kill()
                idle.wait(timeout=5)
        relocated = cwd.parent / "新版本 主机"
        exe.parent.rename(relocated)
        exe = relocated / exe.name
        again = invoke("--bind", "127.0.0.1:0", "--run-seconds", "0")
        if again.returncode or "paired TV loaded" not in again.stdout:
            raise AssertionError("Restart failed to reuse pairing")
        reset = invoke("--bind", "127.0.0.1:0", "--run-seconds", "0", "--reset-pairing")
        if reset.returncode or pairing.exists() or "pairing code" not in reset.stdout:
            raise AssertionError("Reset failed")
        if contents(exe.parent) != initial or list(cwd.iterdir()):
            raise AssertionError("Package or working directory was changed")
        logs = b"".join(p.read_bytes() for p in home.glob("*.jsonl"))
        if not logs or key.encode() in logs or b"pair_code" in logs:
            raise AssertionError("Missing evidence or credential in diagnostics")
        print("PASS portable host, Direct, isolated paths, pairing, ownership, restart and reset")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("archive", type=Path)
    verify(parser.parse_args().archive.resolve(strict=True))
