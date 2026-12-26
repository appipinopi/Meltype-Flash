// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! 未署名の実機用・Simulator用iOSアプリをビルドする (旧 ios/build.sh)。
//!
//! 使い方: cargo run --locked -p meltype-cli --example ios-build

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

fn repo_root() -> PathBuf {
    // cargo経由の実行ではマニフェスト位置からリポジトリのルートが分かる。
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    root.canonicalize().unwrap_or(root)
}

fn run(root: &Path, program: &str, args: &[&str]) -> Result<(), String> {
    let status = Command::new(program)
        .args(args)
        .current_dir(root)
        .status()
        .map_err(|e| format!("{program}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} が失敗しました ({status})"))
    }
}

fn build(root: &Path) -> Result<(), String> {
    run(
        root,
        "rustup",
        &[
            "target",
            "add",
            "aarch64-apple-ios",
            "aarch64-apple-ios-sim",
        ],
    )?;
    for (target, platform) in [
        ("aarch64-apple-ios", "iphoneos"),
        ("aarch64-apple-ios-sim", "iphonesimulator"),
    ] {
        run(
            root,
            "cargo",
            &[
                "build",
                "-p",
                "meltype-ios",
                "--release",
                "--locked",
                "--target",
                target,
            ],
        )?;
        let lib_dir = root.join("ios/lib").join(platform);
        fs::create_dir_all(&lib_dir).map_err(|e| e.to_string())?;
        fs::copy(
            root.join(format!("target/{target}/release/libmeltype_ios.a")),
            lib_dir.join("libmeltype_ios.a"),
        )
        .map_err(|e| e.to_string())?;
    }
    run(root, "xcodegen", &["generate", "--spec", "ios/project.yml"])?;
    for sdk in ["iphoneos", "iphonesimulator"] {
        let derived = root.join(format!("ios/build/{sdk}"));
        run(
            root,
            "xcodebuild",
            &[
                "-project",
                "ios/MeltypeFlash.xcodeproj",
                "-scheme",
                "MeltypeFlash",
                "-sdk",
                sdk,
                "-configuration",
                "Release",
                "-derivedDataPath",
                &derived.to_string_lossy(),
                "CODE_SIGNING_ALLOWED=NO",
                "build",
            ],
        )?;
    }
    fs::create_dir_all(root.join("dist")).map_err(|e| e.to_string())?;
    run(
        root,
        "ditto",
        &[
            "-c",
            "-k",
            "--sequesterRsrc",
            "--keepParent",
            "ios/build/iphonesimulator/Build/Products/Release-iphonesimulator/MeltypeFlash.app",
            "dist/Meltype-flash-iOS-Simulator-arm64.zip",
        ],
    )?;
    // IPA化は同じexample群の ios-package を使う (旧 ios/package.py)。
    run(
        root,
        "cargo",
        &[
            "run",
            "--locked",
            "-p",
            "meltype-cli",
            "--example",
            "ios-package",
            "--",
            "ios/build/iphoneos/Build/Products/Release-iphoneos/MeltypeFlash.app",
            "dist/Meltype-flash-iOS-unsigned.ipa",
        ],
    )?;
    println!(
        "Built unsigned device and simulator applications. A device build needs Apple signing before installation."
    );
    Ok(())
}

fn main() -> ExitCode {
    match build(&repo_root()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
