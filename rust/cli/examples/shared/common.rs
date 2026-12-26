// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! リリース用example（build-linux・mac-build等）で共有する小さな部品。
//! examples/shared/ 配下はexampleとして自動発見されず、各exampleから
//! `#[path = "shared/common.rs"]` で取り込む。

use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// リポジトリのルート。exampleはこのチェックアウトからビルドされる前提。
pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("rust/cli の2つ上がリポジトリルート")
        .to_path_buf()
}

/// 外部コマンドをそのまま実行し、失敗したらエラーにする（出力は継承）。
pub fn run(program: &str, args: &[&str]) -> Result<(), String> {
    run_in(program, args, None, &[])
}

pub fn run_in(
    program: &str,
    args: &[&str],
    cwd: Option<&Path>,
    envs: &[(&str, &str)],
) -> Result<(), String> {
    let mut command = Command::new(program);
    command.args(args).envs(envs.iter().copied());
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let status = command
        .status()
        .map_err(|error| format!("{program} を実行できません: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "{program} {} が失敗しました (終了コード {})",
            args.join(" "),
            status.code().unwrap_or(1)
        ))
    }
}

/// 外部コマンドを実行して標準出力を受け取る。失敗したらエラーにする。
pub fn output(program: &str, args: &[&str], cwd: Option<&Path>) -> Result<String, String> {
    let mut command = Command::new(program);
    command.args(args);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let output = command
        .output()
        .map_err(|error| format!("{program} を実行できません: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "{program} {} が失敗しました (終了コード {})",
            args.join(" "),
            output.status.code().unwrap_or(1)
        ));
    }
    String::from_utf8(output.stdout).map_err(|_| format!("{program} の出力がUTF-8ではありません"))
}

pub fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        fs::metadata(path)
            .map(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

pub fn copy_file(source: &Path, destination: &Path) -> Result<(), String> {
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("{} を作れません: {error}", parent.display()))?;
    }
    fs::copy(source, destination).map_err(|error| {
        format!(
            "{} を {} へ複写できません: {error}",
            source.display(),
            destination.display()
        )
    })?;
    Ok(())
}

/// `cp -R` 相当。シンボリックリンクと権限を保つ（.appバンドル内のリンクを壊さない）。
pub fn copy_tree(source: &Path, destination: &Path) -> Result<(), String> {
    let metadata = fs::symlink_metadata(source)
        .map_err(|error| format!("{} を調べられません: {error}", source.display()))?;
    if metadata.file_type().is_symlink() {
        // Windows ではリンク先を使わず未対応エラーにするため、名前は _ 付き。
        let _target = fs::read_link(source)
            .map_err(|error| format!("{} を読めません: {error}", source.display()))?;
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("{} を作れません: {error}", parent.display()))?;
        }
        let _ = fs::remove_file(destination);
        #[cfg(unix)]
        std::os::unix::fs::symlink(&_target, destination)
            .map_err(|error| format!("{} へリンクを作れません: {error}", destination.display()))?;
        #[cfg(not(unix))]
        return Err(format!(
            "{} へリンクを作れません (このOSでは未対応)",
            destination.display()
        ));
        #[cfg(unix)]
        return Ok(());
    }
    if metadata.is_dir() {
        fs::create_dir_all(destination)
            .map_err(|error| format!("{} を作れません: {error}", destination.display()))?;
        for entry in fs::read_dir(source)
            .map_err(|error| format!("{} を読めません: {error}", source.display()))?
        {
            let entry = entry.map_err(|error| error.to_string())?;
            copy_tree(&entry.path(), &destination.join(entry.file_name()))?;
        }
        fs::set_permissions(destination, metadata.permissions()).map_err(|error| {
            format!("{} の権限を設定できません: {error}", destination.display())
        })?;
        return Ok(());
    }
    copy_file(source, destination)
}

/// `rm -rf` 相当。無ければ何もしない。
pub fn remove_tree(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {
            fs::remove_dir_all(path)
                .map_err(|error| format!("{} を消せません: {error}", path.display()))
        }
        Ok(_) => fs::remove_file(path)
            .map_err(|error| format!("{} を消せません: {error}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("{} を調べられません: {error}", path.display())),
    }
}

pub fn shell_quote(path: &Path) -> String {
    let text = path.to_string_lossy();
    if !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c))
    {
        text.into_owned()
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}
