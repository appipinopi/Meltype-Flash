// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! Windows 向け Rust ワークスペースと TSF DLL をビルドする開発用ツール。
//! 旧 rust/build-windows.ps1 の後継で、引数と成果物の置き場所は同じ。
//!
//! 使い方:
//!   cargo run --locked -p meltype-cli --example build-windows -- [--with-tip] [--native-only]
//! 旧形式の -WithTip / -NativeOnly も受け付ける。

use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Options {
    with_tip: bool,
    native_only: bool,
}

const USAGE: &str = "usage: cargo run --locked -p meltype-cli --example build-windows -- \
                     [--with-tip] [--native-only]";

fn parse_options(args: &[String]) -> Result<Option<Options>, String> {
    let mut options = Options::default();
    for arg in args {
        match arg.to_ascii_lowercase().as_str() {
            "--with-tip" | "-withtip" => options.with_tip = true,
            "--native-only" | "-nativeonly" => options.native_only = true,
            "--help" | "-h" | "-help" => return Ok(None),
            _ => return Err(USAGE.into()),
        }
    }
    Ok(Some(options))
}

/// リポジトリの根を探す。現在のフォルダーから上へたどり、無ければ
/// この example をビルドした場所 (rust/cli) から求める。
fn repo_root() -> PathBuf {
    if let Ok(current) = std::env::current_dir() {
        let mut cursor: Option<&Path> = Some(&current);
        while let Some(directory) = cursor {
            if directory
                .join("rust/cli/examples/build-windows.rs")
                .is_file()
                && directory.join("Cargo.toml").is_file()
            {
                return directory.to_owned();
            }
            cursor = directory.parent();
        }
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from("."))
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Step {
    program: String,
    args: Vec<String>,
    failure: String,
}

fn step(program: &str, args: &[&str], failure: String) -> Step {
    Step {
        program: program.to_owned(),
        args: args.iter().map(|arg| (*arg).to_owned()).collect(),
        failure,
    }
}

/// 実行するコマンド列。テストではここだけを確かめ、コンパイラは呼ばない。
fn command_plan(root: &Path, options: Options) -> Vec<Step> {
    let target_dir = root.join("target").display().to_string();
    let mut steps = Vec::new();
    for target in ["x86_64-pc-windows-msvc", "i686-pc-windows-msvc"] {
        steps.push(step(
            "rustup",
            &["target", "add", target],
            format!("rustup failed: {target}"),
        ));
        // TSF ブリッジには両アーキテクチャの DLL が要る。設定画面は x64 だけ。
        // CI ではホスト側ワークスペースを先にビルド済みのため NativeOnly がある。
        let packages: &[&str] = if options.native_only || target == "i686-pc-windows-msvc" {
            &["-p", "meltype-native", "-p", "meltype-tip-worker"]
        } else {
            &["--workspace"]
        };
        let mut args: Vec<&str> = vec!["build", "--locked", "--release"];
        args.extend_from_slice(packages);
        args.extend_from_slice(&["--target", target, "--target-dir", &target_dir]);
        steps.push(step("cargo", &args, format!("cargo failed: {target}")));
    }
    if !options.native_only {
        steps.push(step(
            "cargo",
            &[
                "build",
                "--locked",
                "--release",
                "-p",
                "meltype-cli",
                "--features",
                "meltype-core/bundled-mozc",
                "--target",
                "x86_64-pc-windows-msvc",
                "--target-dir",
                &target_dir,
            ],
            "TTY build failed".into(),
        ));
    }
    if options.with_tip {
        // TSF DLL 本体の組み立ては native/tip/build.ps1 が残っている。
        let script = root.join("native/tip/build.ps1").display().to_string();
        steps.push(step(
            "powershell.exe",
            &[
                "-NoProfile",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
                &script,
                "-RustCore",
            ],
            "TSF build failed".into(),
        ));
    }
    steps
}

/// --with-tip のときに DLL / worker / ライセンスを集めるコピー先。
fn copy_plan(root: &Path) -> Vec<(PathBuf, PathBuf)> {
    let mut copies = Vec::new();
    for (target, folder) in [
        ("x86_64-pc-windows-msvc", "rust-x64"),
        ("i686-pc-windows-msvc", "rust-x86"),
    ] {
        let release = root.join("target").join(target).join("release");
        let destination = root.join("native/tip/bin").join(folder);
        copies.push((
            release.join("meltype_native.dll"),
            destination.join("meltype_native.dll"),
        ));
        copies.push((
            release.join("meltype-tip-worker.exe"),
            destination.join("meltype-tip-worker.exe"),
        ));
        copies.push((root.join("LICENSE"), destination.join("LICENSE")));
        copies.push((
            root.join("THIRD-PARTY-NOTICES.md"),
            destination.join("THIRD-PARTY-NOTICES.md"),
        ));
    }
    copies
}

fn run(root: &Path, options: Options) -> Result<(), String> {
    for step in command_plan(root, options) {
        let status = Command::new(&step.program)
            .args(&step.args)
            .current_dir(root)
            .status()
            .map_err(|error| format!("{}: {error}", step.program))?;
        if !status.success() {
            return Err(step.failure);
        }
    }
    if options.with_tip {
        for (source, destination) in copy_plan(root) {
            if let Some(parent) = destination.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("{}: {error}", parent.display()))?;
            }
            std::fs::copy(&source, &destination)
                .map_err(|error| format!("{}: {error}", source.display()))?;
        }
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let options = match parse_options(&args) {
        Ok(Some(options)) => options,
        Ok(None) => {
            println!("{USAGE}");
            return;
        }
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(2);
        }
    };
    if let Err(error) = run(&repo_root(), options) {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cargo_calls(options: Options) -> Vec<Vec<String>> {
        command_plan(Path::new("/repo"), options)
            .into_iter()
            .filter(|step| step.program == "cargo")
            .map(|step| step.args)
            .collect()
    }

    // 旧 Test-BuildWindowsArgs.ps1 の検査をそのまま移したもの。
    #[test]
    fn full_build_uses_workspace_then_native_x86_then_tty() {
        let calls = cargo_calls(Options::default());
        assert_eq!(calls.len(), 3, "two target builds and the x64 TTY build");
        assert!(calls[0].contains(&"--workspace".to_owned()));
        assert!(!calls[0].contains(&"-".to_owned()));
        assert!(!calls[1].contains(&"--workspace".to_owned()));
        assert!(calls[1].contains(&"meltype-tip-worker".to_owned()));
        assert!(calls[2].contains(&"meltype-core/bundled-mozc".to_owned()));
        assert!(calls[2].contains(&"meltype-cli".to_owned()));
        assert!(calls[2].contains(&"x86_64-pc-windows-msvc".to_owned()));
    }

    #[test]
    fn native_only_builds_native_packages_for_both_targets() {
        let calls = cargo_calls(Options {
            with_tip: false,
            native_only: true,
        });
        assert_eq!(calls.len(), 2);
        for call in &calls {
            assert!(!call.contains(&"--workspace".to_owned()));
            assert!(call.contains(&"meltype-native".to_owned()));
            assert!(call.contains(&"meltype-tip-worker".to_owned()));
        }
    }

    #[test]
    fn with_tip_adds_tsf_build_and_copies() {
        let root = Path::new("/repo");
        let steps = command_plan(
            root,
            Options {
                with_tip: true,
                native_only: true,
            },
        );
        let last = steps.last().unwrap();
        assert_eq!(last.program, "powershell.exe");
        assert!(last.args.contains(&"-RustCore".to_owned()));
        let copies = copy_plan(root);
        assert_eq!(copies.len(), 8);
        assert!(copies
            .iter()
            .any(|(_, destination)| destination.ends_with("rust-x64/meltype_native.dll")));
        assert!(copies
            .iter()
            .any(|(_, destination)| destination.ends_with("rust-x86/meltype-tip-worker.exe")));
    }

    #[test]
    fn legacy_switch_spellings_are_accepted() {
        let args: Vec<String> = ["-WithTip", "-NativeOnly"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(
            parse_options(&args).unwrap(),
            Some(Options {
                with_tip: true,
                native_only: true
            })
        );
        assert!(parse_options(&["--bogus".to_owned()]).is_err());
    }
}
