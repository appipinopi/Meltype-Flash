# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 appipinopi
from pathlib import Path
import tempfile
import subprocess
import unittest
import zipfile

ROOT = Path(__file__).resolve().parent.parent


class DistributionTests(unittest.TestCase):
    def run_package_linux(self, bundle, output, version, arch, formats):
        return subprocess.run(
            ["cargo", "run", "--locked", "-q", "-p", "meltype-cli",
             "--example", "package-linux", "--",
             str(bundle), str(output), "--version", version, "--arch", arch,
             "--formats", *formats],
            cwd=ROOT, capture_output=True, text=True)

    def linux_bundle(self, directory, machine):
        bundle = Path(directory) / 'bundle'
        bundle.mkdir()
        for name in ('meltype-ibus', 'meltype-flash', 'meltype-rs'):
            (bundle / name).write_bytes(b'\x7fELF\x02\x01' + b'\0' * 12 + machine.to_bytes(2, 'little'))
            (bundle / name).chmod(0o755)
        for name in ('icon.png', 'LICENSE', 'THIRD-PARTY-NOTICES.md'):
            (bundle / name).write_text('fixture')
        return bundle

    # deb/rpmの中身（依存・カタログ・spec・失敗時の後始末）は
    # rust/cli/examples/package-linux.rs の単体テストで確かめる。
    # ここでは実example経由でzipの内容とアーキテクチャ検査だけを見る。
    def test_linux_zip_contents_and_architecture(self):
        with tempfile.TemporaryDirectory() as directory:
            bundle = self.linux_bundle(directory, 183)
            output = Path(directory) / 'output'
            result = self.run_package_linux(bundle, output, '0.1.0-pre.2', 'amd64', ['zip'])
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('architecture', result.stderr)
            self.assertFalse(output.exists())
            result = self.run_package_linux(bundle, output, '0.1.0-pre.2', 'arm64', ['zip'])
            self.assertEqual(result.returncode, 0, result.stderr)
            with zipfile.ZipFile(output / 'Meltype-flash-Linux-arm64.zip') as archive:
                names = archive.namelist()
                self.assertIn('Meltype-flash-linux/meltype-flash', names)
                self.assertIn('Meltype-flash-linux/meltype-ibus', names)
                self.assertNotIn('Meltype-flash-linux/install.sh', names)
                # 実行権限がzipの外部属性に残る。
                info = archive.getinfo('Meltype-flash-linux/meltype-flash')
                self.assertTrue(info.external_attr >> 16 & 0o111)


if __name__ == '__main__':
    unittest.main()
