// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! MacのCLIからMeltypeをテスト・ビルド・インストールする入口（旧mac/build-cli.sh）。
//!
//! 使い方:
//!   cargo run --locked -p meltype-cli --example mac-build-cli -- --setup --test --install

#[allow(dead_code)]
#[path = "shared/common.rs"]
mod common;
#[path = "shared/mac_build.rs"]
mod mac_build;

use common::{is_executable, repo_root, run, run_in};
use std::path::{Path, PathBuf};

const USAGE: &str = "\
Usage: cargo run --locked -p meltype-cli --example mac-build-cli -- [options]

Options:
  --setup       Install .NET 10 SDK into ~/.dotnet if dotnet is missing.
  --test        Run Meltype.Core.Tests and the Mac shortcut tests.
  --build       Build mac/build/Meltype.app without installing it.
  --install     Build and install Meltype.app into ~/Library/Input Methods.
  --all         Run --test --install. This is the default.
  -h, --help    Show this help.

Examples:
  cargo run --locked -p meltype-cli --example mac-build-cli -- --setup --all
  cargo run --locked -p meltype-cli --example mac-build-cli -- --build
  cargo run --locked -p meltype-cli --example mac-build-cli -- --install";

#[derive(Debug, Default, PartialEq)]
struct Options {
    setup: bool,
    test: bool,
    build: bool,
    install: bool,
}

fn parse_args(args: &[String]) -> Result<Option<Options>, String> {
    let mut options = Options::default();
    let mut all = true;
    for arg in args {
        match arg.as_str() {
            "--setup" => {
                options.setup = true;
                all = false;
            }
            "--test" => {
                options.test = true;
                all = false;
            }
            "--build" => {
                options.build = true;
                all = false;
            }
            "--install" => {
                options.install = true;
                all = false;
            }
            "--all" => all = true,
            "-h" | "--help" => return Ok(None),
            other => return Err(format!("Unknown option: {other}\n{USAGE}")),
        }
    }
    if all {
        options.test = true;
        options.install = true;
    }
    Ok(Some(options))
}

fn find_in_path(program: &str) -> bool {
    if program.contains('/') {
        return is_executable(Path::new(program));
    }
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|dir| is_executable(&dir.join(program)))
    })
}

fn need(program: &str) -> Result<(), String> {
    if find_in_path(program) {
        Ok(())
    } else {
        Err(format!(
            "Missing command: {program}\nRun with --setup, or install the dependency manually."
        ))
    }
}

fn home() -> Result<PathBuf, String> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| "HOME が設定されていません。".to_string())
}

fn ensure_dotnet_path() {
    if !find_in_path("dotnet") {
        if let Ok(home) = home() {
            let dotnet = home.join(".dotnet/dotnet");
            if is_executable(&dotnet) {
                let path = std::env::var_os("PATH").unwrap_or_default();
                let mut paths = vec![home.join(".dotnet")];
                paths.extend(std::env::split_paths(&path));
                if let Ok(joined) = std::env::join_paths(paths) {
                    std::env::set_var("PATH", joined);
                }
            }
        }
    }
}

fn setup() -> Result<(), String> {
    if std::env::consts::OS != "macos" {
        return Err("--setup for this tool only supports macOS.".into());
    }
    run("xcode-select", &["-p"])?;
    need("swift")?;
    ensure_dotnet_path();
    if !find_in_path("dotnet") {
        // /tmpの固定名は別ユーザーに差し替えられるので、自分専用の一時ディレクトリに置く。
        let tmp = std::env::temp_dir().join(format!(
            "meltype-dotnet-setup-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.subsec_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir(&tmp)
            .map_err(|error| format!("{} を作れません: {error}", tmp.display()))?;
        let installer = tmp.join("dotnet-install.sh");
        let result = (|| -> Result<(), String> {
            run(
                "curl",
                &[
                    "-fsSL",
                    "https://dot.net/v1/dotnet-install.sh",
                    "-o",
                    &installer.to_string_lossy(),
                ],
            )?;
            run(
                "bash",
                &[
                    &installer.to_string_lossy(),
                    "--channel",
                    "10.0",
                    "--install-dir",
                    &home()?.join(".dotnet").to_string_lossy(),
                ],
            )
        })();
        let _ = std::fs::remove_dir_all(&tmp);
        result?;
        ensure_dotnet_path();
        println!("Add this to your shell profile if dotnet is still not found:");
        println!("  export PATH=\"$HOME/.dotnet:$PATH\"");
    }
    Ok(())
}

fn execute(options: &Options) -> Result<(), String> {
    let root = repo_root();
    if options.setup {
        setup()?;
    }
    ensure_dotnet_path();
    if options.test {
        need("dotnet")?;
        run(
            "dotnet",
            &[
                "run",
                "--project",
                &root.join("src/Meltype.Core.Tests").to_string_lossy(),
            ],
        )?;
        need("swift")?;
        run_in(
            "swift",
            &[
                "test",
                "--package-path",
                &root.join("mac").to_string_lossy(),
            ],
            None,
            &[],
        )?;
    }
    if options.build {
        need("dotnet")?;
        need("swift")?;
        mac_build::run_mac_build(false)?;
    }
    if options.install {
        need("dotnet")?;
        need("swift")?;
        mac_build::run_mac_build(true)?;
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match parse_args(&args) {
        Ok(None) => println!("{USAGE}"),
        Ok(Some(options)) => {
            if let Err(error) = execute(&options) {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Options {
        parse_args(&args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>())
            .unwrap()
            .unwrap()
    }

    #[test]
    fn default_is_test_and_install() {
        assert_eq!(
            parse(&[]),
            Options {
                setup: false,
                test: true,
                build: false,
                install: true
            }
        );
        assert_eq!(
            parse(&["--setup", "--all"]),
            Options {
                setup: true,
                test: true,
                build: false,
                install: true
            }
        );
    }

    #[test]
    fn explicit_flags_disable_default() {
        assert_eq!(
            parse(&["--build"]),
            Options {
                setup: false,
                test: false,
                build: true,
                install: false
            }
        );
        assert!(parse_args(&["--bogus".into()]).is_err());
        assert_eq!(parse_args(&["--help".into()]).unwrap(), None);
    }
}
