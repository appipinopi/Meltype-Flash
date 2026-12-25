// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! Collect the required platforms from one successful workflow run.
//!
//! 使い方: cargo run --locked -p meltype-cli --example collect-rust-release -- <入力> <出力>

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const ASSETS: &[(&str, &str)] = &[
    (
        "Meltype-flash-Windows-x64.zip",
        "release-windows/Meltype-flash-Windows-x64.zip",
    ),
    (
        "Meltype-flash-Shunti-Windows-x64.zip",
        "release-windows/Meltype-flash-Shunti-Windows-x64.zip",
    ),
    (
        "Meltype-flash-Windows-x64-setup.exe",
        "release-windows/Meltype-flash-Windows-x64-setup.exe",
    ),
    (
        "Meltype-flash-Linux-x64.tar.gz",
        "release-linux/Meltype-flash-Linux-x64.tar.gz",
    ),
    (
        "Meltype-flash-Linux-x64.deb",
        "release-linux/Meltype-flash-Linux-x64.deb",
    ),
    (
        "Meltype-flash-Shunti-Linux-x64.tar.gz",
        "release-linux/Meltype-flash-Shunti-Linux-x64.tar.gz",
    ),
    (
        "Meltype-flash-Linux-x64.rpm",
        "release-linux/Meltype-flash-Linux-x64.rpm",
    ),
    (
        "Meltype-flash-macOS-arm64.zip",
        "release-macos-arm64/Meltype-flash-macOS-arm64.zip",
    ),
    (
        "Meltype-flash-macOS-x64.zip",
        "release-macos-x64/Meltype-flash-macOS-x64.zip",
    ),
    (
        "Meltype-flash-Shunti-macOS-arm64.zip",
        "release-macos-arm64/Meltype-flash-Shunti-macOS-arm64.zip",
    ),
    (
        "Meltype-flash-Shunti-macOS-x64.zip",
        "release-macos-x64/Meltype-flash-Shunti-macOS-x64.zip",
    ),
    (
        "Meltype-flash-ChromeOS.zip",
        "Meltype-ChromeOS-preview/chromeos-preview.zip",
    ),
    (
        "Meltype-flash-iOS-Simulator-arm64.zip",
        "release-ios/Meltype-flash-iOS-Simulator-arm64.zip",
    ),
    (
        "Meltype-flash-iOS-unsigned.ipa",
        "release-ios/Meltype-flash-iOS-unsigned.ipa",
    ),
    (
        "Meltype-flash-iOS-source.zip",
        "release-ios/Meltype-flash-iOS-source.zip",
    ),
];

fn find_apks(dir: &Path, found: &mut Vec<PathBuf>) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                find_apks(&path, found);
            } else if path.file_name().is_some_and(|name| name == "app-debug.apk") {
                found.push(path);
            }
        }
    }
}

