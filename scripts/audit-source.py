"""Audit the prospective source tree without modifying the Git index or contacting GitHub."""
import argparse
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
TOOLS = ROOT / "local/publication-audit"


def files(*options):
    output = subprocess.check_output(["git", "ls-files", "-z", *options], cwd=ROOT)
    return {Path(item.decode("utf-8")) for item in output.split(b"\0") if item}


def tool(name, fallback):
    exe = shutil.which(name) or (TOOLS / fallback)
    if not Path(exe).is_file():
        raise SystemExit(f"Install {name} on PATH or under local/publication-audit")
    return str(exe)


def run(*args):
    subprocess.run(args, cwd=ROOT, check=True)


def audit(require_clean):
    secrets = tool("gitleaks", "gitleaks.exe")
    workflows = tool("actionlint", "actionlint/actionlint.exe")
    unknown = files("--others", "--exclude-standard")
    paths = (files("--cached") - files("--deleted")) | unknown
    print(f"Snapshot includes {len(paths)} files, {len(unknown)} untracked", flush=True)
    for rel in paths | files("--cached"):
        if (rel.parts[0].lower() in {"local", "target", ".git"}
                or rel.name.lower() in {"config.local.json", "local.properties", ".env"}
                or rel.name.lower().startswith(".env.")
                or rel.suffix.lower() in {".p12", ".pfx", ".key", ".pem", ".jks", ".keystore",
                                         ".apk", ".aab", ".dll", ".exe", ".pdb", ".log"}):
            raise SystemExit(f"Remove private or generated path before export: {rel}")
    run(workflows, *map(str, sorted((ROOT / ".github/workflows").glob("*.yml"))))
    run(secrets, "git", "--redact", "--no-banner", "--log-opts=--all", ".")
    TOOLS.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory(dir=TOOLS, prefix="review-") as temp:
        for rel in paths:
            source = ROOT / rel
            if source.resolve() != source or not source.is_file():
                raise SystemExit(f"Review non-regular path: {rel}")
            target = Path(temp) / rel
            target.parent.mkdir(exist_ok=True, parents=True)
            shutil.copyfile(source, target)
        run(secrets, "dir", "--redact", "--no-banner", temp)
        subprocess.run(["python", "scripts/version.py"], cwd=temp, check=True)
        for manifest in ("Cargo.toml", "apps/media-host/Cargo.toml"):
            subprocess.run(["cargo", "metadata", "--no-deps", "--locked", "--format-version", "1",
                            "--manifest-path", manifest], cwd=temp, stdout=subprocess.DEVNULL, check=True)
    if subprocess.check_output(["git", "status", "--porcelain"], cwd=ROOT):
        print("Working tree differs from HEAD. The reviewed snapshot is not a committed release.")
        if require_clean:
            raise SystemExit(1)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--require-clean", action="store_true")
    audit(parser.parse_args().require_clean)
