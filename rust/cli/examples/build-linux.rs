// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! Linux IBus版の配布フォルダーとtar.gzを組み立てる（旧rust/build-linux.sh）。
//!
//! 使い方:
//!   cargo run --locked -p meltype-cli --example build-linux

#[path = "shared/build_linux.rs"]
mod build_linux;
#[allow(dead_code)]
#[path = "shared/common.rs"]
mod common;

fn main() {
    if let Err(error) = build_linux::run_build_linux() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
