// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! Mozcの変換ヘルパー（meltype_mozc_helper）をLinux用にビルドする
//! （旧native/mozc/build-mozc-helper.sh。Windows版はBuild-MozcHelper.ps1）。
//! 必要なもの: git、Bazelisk（bazel、環境変数BAZELで場所を指定できる）、clang、
//! MozcのLinuxのビルドに要るライブラリ（native/mozc/README.md）。
//! Mozc-UTの辞書を扱うときはPython 3.10以降（PYTHONで場所を指定できる）。
//! できたものはnative/mozc/bin/linux/に置く。
//!
//! Mozc-UTの辞書（mozcdic-ut.txt）を変換の候補に足す場合は、環境変数
//! MELTYPE_UT_DICTIONARYにそのファイルを指定する。指定しなければMozcだけの
//! ヘルパーを作る（前回の統合は自動で取り消す）。辞書はMozcの辞書に足すだけで、
//! 同梱も再配布もしない（ライセンスはnative/mozc/README.md）。
//!
//! 使い方:
//!   cargo run --locked -p meltype-cli --example build-mozc-helper -- [Mozcを置く場所 (既定: ~/mozc)] [Bazelのディスクキャッシュ]
//!   MELTYPE_UT_DICTIONARY=~/mozcdic-ut.txt cargo run --locked -p meltype-cli --example build-mozc-helper

#[allow(dead_code)]
#[path = "shared/common.rs"]
mod common;

use common::{copy_file, is_executable, output, repo_root, run, run_in};
use std::fs;
use std::path::{Path, PathBuf};

/// BUILD.bazelへ断片を足すときの形（旧スクリプトの printf '\n%s\n' "$(cat ...)" と同じ）。
fn fragment_appendix(fragment: &str) -> String {
    format!("\n{}\n", fragment.trim_end_matches('\n'))
}

fn find_program(program: &str) -> bool {
    if program.contains('/') {
        return is_executable(Path::new(program));
    }
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|dir| is_executable(&dir.join(program)))
    })
}

