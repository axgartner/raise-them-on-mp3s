import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

from scripts import release


class ReleaseSmokeTest(unittest.TestCase):
    def test_windows_uses_system_path_with_normalized_environment(self):
        scratch = Path("_temp")
        scratch.mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(dir=scratch) as temp:
            root = Path(temp).resolve()
            archive = root / "MusicGrab-windows-x64.zip"
            with zipfile.ZipFile(archive, "w") as out:
                out.writestr("MusicGrab.exe", b"fixture")
            check = root / "Unpacked test"
            system_root = r"D:\Windows"
            env = {"SYSTEMROOT": system_root, "PATH": "build-tools"}
            with patch.dict(release.os.environ, env, clear=True), patch.object(release.subprocess, "run") as run:
                run.return_value.returncode = 0
                release.smoke_test("windows-x64", archive, check)
                self.assertEqual(run.call_args.args[0], [check / "MusicGrab.exe", "--self-test"])
                self.assertEqual(run.call_args.kwargs["env"]["PATH"], str(Path(system_root) / "System32"))
                self.assertEqual((check / "MusicGrab.exe").read_bytes(), b"fixture")
