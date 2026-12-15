"""Offline release gates. No network, GitHub token or device access."""
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import release


class ReleaseChecks(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        root = Path(temp.name)
        self.source = root / "artifacts"
        self.out = root / "release"
        for platform in release.PLATFORMS:
            folder = self.source / platform
            folder.mkdir(parents=True)
            archive = folder / release.filename(platform)
            files = {name: Path(name).read_bytes() for name in release.DOCS}
            files[release.NOTICES] = b"test notice"
            files[release.executable(platform)] = b"demo executable"
            if archive.suffix == ".zip":
                with zipfile.ZipFile(archive, "w") as z:
                    for name, data in files.items():
                        z.writestr(name, data)
                self.windows = archive
            else:
                with tarfile.open(archive, "w:gz") as tar:
                    for name, data in files.items():
                        f = root / "input"
                        f.write_bytes(data)
                        entry = tar.gettarinfo(str(f), arcname=name)
                        entry.mode = 0o755
                        with f.open("rb") as stream:
                            tar.addfile(entry, stream)
            self.sidecar(archive)

    def sidecar(self, path):
        Path(str(path) + ".sha256").write_text(release.checksum(path), encoding="ascii")

    def test_release_has_one_checksum_for_each_platform(self):
        release.collect(self.source, self.out)
        sums = (self.out / "SHA256SUMS").read_text().splitlines()
        self.assertEqual(len(sums), len(release.PLATFORMS))
        for platform in release.PLATFORMS:
            archive = self.out / release.filename(platform)
            self.assertIn(release.checksum(archive).strip(), sums)

    def test_partial_matrix_cannot_stage(self):
        self.windows.parent.rename(self.source / "unexpected")
        with self.assertRaisesRegex(ValueError, "matrix"):
            release.collect(self.source, self.out)
        self.assertFalse(self.out.exists())

    def test_byte_change_cannot_stage(self):
        with self.windows.open("ab") as stream:
            stream.write(b"accidental change")
        with self.assertRaisesRegex(ValueError, "Checksum"):
            release.collect(self.source, self.out)

    def test_checksum_alone_cannot_authorize_extra_files(self):
        with zipfile.ZipFile(self.windows, "a") as z:
            z.writestr("other.txt", b"unexpected file")
        self.sidecar(self.windows)
        with self.assertRaisesRegex(ValueError, "contents"):
            release.collect(self.source, self.out)

    def test_mismatched_release_tag_stops_before_build(self):
        with patch("release.version", return_value="1.2.3"):
            with self.assertRaisesRegex(ValueError, "Tag"):
                release.plan("refs/tags/v1.2.4")
