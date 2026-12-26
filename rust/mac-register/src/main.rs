// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! 入力ソース登録ヘルパー。引数なし／パス指定は従来の登録処理で、
//! 配布zipの導入は隠しサブコマンドで行う（旧install.sh等の置き換え）。
//!
//!   MeltypeRegisterInputSource --install [配布フォルダー]
//!   MeltypeRegisterInputSource --install-app <source.app> <target.app>
//!   MeltypeRegisterInputSource --start-input-method <Meltype.app>

use meltype_mac_register::{
    install_app, install_distributed, start_input_method, start_log_dir, CommandRunner,
};
use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        Some("--install") => {
            let dir = args
                .get(1)
                .map_or_else(|| PathBuf::from("."), PathBuf::from);
            let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
                eprintln!("HOME が設定されていません。");
                std::process::exit(1);
            };
            report(install_distributed(
                &mut CommandRunner,
                &dir,
                &home,
                &mut std::thread::sleep,
                &mut std::io::stdout(),
                &mut std::io::stderr(),
            ))
        }
        Some("--install-app") => match (args.get(1), args.get(2)) {
            (Some(source), Some(target)) => report(install_app(
                &mut CommandRunner,
                &PathBuf::from(source),
                &PathBuf::from(target),
            )),
            _ => usage("--install-app source.app target.app"),
        },
        Some("--start-input-method") => match args.get(1) {
            Some(app) => {
                let home = std::env::var_os("HOME").map_or_else(PathBuf::new, PathBuf::from);
                report(start_input_method(
                    &mut CommandRunner,
                    &PathBuf::from(app),
                    &start_log_dir(&home),
                    &mut std::thread::sleep,
                    &mut std::io::stdout(),
                    &mut std::io::stderr(),
                ))
            }
            None => usage("--start-input-method /path/to/Meltype.app"),
        },
        _ => {
            #[cfg(target_os = "macos")]
            {
                meltype_mac_register::native_main()
            }
            #[cfg(not(target_os = "macos"))]
            {
                eprintln!("This input-source registration helper requires macOS.");
                1
            }
        }
    };
    std::process::exit(code);
}

fn report(result: Result<(), String>) -> i32 {
    match result {
        Ok(()) => 0,
        Err(message) => {
            eprintln!("{message}");
            1
        }
    }
}

fn usage(spec: &str) -> i32 {
    eprintln!("Usage: MeltypeRegisterInputSource {spec}");
    1
}