fn collect(source: &Path, output: &Path) -> Result<(), String> {
    let mut apk = Vec::new();
    find_apks(&source.join("meltype-rust-android-debug"), &mut apk);
    if apk.len() != 1 {
        return Err(format!(
            "Expected one Android application APK, found {}",
            apk.len()
        ));
    }
    let mut inputs: BTreeMap<&str, PathBuf> = ASSETS
        .iter()
        .map(|(name, path)| (*name, source.join(path)))
        .collect();
    inputs.insert("Meltype-flash-Android-debug.apk", apk.remove(0));
    for path in inputs.values() {
        if !path.is_file() || fs::metadata(path).map(|m| m.len()).unwrap_or(0) == 0 {
            return Err(format!("Missing or empty asset: {}", path.display()));
        }
    }
    fs::create_dir(output).map_err(|e| e.to_string())?;
    let mut hashes = String::new();
    for (name, path) in &inputs {
        let target = output.join(name);
        fs::copy(path, &target).map_err(|e| e.to_string())?;
        let digest = Sha256::digest(fs::read(&target).map_err(|e| e.to_string())?);
        hashes.push_str(&format!("{digest:x}  {name}\n"));
    }
    fs::write(output.join("SHA256SUMS.txt"), hashes).map_err(|e| e.to_string())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 2 {
        eprintln!("使い方: collect-rust-release <入力ディレクトリ> <出力ディレクトリ>");
        return ExitCode::FAILURE;
    }
    match collect(Path::new(&args[0]), Path::new(&args[1])) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(source: &Path) {
        let paths = [
            "release-windows/Meltype-flash-Windows-x64.zip",
            "release-windows/Meltype-flash-Windows-x64-setup.exe",
            "release-windows/Meltype-flash-Shunti-Windows-x64.zip",
            "release-linux/Meltype-flash-Linux-x64.tar.gz",
            "release-linux/Meltype-flash-Linux-x64.deb",
            "release-linux/Meltype-flash-Linux-x64.rpm",
            "release-linux/Meltype-flash-Shunti-Linux-x64.tar.gz",
            "release-macos-arm64/Meltype-flash-macOS-arm64.zip",
            "release-macos-x64/Meltype-flash-macOS-x64.zip",
            "release-macos-arm64/Meltype-flash-Shunti-macOS-arm64.zip",
            "release-macos-x64/Meltype-flash-Shunti-macOS-x64.zip",
            "Meltype-ChromeOS-preview/chromeos-preview.zip",
            "meltype-rust-android-debug/android/app/build/outputs/apk/debug/app-debug.apk",
            "release-ios/Meltype-flash-iOS-Simulator-arm64.zip",
            "release-ios/Meltype-flash-iOS-unsigned.ipa",
            "release-ios/Meltype-flash-iOS-source.zip",
            "release-ios/README-iOS.md",
        ];
        for path in paths {
            let file = source.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, b"fixture").unwrap();
        }
        // Instrumentation APKs must never be distributed as the application.
        fs::write(
            source.join("meltype-rust-android-debug/app-debug-androidTest.apk"),
            b"test",
        )
        .unwrap();
    }

    #[test]
    fn all_platforms_and_checksums() {
        let dir = tempfile::tempdir().unwrap();
        let (source, output) = (dir.path().join("inputs"), dir.path().join("output"));
        fixture(&source);
        collect(&source, &output).unwrap();
        assert_eq!(fs::read_dir(&output).unwrap().count(), 17);
        assert_eq!(
            fs::read_to_string(output.join("SHA256SUMS.txt"))
                .unwrap()
                .lines()
                .count(),
            16
        );
        assert_eq!(
            fs::read(output.join("Meltype-flash-Android-debug.apk")).unwrap(),
            b"fixture"
        );
        assert!(!output.join("README-iOS.md").exists());
    }

    #[test]
    fn missing_platform_prevents_staging() {
        let dir = tempfile::tempdir().unwrap();
        let (source, output) = (dir.path().join("inputs"), dir.path().join("output"));
        fixture(&source);
        fs::remove_file(source.join("release-macos-x64/Meltype-flash-macOS-x64.zip")).unwrap();
        assert!(collect(&source, &output).is_err());
        assert!(!output.exists());
    }

    #[test]
    fn ambiguous_apk_prevents_staging() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("inputs");
        fixture(&source);
        fs::write(
            source.join("meltype-rust-android-debug/app-debug.apk"),
            b"wrong",
        )
        .unwrap();
        assert!(collect(&source, &dir.path().join("output")).is_err());
    }

    #[test]
    fn missing_ios_prevents_staging() {
        let dir = tempfile::tempdir().unwrap();
        let (source, output) = (dir.path().join("inputs"), dir.path().join("output"));
        fixture(&source);
        fs::remove_file(source.join("release-ios/Meltype-flash-iOS-unsigned.ipa")).unwrap();
        assert!(collect(&source, &output).is_err());
        assert!(!output.exists());
    }

    #[test]
    fn missing_linux_format_prevents_staging() {
        for name in ["Meltype-flash-Linux-x64.deb", "Meltype-flash-Linux-x64.rpm"] {
            let dir = tempfile::tempdir().unwrap();
            let (source, output) = (dir.path().join("inputs"), dir.path().join("output"));
            fixture(&source);
            fs::remove_file(source.join("release-linux").join(name)).unwrap();
            assert!(collect(&source, &output).is_err(), "{name}");
            assert!(!output.exists(), "{name}");
        }
    }

    #[test]
    fn benchmark_images_are_not_collected() {
        let dir = tempfile::tempdir().unwrap();
        let (source, output) = (dir.path().join("inputs"), dir.path().join("output"));
        fixture(&source);
        fs::write(source.join("release-windows/speed-1.png"), b"image").unwrap();
        fs::write(source.join("cpu.png"), b"image").unwrap();
        collect(&source, &output).unwrap();
        assert!(fs::read_dir(&output)
            .unwrap()
            .flatten()
            .all(|e| e.path().extension().is_none_or(|ext| ext != "png")));
    }
}
