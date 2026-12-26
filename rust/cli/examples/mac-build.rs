// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! Meltype.appをビルドして ~/Library/Input Methods にインストールする（旧mac/build.sh）。
//!
//! 使い方:
//!   cargo run --locked -p meltype-cli --example mac-build            # ビルドしてインストール
//!   cargo run --locked -p meltype-cli --example mac-build -- --no-install  # ビルドだけ

#[allow(dead_code)]
#[path = "shared/common.rs"]
mod common;
#[path = "shared/mac_build.rs"]
mod mac_build;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let install = match args.as_slice() {
        [] => true,
        [arg] if arg == "--no-install" => false,
        _ => {
            eprintln!("Usage: mac-build [--no-install]");
            std::process::exit(1);
        }
    };
    if let Err(error) = mac_build::run_mac_build(install) {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
