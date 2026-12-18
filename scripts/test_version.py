"""Exercise the release CLI on disposable, dependency-free Rust workspaces."""
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


class ProductVersion(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        (self.root / "scripts").mkdir()
        shutil.copyfile(Path(__file__).with_name("version.py"), self.root / "scripts/version.py")
        self.version = self.root / "version.properties"
        self.version.write_text("version=0.2.0-alpha.9\nversionCode=8\n")
        self.media = self.root / "apps/media-host"
        for directory, name, manifest in [
            (self.root, "host", '[workspace]\n[workspace.package]\nversion = "0.2.0-alpha.9"\n'
                                '[package]\nversion.workspace = true'),
            (self.media, "media", '[workspace]\n[package]\nversion = "0.2.0-alpha.9"'),
        ]:
            (directory / "src").mkdir(parents=True)
            (directory / "src/lib.rs").touch()
            (directory / "Cargo.toml").write_text(f'{manifest}\nname = "sofalink-{name}"\nedition = "2024"\n')
            subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=directory, check=True)

    def cli(self, *args, success=True):
        result = subprocess.run([sys.executable, "scripts/version.py", *args], cwd=self.root,
                                capture_output=True, text=True)
        self.assertEqual(result.returncode == 0, success, result.stderr)
        return result.stderr

    def test_numeric_promotion_and_tags(self):
        self.cli("--bump", "0.2.0-alpha.10")
        self.cli("--tag", "v0.2.0-alpha.10")
        self.cli("--tag", "v0.2.0-alpha.9", success=False)
        self.cli("--bump", "0.2.0-alpha.09", success=False)
        self.cli("--bump", "0.2.0")
        self.cli("--bump", "0.2.0-rc.1", success=False)
        self.assertEqual(self.version.read_text(), "version=0.2.0\nversionCode=10\n")
        self.cli("--tag", "v0.2.0")

    def test_broken_second_build_rolls_back_both_workspaces(self):
        (self.media / "src/lib.rs").unlink()
        files = [self.version, *self.root.rglob("Cargo.*")]
        before = {p: p.read_bytes() for p in files}
        self.cli("--bump", "0.3.0", success=False)
        self.assertEqual(before, {p: p.read_bytes() for p in files})


if __name__ == "__main__":
    unittest.main()
