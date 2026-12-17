"""Offline release gates. No network, GitHub token or device access."""
import contextlib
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

    @contextlib.contextmanager
    def local_build(self, platform):
        # Run pack against inert bytes. Tests never start an artifact process.
        workspace = self.source.parent / "local build"
        workspace.mkdir()
        current = release.version()
        for name in release.DOCS:
            dest = workspace / name
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(Path(name).read_bytes())
        binary = Path("target", release.PLATFORMS[platform][1], "release", release.executable(platform))
        with contextlib.chdir(workspace):
            binary.parent.mkdir(parents=True)
            binary.write_bytes(b"stand-in for local build")
            Path("target", release.NOTICES).write_text("test notice")
            with patch("release.version", return_value=current):
                yield binary, Path("dist", release.filename(platform))

    def test_pack_checks_exact_local_bytes_before_staging(self):
        with self.local_build("windows-x64") as (binary, archive):
            def offline(exe):
                self.assertEqual(exe.read_bytes(), binary.read_bytes())
                self.assertNotEqual(exe.resolve(), binary.resolve())
                self.assertFalse(archive.exists())

            with patch("release.smoke", side_effect=offline) as run:
                release.pack("windows-x64")
                run.assert_called_once()
            self.assertEqual(release.contents(archive, "windows-x64")["rigzen.exe"], binary.read_bytes())
            sidecar = Path(str(archive) + ".sha256")
            self.assertEqual(sidecar.read_text(), release.checksum(archive))
            archive.unlink()
            with self.assertRaisesRegex(ValueError, "Existing package"):
                release.pack("windows-x64")
            self.assertFalse(archive.exists())
            self.assertTrue(sidecar.exists())

    def test_checkout_only_doc_link_blocks_pack_before_smoke(self):
        with self.local_build("windows-x64") as (_, archive):
            Path("local.md").write_text("only in the checkout", encoding="utf-8")
            with Path("docs/qc.md").open("a", encoding="utf-8") as guide:
                guide.write("\n[Checked-in file](../local.md#section)\n")
            with patch("release.smoke") as smoke:
                with self.assertRaisesRegex(ValueError, "Unpackaged link in docs/qc.md"):
                    release.pack("windows-x64")
                smoke.assert_not_called()
            self.assertFalse(archive.exists())

    def test_rehearsal_failure_cannot_publish_a_package(self):
        with self.local_build("linux-arm64") as (_, archive):
            with patch("release.smoke", side_effect=ValueError("rehearsal failed")):
                with self.assertRaisesRegex(ValueError, "rehearsal failed"):
                    release.pack("linux-arm64")
            self.assertFalse(archive.exists())
            self.assertFalse(Path(str(archive) + ".sha256").exists())

    def test_different_archived_binary_is_never_started(self):
        with self.local_build("macos-x64") as (binary, archive):
            write = release.write_archive

            def different(*args):
                write(*args)
                binary.write_bytes(b"different build")

            with patch("release.write_archive", side_effect=different), patch("release.smoke") as run:
                with self.assertRaisesRegex(ValueError, "differs from build"):
                    release.pack("macos-x64")
                run.assert_not_called()
            self.assertFalse(archive.exists())

    def test_collect_does_not_execute_downloaded_packages(self):
        with patch("release.subprocess.check_output") as run, patch("release.smoke") as smoke:
            release.collect(self.source, self.out)
            run.assert_not_called()
            smoke.assert_not_called()

    def test_mismatched_release_tag_stops_before_build(self):
        with patch("release.version", return_value="1.2.3"):
            with self.assertRaisesRegex(ValueError, "Tag"):
                release.plan("refs/tags/v1.2.4")
