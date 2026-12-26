// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! shuntiの実行コードだけをWASMへコンパイルする。モデルは同梱しない。
//!
//! 使い方: cargo run --locked -p meltype-cli --example chromeos-build-shunti -- <出力先>

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn build(destination: &Path) -> Result<(), String> {
    fs::create_dir_all(destination).map_err(|e| e.to_string())?;
    let root = repo_root();
    let source = root.join("rust/ai/vendor/shunti");
    let status = Command::new("em++")
        .args([
            "-std=c++17", "-O3", "-msimd128", "-fexceptions",
        ])
        .arg(source.join("engine.cpp"))
        .args([
            "-sMODULARIZE=1",
            "-sDYNAMIC_EXECUTION=0",
            "-sEXPORT_ES6=1",
            "-sENVIRONMENT=web,worker",
            "-sFILESYSTEM=0",
            "-sALLOW_MEMORY_GROWTH=1",
            "-sMAXIMUM_MEMORY=536870912",
            "-sINITIAL_MEMORY=16777216",
            "-sEXPORTED_FUNCTIONS=[\"_kkc_open\",\"_kkc_close\",\"_kkc_set_threads\",\"_kkc_convert\",\"_malloc\",\"_free\"]",
            "-o",
        ])
        .arg(destination.join("shunti-engine.mjs"))
        .status()
        .map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!("em++ が失敗しました ({status})"));
    }
    for name in [
        "LICENSE",
        "THIRD_PARTY_NOTICES.md",
        "DATA_SOURCES.md",
        "UPSTREAM.json",
    ] {
        fs::copy(source.join(name), destination.join(name)).map_err(|e| e.to_string())?;
    }
    fs::copy(
        root.join("rust/ai/packages.json"),
        destination.join("packages.json"),
    )
    .map_err(|e| e.to_string())?;
    fs::copy(
        root.join("rust/ai/model-catalog.json"),
        destination.join("model-catalog.json"),
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 1 {
        eprintln!("使い方: chromeos-build-shunti <出力先>");
        return ExitCode::FAILURE;
    }
    match build(Path::new(&args[0])) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
