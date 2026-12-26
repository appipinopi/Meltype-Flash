// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! Linux IBus版の配布フォルダーとtar.gzを組み立てる（旧rust/build-linux.sh）。
//! 導入は同梱の meltype-flash --ibus-install で行うため、install.shは含めない。

use crate::common::{copy_file, is_executable, repo_root, run};
use std::fs;
use std::path::{Path, PathBuf};

/// 配布フォルダーに入れるファイル（mozc/配下を除く）。
pub const BUNDLE_FILES: &[&str] = &[
    "meltype-ibus",
    "meltype-flash",
    "meltype-rs",
    "LICENSE",
    "THIRD-PARTY-NOTICES.md",
    "README.md",
    "MIGRATION.md",
    "icon.png",
];
const MOZC_FILES: &[&str] = &[
    "meltype_mozc_helper",
    "MOZC-LICENSE.txt",
    "MOZC-CREDITS.html",
];

fn check_required_mozc(root: &Path, required: bool) -> Result<(), String> {
    if !required {
        return Ok(());
    }
    for file in MOZC_FILES {
        let path = root.join("native/mozc/bin/linux").join(file);
        let nonempty = fs::metadata(&path)
            .map(|metadata| metadata.is_file() && metadata.len() > 0)
            .unwrap_or(false);
        if !nonempty {
            return Err(format!("Missing required Mozc file: {file}"));
        }
    }
    if !is_executable(&root.join("native/mozc/bin/linux/meltype_mozc_helper")) {
        return Err("Missing required Mozc file: meltype_mozc_helper".into());
    }
    Ok(())
}

pub fn run_build_linux() -> Result<(), String> {
    if std::env::consts::OS != "linux" {
        return Err("Run this on Linux.".into());
    }
    let root = repo_root();
    let out = root.join("linux/build/Meltype-flash-linux");
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"));
    check_required_mozc(
        &root,
        std::env::var("MELTYPE_REQUIRE_MOZC").as_deref() == Ok("1"),
    )?;
    let manifest = root.join("Cargo.toml");
    let manifest = manifest.to_string_lossy().into_owned();
    let target_arg = target.to_string_lossy().into_owned();
    run(
        "cargo",
        &[
            "build",
            "--manifest-path",
            &manifest,
            "--locked",
            "--release",
            "--workspace",
            "--target-dir",
            &target_arg,
        ],
    )?;
    fs::create_dir_all(&out).map_err(|error| format!("{} を作れません: {error}", out.display()))?;
    run(
        "cargo",
        &[
            "build",
            "--manifest-path",
            &manifest,
            "--locked",
            "--release",
            "-p",
            "meltype-cli",
            "--features",
            "meltype-core/bundled-mozc",
            "--target-dir",
            &target_arg,
        ],
    )?;
    for binary in ["meltype-ibus", "meltype-flash", "meltype-rs"] {
        copy_file(&target.join("release").join(binary), &out.join(binary))?;
    }
    copy_file(&root.join("LICENSE"), &out.join("LICENSE"))?;
    copy_file(
        &root.join("THIRD-PARTY-NOTICES.md"),
        &out.join("THIRD-PARTY-NOTICES.md"),
    )?;
    copy_file(&root.join("rust/README.md"), &out.join("README.md"))?;
    copy_file(&root.join("rust/MIGRATION.md"), &out.join("MIGRATION.md"))?;
    copy_file(
        &root.join("assets/branding/meltype-flash-256.png"),
        &out.join("icon.png"),
    )?;
    let mut files: Vec<String> = BUNDLE_FILES.iter().map(|file| file.to_string()).collect();
    let mozc_helper = root.join("native/mozc/bin/linux/meltype_mozc_helper");
    if is_executable(&mozc_helper) {
        for file in MOZC_FILES {
            copy_file(
                &root.join("native/mozc/bin/linux").join(file),
                &out.join("mozc").join(file),
            )?;
            files.push(format!("mozc/{file}"));
        }
    } else {
        eprintln!(
            "Mozc helper is absent; this bundle uses the limited bundled conversion dictionary."
        );
    }
    let archive = root.join("linux/build/Meltype-flash-linux.tar.gz");
    let mut args: Vec<String> = vec![
        "-czf".into(),
        archive.to_string_lossy().into_owned(),
        "-C".into(),
        root.join("linux/build").to_string_lossy().into_owned(),
    ];
    args.extend(
        files
            .iter()
            .map(|file| format!("Meltype-flash-linux/{file}")),
    );
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run("tar", &arg_refs)?;
    println!("Created: {} (not installed)", out.display());
    println!("Archive: {}", archive.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_has_no_install_script() {
        assert!(!BUNDLE_FILES.contains(&"install.sh"));
        assert!(BUNDLE_FILES.contains(&"meltype-flash"));
    }

    #[test]
    fn required_mozc_check_reports_missing_files() {
        let root =
            std::env::temp_dir().join(format!("meltype-build-linux-test-{}", std::process::id()));
        assert!(check_required_mozc(&root, false).is_ok());
        let error = check_required_mozc(&root, true).unwrap_err();
        assert!(error.contains("meltype_mozc_helper"), "{error}");
    }
}
