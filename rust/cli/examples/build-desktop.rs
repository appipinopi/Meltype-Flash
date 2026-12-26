// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! デスクトップ版をOSごとにビルドする（旧rust/build-desktop.sh）。
//! macOSではmac/build/Meltype.app、LinuxではLinux配布フォルダーを作る。インストールしない。
//!
//! 使い方:
//!   cargo run --locked -p meltype-cli --example build-desktop

#[path = "shared/build_linux.rs"]
mod build_linux;
#[allow(dead_code)]
#[path = "shared/common.rs"]
mod common;
#[path = "shared/mac_build.rs"]
mod mac_build;

use common::{repo_root, run};

/// Cargo.tomlの [workspace.package] のversionを取り出す。
fn workspace_version(cargo_toml: &str) -> Option<String> {
    let mut in_section = false;
    for line in cargo_toml.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_section = line == "[workspace.package]";
        } else if in_section {
            if let Some(rest) = line.strip_prefix("version") {
                let rest = rest.trim_start();
                if let Some(rest) = rest.strip_prefix('=') {
                    return rest
                        .trim()
                        .strip_prefix('"')
                        .and_then(|rest| rest.split('"').next())
                        .map(str::to_string);
                }
            }
        }
    }
    None
}

fn run_build_desktop() -> Result<(), String> {
    let root = repo_root();
    match std::env::consts::OS {
        "macos" => {
            if std::env::var_os("MACOSX_DEPLOYMENT_TARGET").is_none() {
                std::env::set_var("MACOSX_DEPLOYMENT_TARGET", "13.0");
            }
            let cargo_toml = std::fs::read_to_string(root.join("Cargo.toml"))
                .map_err(|error| format!("Cargo.toml を読めません: {error}"))?;
            let version = workspace_version(&cargo_toml)
                .ok_or("Cargo.toml に workspace.package.version がありません")?;
            run(
                "cargo",
                &[
                    "build",
                    "--manifest-path",
                    &root.join("Cargo.toml").to_string_lossy(),
                    "--locked",
                    "--release",
                    "--workspace",
                    "--target-dir",
                    &root.join("target").to_string_lossy(),
                ],
            )?;
            std::env::set_var(
                "MELTYPE_NATIVE_LIBRARY",
                root.join("target/release/libmeltype_native.dylib"),
            );
            std::env::set_var(
                "MELTYPE_RUST_REGISTER_HELPER",
                root.join("target/release/meltype-register-input-source"),
            );
            std::env::set_var(
                "MELTYPE_RUST_SELECT_HELPER",
                root.join("target/release/meltype-select-input-source"),
            );
            std::env::set_var("MELTYPE_RUST_CORE", "1");
            std::env::set_var("MELTYPE_VERSION", version);
            mac_build::run_mac_build(false)
        }
        "linux" => build_linux::run_build_linux(),
        _ => Err("Run the build-windows example on Windows.".into()),
    }
}

fn main() {
    if let Err(error) = run_build_desktop() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_version_reads_only_the_workspace_package_section() {
        let toml = "[workspace]\nmembers = []\n\n[workspace.package]\nversion = \"1.2.3-pre.4\"\nedition = \"2021\"\n\n[package]\nversion = \"9.9.9\"\n";
        assert_eq!(workspace_version(toml).as_deref(), Some("1.2.3-pre.4"));
        assert_eq!(workspace_version("[package]\nversion = \"1.0.0\"\n"), None);
    }
}
