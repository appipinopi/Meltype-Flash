// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! ビルド済みMeltype.appと導入用ファイルをzipにする（旧mac/package.sh）。
//! インストールはしない。導入処理はMeltype.app内のRustヘルパーが行うため、
//! zipにshellスクリプトは入れない（入口のInstall Meltype.commandだけ残す）。
//!
//! 使い方:
//!   cargo run --locked -p meltype-cli --example mac-package -- [Meltype-flash-macOS-arm64.zip]

#[allow(dead_code)]
#[path = "shared/common.rs"]
mod common;

use common::{copy_file, copy_tree, output, repo_root, run};
use meltype_mac_register::LSREGISTER;
use std::fs;
use std::path::{Path, PathBuf};

fn valid_name(name: &str) -> bool {
    !name.contains('/') && name.ends_with(".zip") && name.len() > ".zip".len()
}

fn make_stage(dist: &Path) -> Result<PathBuf, String> {
    for attempt in 0..100u32 {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.subsec_nanos())
            .unwrap_or(0);
        let stage = dist.join(format!(
            ".meltype-package.{:06}",
            (std::process::id() ^ nanos ^ attempt.wrapping_mul(0x9e37)) % 1_000_000
        ));
        match fs::create_dir(&stage) {
            Ok(()) => return Ok(stage),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("{} を作れません: {error}", stage.display())),
        }
    }
    Err(format!("一時フォルダーを作れません: {}", dist.display()))
}

fn package(name: &str) -> Result<PathBuf, String> {
    let root = repo_root();
    let mac = root.join("mac");
    if !mac.join("build/Meltype.app").is_dir() {
        return Err(
            "Run cargo run --locked -p meltype-cli --example mac-build-cli -- --build first."
                .into(),
        );
    }
    if !valid_name(name) {
        return Err("Expected a zip filename without a directory.".into());
    }
    let dist = root.join("dist");
    fs::create_dir_all(&dist)
        .map_err(|error| format!("{} を作れません: {error}", dist.display()))?;
    let stage = make_stage(&dist)?;
    let result = (|| -> Result<PathBuf, String> {
        let package = stage.join("Meltype-mac");
        fs::create_dir_all(&package)
            .map_err(|error| format!("{} を作れません: {error}", package.display()))?;
        copy_tree(&mac.join("build/Meltype.app"), &package.join("Meltype.app"))?;
        copy_file(
            &mac.join("Install Meltype.command"),
            &package.join("Install Meltype.command"),
        )?;
        copy_file(
            &mac.join("select-input-source.swift"),
            &package.join("select-input-source.swift"),
        )?;
        copy_file(
            &mac.join("TESTER-README.txt"),
            &package.join("はじめにお読みください.txt"),
        )?;
        copy_file(&root.join("LICENSE"), &package.join("LICENSE"))?;
        copy_file(
            &root.join("THIRD-PARTY-NOTICES.md"),
            &package.join("THIRD-PARTY-NOTICES.md"),
        )?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let command = package.join("Install Meltype.command");
            let mut permissions = fs::metadata(&command)
                .map(|metadata| metadata.permissions())
                .map_err(|error| error.to_string())?;
            permissions.set_mode(permissions.mode() | 0o111);
            fs::set_permissions(&command, permissions).map_err(|error| error.to_string())?;
        }
        let destination = dist.join(name);
        run(
            "ditto",
            &[
                "-c",
                "-k",
                "--keepParent",
                &package.to_string_lossy(),
                &destination.to_string_lossy(),
            ],
        )?;
        Ok(destination)
    })();
    let _ = run(
        LSREGISTER,
        &[
            "-u",
            &stage.join("Meltype-mac/Meltype.app").to_string_lossy(),
        ],
    );
    let _ = fs::remove_dir_all(&stage);
    result
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let name = match args.as_slice() {
        [] => match output("date", &["+%Y%m%d-%H%M%S"], None) {
            Ok(stamp) => format!("Meltype-mac-test-{}.zip", stamp.trim()),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        },
        [name] => name.clone(),
        _ => {
            eprintln!("Usage: mac-package [name.zip]");
            std::process::exit(1);
        }
    };
    match package(&name) {
        Ok(destination) => println!("Created: {}", destination.display()),
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zip_name_must_not_contain_a_directory() {
        assert!(valid_name("Meltype-flash-macOS-arm64.zip"));
        assert!(!valid_name("dist/Meltype.zip"));
        assert!(!valid_name("Meltype.tar.gz"));
        assert!(!valid_name(".zip"));
    }
}
