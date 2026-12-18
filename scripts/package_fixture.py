from contextlib import contextmanager
import hashlib
import os
from pathlib import Path
import shutil
import tempfile
import zipfile


def isolated_env(profile):
    env = {k: v for k, v in os.environ.items()
           if not k.upper().startswith(("LIVINGROOM_", "SOFALINK_", "PYTHON", "CARGO", "ANDROID_", "JAVA_"))}
    system = Path(env["SYSTEMROOT"])
    env["PATH"] = os.pathsep.join(map(str, [system / "System32", system]))
    env["LOCALAPPDATA"] = str(profile)
    return env


@contextmanager
def unpack(archive):
    with tempfile.TemporaryDirectory(prefix="sofaLink 中文 ") as tmp:
        root = Path(tmp)
        package = root / "解压 目录"
        if archive.is_dir():
            shutil.copytree(archive, package)
        else:
            with zipfile.ZipFile(archive) as bundle:
                bundle.extractall(package)
        cwd = root / "工作 目录"
        cwd.mkdir()
        profile = root / "用户 数据"
        profile.mkdir()
        yield package / "sofalink-host.exe", cwd, isolated_env(profile)


def contents(folder):
    return {p.relative_to(folder): hashlib.sha256(p.read_bytes()).digest()
            for p in folder.rglob("*") if p.is_file()}