fn run_build_mozc_helper(args: &[String]) -> Result<(), String> {
    let root = repo_root();
    let here = root.join("native/mozc");
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or("HOME が設定されていません。")?;
    let mozc = args
        .first()
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join("mozc"));
    let cache = args.get(1).cloned().unwrap_or_default();
    let commit: String = fs::read_to_string(here.join("MOZC_COMMIT"))
        .map_err(|error| format!("MOZC_COMMIT を読めません: {error}"))?
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let out = here.join("bin/linux");
    let ut_dictionary = std::env::var("MELTYPE_UT_DICTIONARY").unwrap_or_default();
    // 統合する辞書のファイル（Mozcのgitの管理下。統合の前に元に戻すのに使う）。
    let target_relative = "src/data/dictionary_oss/dictionary00.txt";

    // srcの有無ではなく.gitで見る（GitHub Actionsのキャッシュが
    // src/third_party_cacheだけを先に戻すため）。
    if !mozc.join(".git").is_dir() {
        fs::create_dir_all(&mozc)
            .map_err(|error| format!("{} を作れません: {error}", mozc.display()))?;
        let mozc_arg = mozc.to_string_lossy().into_owned();
        run("git", &["-C", &mozc_arg, "init", "-q"])?;
        run(
            "git",
            &[
                "-C",
                &mozc_arg,
                "remote",
                "add",
                "origin",
                "https://github.com/google/mozc.git",
            ],
        )?;
        run(
            "git",
            &[
                "-C", &mozc_arg, "fetch", "-q", "--depth", "1", "origin", &commit,
            ],
        )?;
        run("git", &["-C", &mozc_arg, "checkout", "-q", "FETCH_HEAD"])?;
        run(
            "git",
            &[
                "-C",
                &mozc_arg,
                "submodule",
                "update",
                "-q",
                "--init",
                "--recursive",
                "--depth",
                "1",
            ],
        )?;
    }
    let src = mozc.join("src");
    fs::create_dir_all(&out).map_err(|error| format!("{} を作れません: {error}", out.display()))?;

    // 前にMELTYPE_UT_DICTIONARYを指定してビルドしていれば、Mozcの辞書に
    // Mozc-UTの語が残っている。指定なしのビルドに混ざらないよう、先に元に戻す
    // （辞書のファイルはMozcのgitから戻すので壊れない）。
    // git statusが失敗したときに黙って続けると、Mozc-UT入りのまま標準の
    // ヘルパーを作ってしまうので止める。
    let dirty = output(
        "git",
        &[
            "-C",
            &mozc.to_string_lossy(),
            "status",
            "--porcelain",
            "--",
            target_relative,
        ],
        None,
    )
    .map_err(|_| {
        format!(
            "エラー: Mozc の辞書の状態を調べられませんでした ({})。\nMozc のフォルダーを消して、取り直してからやり直してください。",
            mozc.display()
        )
    })?;
    let python = std::env::var("PYTHON").unwrap_or_else(|_| "python3".into());
    if !ut_dictionary.is_empty() || !dirty.is_empty() || out.join("MOZC-UT.json").exists() {
        if !find_program(&python) {
            return Err(format!(
                "エラー: Python 3.10 以降が見つかりません ({python})。Mozc-UT の辞書の統合に使います。"
            ));
        }
        run(
            &python,
            &[
                &here.join("merge-ut-dictionary.py").to_string_lossy(),
                "--mozc-src",
                &src.to_string_lossy(),
                "--restore",
            ],
        )?;
        if !dirty.is_empty() {
            println!("前回統合した Mozc-UT の辞書を取り消しました。");
        }
    }

    // 統合した内容（辞書とMozcのハッシュ）は、ビルドが通ってから印
    // （MOZC-UT.json）にする。途中で失敗したときに印だけ消すと、前のビルドの
    // ヘルパー（Mozc-UT入りのことがある）が標準のヘルパーに見えてしまうため、
    // ビルドが終わるまでは書かない。
    let mut report: Option<PathBuf> = None;
    if !ut_dictionary.is_empty() {
        let report_path = std::env::temp_dir().join(format!(
            "meltype-mozc-ut-report-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.subsec_nanos())
                .unwrap_or(0)
        ));
        fs::write(&report_path, "").map_err(|error| error.to_string())?;
        if let Err(error) = run(
            &python,
            &[
                &here.join("merge-ut-dictionary.py").to_string_lossy(),
                "--mozc-src",
                &src.to_string_lossy(),
                "--dictionary",
                &ut_dictionary,
                "--report",
                &report_path.to_string_lossy(),
            ],
        ) {
            let _ = fs::remove_file(&report_path);
            return Err(error);
        }
        report = Some(report_path);
    }

    // ヘルパーのソースとBUILDの定義をMozcのconverterパッケージに入れる
    // （エンジンを使えるのがこのパッケージのため）。
    copy_file(
        &here.join("meltype_mozc_helper.cc"),
        &src.join("converter/meltype_mozc_helper.cc"),
    )?;
    let build_bazel = src.join("converter/BUILD.bazel");
    let build_text = fs::read_to_string(&build_bazel)
        .map_err(|error| format!("{} を読めません: {error}", build_bazel.display()))?;
    if !build_text.contains("name = \"meltype_mozc_helper\"") {
        let fragment = fs::read_to_string(here.join("BUILD.fragment"))
            .map_err(|error| format!("BUILD.fragment を読めません: {error}"))?;
        fs::write(
            &build_bazel,
            format!("{build_text}{}", fragment_appendix(&fragment)),
        )
        .map_err(|error| format!("{} を書けません: {error}", build_bazel.display()))?;
    }

    let bazel = std::env::var("BAZEL").unwrap_or_else(|_| "bazel".into());
    let mut options: Vec<String> = [
        "build",
        "//converter:meltype_mozc_helper",
        "--config",
        "oss_linux",
        "--config",
        "release_build",
    ]
    .iter()
    .map(|arg| arg.to_string())
    .collect();
    if !cache.is_empty() {
        options.push(format!("--disk_cache={cache}"));
    }
    let option_refs: Vec<&str> = options.iter().map(String::as_str).collect();
    if let Err(error) = run_in(&bazel, &option_refs, Some(&src), &[]) {
        // ビルドできなかったので、前のヘルパーとその印はそのまま残す。
        if let Some(report) = &report {
            let _ = fs::remove_file(report);
        }
        return Err(error);
    }

    let helper = out.join("meltype_mozc_helper");
    copy_file(
        &src.join("bazel-bin/converter/meltype_mozc_helper"),
        &helper,
    )?;
    // Bazelの出力は読み取り専用なので、上書きできるようにする。
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = fs::metadata(&helper)
            .map(|metadata| metadata.permissions())
            .map_err(|error| error.to_string())?;
        permissions.set_mode(permissions.mode() | 0o200 | 0o111);
        fs::set_permissions(&helper, permissions).map_err(|error| error.to_string())?;
    }
    // ヘルパーを置いたので、このヘルパーに合わせて印を入れ替える（最後に印を動かす）。
    let _ = fs::remove_file(out.join("MOZC-UT.json"));
    if let Some(report) = &report {
        if fs::rename(report, out.join("MOZC-UT.json")).is_err() {
            copy_file(report, &out.join("MOZC-UT.json"))?;
            let _ = fs::remove_file(report);
        }
    }
    copy_file(
        &src.join("data/installer/credits_en.html"),
        &out.join("MOZC-CREDITS.html"),
    )?;
    copy_file(&mozc.join("LICENSE"), &out.join("MOZC-LICENSE.txt"))?;
    println!("作成しました: {}", helper.display());
    if !ut_dictionary.is_empty() {
        println!(
            "このヘルパーには Mozc-UT の辞書が入っています ({}).",
            out.join("MOZC-UT.json").display()
        );
        println!(
            "再配布するときは、辞書ごとのライセンスに従ってください (native/mozc/README.md)。"
        );
    } else {
        println!("Mozc-UT の辞書は入っていません (MELTYPE_UT_DICTIONARY を指定すると入ります)。");
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() > 2 {
        eprintln!("Usage: build-mozc-helper [mozc-dir] [bazel-disk-cache]");
        std::process::exit(1);
    }
    if let Err(error) = run_build_mozc_helper(&args) {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fragment_appendix_matches_old_printf() {
        assert_eq!(fragment_appendix("cc_binary()\n"), "\ncc_binary()\n");
        assert_eq!(fragment_appendix("cc_binary()\n\n\n"), "\ncc_binary()\n");
        assert_eq!(fragment_appendix("cc_binary()"), "\ncc_binary()\n");
    }
}
