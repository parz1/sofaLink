"""Synchronize the product version across the two Rust workspaces and Android."""
import argparse
from pathlib import Path
import re
import subprocess
import tomllib

ROOT = Path(__file__).resolve().parents[1]
PROPERTIES = ROOT / "version.properties"
WORKSPACES = [(ROOT, "workspace"), (ROOT / "apps/media-host", None)]
VERSION = re.compile(r"(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-(alpha|beta|rc)\.([1-9]\d*))?", re.ASCII)


def rank(version):
    match = VERSION.fullmatch(version)
    if not match:
        raise ValueError("Expected X.Y.Z or X.Y.Z-alpha.N, -beta.N, -rc.N")
    a, b, c, stage, n = match.groups()
    values = (int(a), int(b), int(c), ("alpha", "beta", "rc", None).index(stage), int(n or 0))
    if max(values) > 65534:
        raise ValueError("Version component too large")
    return values


def current():
    fields = dict(line.split("=", 1) for line in PROPERTIES.read_text().splitlines())
    version = fields["version"]
    rank(version)
    code = int(fields["versionCode"])
    if not 1 <= code <= 2100000000:
        raise ValueError("Invalid Android version code")
    return version, code


def check(tag=None):
    version, code = current()
    if tag and tag != "v" + version:
        raise ValueError(f"Tag must be v{version}")
    for directory, section in WORKSPACES:
        manifest = tomllib.loads((directory / "Cargo.toml").read_text())
        if (manifest[section] if section else manifest)["package"]["version"] != version:
            raise ValueError(f"Version mismatch in {directory}/Cargo.toml")
        lock = tomllib.loads((directory / "Cargo.lock").read_text())
        for entry in lock["package"]:
            if entry["name"].startswith("sofalink-") and entry["version"] != version:
                raise ValueError(f"Stale {entry['name']} version in {directory}/Cargo.lock")
    print(f"sofaLink v{version} / Android {code}")


def bump(target):
    check()
    old, code = current()
    if rank(target) <= rank(old) or code >= 2100000000:
        raise ValueError("Both version and versionCode must increase")
    files = [PROPERTIES] + [folder / name for folder, _ in WORKSPACES
                            for name in ("Cargo.toml", "Cargo.lock")]
    backup = {file: file.read_bytes() for file in files}
    try:
        PROPERTIES.write_text(f"version={target}\nversionCode={code+1}\n")
        for directory, _ in WORKSPACES:
            path = directory / "Cargo.toml"
            path.write_text(path.read_text().replace(f'version = "{old}"', f'version = "{target}"', 1))
            subprocess.run(["cargo", "tree", "--offline", "--depth", "0"], cwd=directory,
                           check=True, stdout=subprocess.DEVNULL)
        check()
    except BaseException:
        for path, data in backup.items():
            path.write_bytes(data)
        raise


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--tag")
    group.add_argument("--bump")
    args = parser.parse_args()
    if args.bump:
        bump(args.bump)
    else:
        check(args.tag)
