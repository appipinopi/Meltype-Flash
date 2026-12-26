// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! 配布zipの導入処理。旧mac/install.sh・install-app.sh・start-input-method.shの置き換え。
//!
//! 外部コマンド（ditto・codesign・launchctl等）は旧スクリプトと同じ引数で実行する。
//! 実行口を差し替えられるようにして、macOSでなくても順序と巻き戻しを試験できる。

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

pub const LSREGISTER: &str = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";
const LAUNCH_LABEL: &str = "io.github.yksr-melt.Meltype.manual";

/// 外部コマンドの実行口。終了コードを返し、起動できなければErrにする。
pub trait Runner {
    fn status(&mut self, program: &str, args: &[&str]) -> Result<i32, String>;
    fn output(&mut self, program: &str, args: &[&str]) -> Result<(i32, String), String>;
}

pub struct CommandRunner;

impl Runner for CommandRunner {
    fn status(&mut self, program: &str, args: &[&str]) -> Result<i32, String> {
        let status = Command::new(program)
            .args(args)
            .status()
            .map_err(|error| format!("{program} を実行できません: {error}"))?;
        Ok(status.code().unwrap_or(1))
    }

    fn output(&mut self, program: &str, args: &[&str]) -> Result<(i32, String), String> {
        let output = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("{program} を実行できません: {error}"))?;
        Ok((
            output.status.code().unwrap_or(1),
            String::from_utf8_lossy(&output.stdout).into_owned(),
        ))
    }
}

fn path_str(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path)
            .map(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

/// `mktemp -d <parent>/.meltype-install.XXXXXX` 相当の一時フォルダーを作る。
fn make_stage(parent: &Path, prefix: &str) -> Result<PathBuf, String> {
    for attempt in 0..100u32 {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.subsec_nanos())
            .unwrap_or(0);
        let stage = parent.join(format!(
            "{prefix}{:06}",
            (std::process::id() ^ nanos ^ attempt.wrapping_mul(0x9e37)) % 1_000_000
        ));
        match fs::create_dir(&stage) {
            Ok(()) => return Ok(stage),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("{} を作れません: {error}", stage.display())),
        }
    }
    Err(format!("一時フォルダーを作れません: {}", parent.display()))
}

fn device_of(path: &Path) -> Result<u64, String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        fs::metadata(path)
            .map(|metadata| metadata.dev())
            .map_err(|error| format!("{} を調べられません: {error}", path.display()))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(0)
    }
}

/// 新しいバンドルを検証してから現在のIMEを止めて入れ替える（旧install-app.sh）。
/// 失敗したら前のバンドルへ戻し、戻せないときは復旧用ファイルを残して場所を伝える。
pub fn install_app(
    runner: &mut impl Runner,
    source_app: &Path,
    target_app: &Path,
) -> Result<(), String> {
    if !source_app.is_dir() {
        return Err(format!("Missing app: {}", source_app.display()));
    }
    let target_dir = target_app
        .parent()
        .ok_or_else(|| format!("導入先が不正です: {}", target_app.display()))?;
    fs::create_dir_all(target_dir)
        .map_err(|error| format!("{} を作れません: {error}", target_dir.display()))?;
    // Input Methodsの隣の隠しフォルダーなら発見されず、同じボリューム内でrenameできる。
    let stage_parent = target_dir.parent().unwrap_or(target_dir);
    let stage = make_stage(stage_parent, ".meltype-install.")?;
    let staged_app = stage.join("Meltype.app");
    let previous_app = stage.join("previous.app");
    let failed_app = stage.join("failed.app");
    let mut backup_ready = false;
    let mut replacement_started = false;

    let result = (|| -> Result<(), String> {
        // コピーや現在のIMEの停止の前に、別ボリュームへの入れ替えを拒否する。
        if device_of(&stage)? != device_of(target_dir)? {
            return Err("Staging and installation must be on the same volume.".into());
        }
        run_checked(
            runner,
            "ditto",
            &[&path_str(source_app), &path_str(&staged_app)],
        )?;
        run_checked(
            runner,
            "codesign",
            &["--verify", "--deep", "--strict", &path_str(&staged_app)],
        )?;
        let _ = runner.status("pkill", &["-x", "Meltype"]);
        if target_app.exists() {
            fs::rename(target_app, &previous_app)
                .map_err(|error| format!("{} を退避できません: {error}", target_app.display()))?;
            backup_ready = true;
        }
        replacement_started = true;
        fs::rename(&staged_app, target_app)
            .map_err(|error| format!("{} へ入れ替えられません: {error}", target_app.display()))?;
        run_checked(
            runner,
            "codesign",
            &["--verify", "--deep", "--strict", &path_str(target_app)],
        )
    })();

    match result {
        Ok(()) => {
            cleanup_stage(runner, &stage);
            Ok(())
        }
        Err(error) => {
            let mut preserve = false;
            let mut message = error;
            if previous_app.is_dir() {
                if !backup_ready {
                    message = format!(
                        "{message}\nBackup move failed; preserve recovery files at {}",
                        stage.display()
                    );
                    preserve = true;
                } else if target_app.exists() && fs::rename(target_app, &failed_app).is_err() {
                    message = format!(
                        "{message}\nCannot remove partial installation; previous app preserved at {}",
                        previous_app.display()
                    );
                    preserve = true;
                } else if fs::rename(&previous_app, target_app).is_err() {
                    message = format!(
                        "{message}\nRestore the previous app from {}",
                        previous_app.display()
                    );
                    preserve = true;
                }
            } else if replacement_started
                && target_app.exists()
                && fs::rename(target_app, &failed_app).is_err()
            {
                message = format!(
                    "{message}\nPartial installation preserved at {}; recovery files at {}",
                    target_app.display(),
                    stage.display()
                );
                preserve = true;
            }
            if !preserve {
                cleanup_stage(runner, &stage);
            }
            Err(message)
        }
    }
}

fn cleanup_stage(runner: &mut impl Runner, stage: &Path) {
    for name in ["Meltype.app", "previous.app", "failed.app"] {
        let _ = runner.status(LSREGISTER, &["-u", &path_str(&stage.join(name))]);
    }
    let _ = fs::remove_dir_all(stage);
}

fn run_checked(runner: &mut impl Runner, program: &str, args: &[&str]) -> Result<(), String> {
    match runner.status(program, args) {
        Ok(0) => Ok(()),
        Ok(code) => Err(format!("{program} が失敗しました (終了コード {code})")),
        Err(error) => Err(error),
    }
}

/// GUIのlaunchdセッションで起動する（旧start-input-method.sh）。
/// ターミナルを閉じてもIMEが止まらないようにするため。
pub fn start_input_method(
    runner: &mut impl Runner,
    app: &Path,
    log_dir: &Path,
    sleep: &mut dyn FnMut(Duration),
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(), String> {
    fs::create_dir_all(log_dir)
        .map_err(|error| format!("{} を作れません: {error}", log_dir.display()))?;
    let _ = runner.status("launchctl", &["remove", LAUNCH_LABEL]);
    let executable = app.join("Contents/MacOS/Meltype");
    // 入力ソースがMeltypeのままだと、入れ替えた直後にmacOSが先に起動することがある。
    // そのプロセスが接続名を持っていれば、こちらから起動したものは接続を登録できない。
    // すでに動いていれば準備完了とみなす。
    let pattern = format!("^{}$", path_str(&executable));
    for attempt in 1..=3 {
        if matches!(runner.status("pgrep", &["-f", &pattern]), Ok(0)) {
            let _ = writeln!(out, "Meltype input server is running (started by macOS).");
            return Ok(());
        }
        let submitted = matches!(
            runner.status(
                "launchctl",
                &[
                    "submit",
                    "-l",
                    LAUNCH_LABEL,
                    "-o",
                    &path_str(&log_dir.join("Meltype.stdout.log")),
                    "-e",
                    &path_str(&log_dir.join("Meltype.stderr.log")),
                    "--",
                    &path_str(&executable),
                ],
            ),
            Ok(0)
        );
        if submitted {
            for _ in 0..30 {
                let state = runner
                    .output("launchctl", &["list", LAUNCH_LABEL])
                    .map(|(_, text)| text)
                    .unwrap_or_default();
                if state.contains("\"PID\" =") && state.contains("Meltype_Connection") {
                    let _ = writeln!(out, "Meltype input server is running.");
                    return Ok(());
                }
                sleep(Duration::from_millis(200));
            }
        }
        let _ = writeln!(
            err,
            "Meltype startup attempt {attempt} did not become ready."
        );
        let _ = runner.status("launchctl", &["remove", LAUNCH_LABEL]);
        sleep(Duration::from_millis(200));
    }
    Err(
        "Meltype input server did not become ready. Keep the standard input source selected."
            .into(),
    )
}

/// ログ置き場。旧start-input-method.shと同じくMELTYPE_START_LOG_DIRで上書きできる。
pub fn start_log_dir(home: &Path) -> PathBuf {
    match std::env::var_os("MELTYPE_START_LOG_DIR") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => home.join("Library/Logs"),
    }
}

/// 配布フォルダーから ~/Library/Input Methods へ導入する（旧mac/install.sh）。
pub fn install_distributed(
    runner: &mut impl Runner,
    dir: &Path,
    home: &Path,
    sleep: &mut dyn FnMut(Duration),
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(), String> {
    let source_app = dir.join("Meltype.app");
    if !source_app.is_dir() {
        return Err(
            "Meltype.app が見つかりません。zip を展開したフォルダーで実行してください。".into(),
        );
    }
    if !is_executable(&source_app.join("Contents/MacOS/MeltypeSelectInputSource"))
        && !dir.join("select-input-source.swift").is_file()
    {
        return Err("必要な入力ソース選択ツールがありません。zip 全体を展開してください。".into());
    }
    let target_app = home.join("Library/Input Methods/Meltype.app");
    install_app(runner, &source_app, &target_app)?;
    // インターネットから取ってきた印（隔離属性）を外す。署名が自分用なので、
    // 外さないとmacOSが起動させない。
    let _ = runner.status(
        "xattr",
        &["-dr", "com.apple.quarantine", &path_str(&target_app)],
    );
    let _ = writeln!(out, "インストールしました: {}", target_app.display());
    // 入力ソースの「+」の一覧にMeltypeが出ないMacがある (macOS 26、#21)。
    // アプリ内の登録処理で、有効な入力ソースを追加し、Meltypeの重複だけを整理する。
    let app_executable = target_app.join("Contents/MacOS/Meltype");
    if matches!(
        runner.status(&path_str(&app_executable), &["--register-input-source"]),
        Ok(0)
    ) {
        let _ = writeln!(out, "Meltype の入力ソースの登録処理を実行しました");
    } else {
        let _ = writeln!(
            err,
            "入力ソースに Meltype を追加できませんでした。ログアウトしてログインし直すと直ります。"
        );
    }
    // 入力ソースの登録をやり直す (#134)。入れ替えの隙に走査が走ると登録が消え、
    // TISRegisterInputSourceでないと実行中に戻せないことがある。
    let register_tool = target_app.join("Contents/MacOS/MeltypeRegisterInputSource");
    if is_executable(&register_tool)
        && !matches!(
            runner.status(&path_str(&register_tool), &[&path_str(&target_app)]),
            Ok(0)
        )
    {
        let _ = writeln!(
            err,
            "入力ソースに登録できませんでした。ログアウトしてログインし直すと直ります。"
        );
    }
    run_checked(runner, LSREGISTER, &["-f", &path_str(&target_app)])?;
    start_input_method(runner, &target_app, &start_log_dir(home), sleep, out, err)?;
    let selector = target_app.join("Contents/MacOS/MeltypeSelectInputSource");
    let selected = if is_executable(&selector) {
        matches!(runner.status(&path_str(&selector), &[]), Ok(0))
    } else {
        // 旧パッケージ向けのSwiftフォールバック。
        matches!(
            runner.status(
                "swift",
                &[&path_str(&dir.join("select-input-source.swift"))]
            ),
            Ok(0)
        )
    };
    if selected {
        let _ = writeln!(out, "\nMeltype を起動し、入力ソースとして選択しました。");
    } else {
        let _ = writeln!(
            out,
            "\nMeltype を起動しました。入力メニューから Meltype を選んでください。"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    #[derive(Default)]
    struct FakeRunner {
        calls: Vec<String>,
        /// この部分文字列を含む呼び出しは終了コード1にする。
        fail_when: Vec<String>,
        /// n回目のcodesignだけ失敗させる。
        fail_codesign_on: Option<usize>,
        codesign_calls: usize,
        pgrep_status: i32,
        launchctl_list: VecDeque<String>,
    }

    fn copy_tree(source: &Path, target: &Path) {
        fs::create_dir_all(target).unwrap();
        for entry in fs::read_dir(source).unwrap() {
            let entry = entry.unwrap();
            let destination = target.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_tree(&entry.path(), &destination);
            } else {
                fs::copy(entry.path(), &destination).unwrap();
            }
        }
    }

    impl FakeRunner {
        fn record(&mut self, program: &str, args: &[&str]) -> i32 {
            let call = format!("{program} {}", args.join(" "));
            self.calls.push(call.clone());
            if program == "codesign" {
                self.codesign_calls += 1;
                if self.fail_codesign_on == Some(self.codesign_calls) {
                    return 1;
                }
            }
            if self.fail_when.iter().any(|needle| call.contains(needle)) {
                return 1;
            }
            if program == "ditto" {
                copy_tree(Path::new(args[0]), Path::new(args[1]));
            }
            0
        }
    }

    impl Runner for FakeRunner {
        fn status(&mut self, program: &str, args: &[&str]) -> Result<i32, String> {
            if program == "pgrep" {
                self.calls.push(format!("pgrep {}", args.join(" ")));
                return Ok(self.pgrep_status);
            }
            Ok(self.record(program, args))
        }
        fn output(&mut self, program: &str, args: &[&str]) -> Result<(i32, String), String> {
            self.calls.push(format!("{program} {}", args.join(" ")));
            Ok((0, self.launchctl_list.pop_front().unwrap_or_default()))
        }
    }

    fn fixture_app(root: &Path, name: &str, version: &str) -> PathBuf {
        let app = root.join(name);
        let macos = app.join("Contents/MacOS");
        fs::create_dir_all(&macos).unwrap();
        fs::write(app.join("version"), version).unwrap();
        for tool in [
            "Meltype",
            "MeltypeRegisterInputSource",
            "MeltypeSelectInputSource",
        ] {
            let path = macos.join(tool);
            fs::write(&path, "fixture").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
            }
        }
        app
    }

    fn temp_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "meltype-mac-install-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .subsec_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        // Windowsの一時フォルダーは8.3短縮名（RUNNER~1等）を含むことがあり、
        // canonicalizeした側（\\?\付き実名）と字面が食い違う。最初から
        // 正規化した形にそろえて、派生パス同士の比較がOSによらず成立するようにする。
        fs::canonicalize(&root).unwrap_or(root)
    }

    #[test]
    fn install_app_replaces_after_verifying_and_cleans_stage() {
        let root = temp_root("replace");
        let source = fixture_app(&root, "source.app", "new");
        let target = fixture_app(&root.join("Input Methods"), "Meltype.app", "previous");
        let mut runner = FakeRunner::default();
        install_app(&mut runner, &source, &target).unwrap();
        assert_eq!(fs::read_to_string(target.join("version")).unwrap(), "new");
        let kinds: Vec<&str> = runner
            .calls
            .iter()
            .map(|call| call.split(' ').next().unwrap())
            .collect();
        assert_eq!(
            kinds,
            ["ditto", "codesign", "pkill", "codesign", LSREGISTER, LSREGISTER, LSREGISTER]
        );
        // 一時フォルダーは残らない。
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn install_app_signature_failure_keeps_previous_and_never_stops_ime() {
        let root = temp_root("signature");
        let source = fixture_app(&root, "source.app", "new");
        let target = fixture_app(&root.join("Input Methods"), "Meltype.app", "previous");
        let mut runner = FakeRunner {
            fail_codesign_on: Some(1),
            ..FakeRunner::default()
        };
        assert!(install_app(&mut runner, &source, &target).is_err());
        assert_eq!(
            fs::read_to_string(target.join("version")).unwrap(),
            "previous"
        );
        assert!(!runner.calls.iter().any(|call| call.starts_with("pkill")));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn install_app_final_verification_failure_rolls_back() {
        let root = temp_root("rollback");
        let source = fixture_app(&root, "source.app", "new");
        let target = fixture_app(&root.join("Input Methods"), "Meltype.app", "previous");
        let mut runner = FakeRunner {
            fail_codesign_on: Some(2),
            ..FakeRunner::default()
        };
        assert!(install_app(&mut runner, &source, &target).is_err());
        assert_eq!(
            fs::read_to_string(target.join("version")).unwrap(),
            "previous"
        );
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn install_app_partial_without_previous_is_removed() {
        let root = temp_root("partial");
        let source = fixture_app(&root, "source.app", "new");
        let target = root.join("Input Methods/Meltype.app");
        let mut runner = FakeRunner {
            fail_codesign_on: Some(2),
            ..FakeRunner::default()
        };
        assert!(install_app(&mut runner, &source, &target).is_err());
        assert!(!target.exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn start_input_method_already_running_and_launchd_ready() {
        let root = temp_root("start");
        let app = root.join("Meltype.app");
        let mut out = Vec::new();
        let mut err = Vec::new();
        let mut runner = FakeRunner {
            pgrep_status: 0,
            ..FakeRunner::default()
        };
        start_input_method(
            &mut runner,
            &app,
            &root.join("logs"),
            &mut |_| {},
            &mut out,
            &mut err,
        )
        .unwrap();
        assert!(String::from_utf8(out).unwrap().contains("started by macOS"));
        assert!(!runner.calls.iter().any(|call| call.contains("submit")));

        let mut runner = FakeRunner {
            pgrep_status: 1,
            launchctl_list: VecDeque::from([
                String::new(),
                "\"PID\" = 123; Meltype_Connection".into(),
            ]),
            ..FakeRunner::default()
        };
        let mut out = Vec::new();
        start_input_method(
            &mut runner,
            &app,
            &root.join("logs"),
            &mut |_| {},
            &mut out,
            &mut err,
        )
        .unwrap();
        assert!(runner.calls[0].starts_with("launchctl remove"));
        assert!(runner.calls.iter().any(|call| {
            // Windowsではパスの区切りがバックスラッシュになるため、そろえてから比べる。
            let call = call.replace('\\', "/");
            call.contains("submit -l io.github.yksr-melt.Meltype.manual")
                && call.contains("Meltype.stdout.log")
                && call.contains("Meltype.stderr.log")
                && call.ends_with("Meltype.app/Contents/MacOS/Meltype")
        }));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn start_input_method_retries_three_times_then_fails() {
        let root = temp_root("retry");
        let mut runner = FakeRunner {
            pgrep_status: 1,
            ..FakeRunner::default()
        };
        let mut out = Vec::new();
        let mut err = Vec::new();
        let result = start_input_method(
            &mut runner,
            &root.join("Meltype.app"),
            &root.join("logs"),
            &mut |_| {},
            &mut out,
            &mut err,
        );
        assert!(result.is_err());
        assert_eq!(
            runner
                .calls
                .iter()
                .filter(|call| call.contains("submit"))
                .count(),
            3
        );
        let err = String::from_utf8(err).unwrap();
        assert!(err.contains("attempt 3 did not become ready"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn install_distributed_runs_full_sequence() {
        let root = temp_root("distributed");
        let package = root.join("package");
        fixture_app(&package, "Meltype.app", "new");
        let home = root.join("home");
        let mut runner = FakeRunner {
            pgrep_status: 0,
            ..FakeRunner::default()
        };
        let mut out = Vec::new();
        let mut err = Vec::new();
        install_distributed(
            &mut runner,
            &package,
            &home,
            &mut |_| {},
            &mut out,
            &mut err,
        )
        .unwrap();
        let target = home.join("Library/Input Methods/Meltype.app");
        assert_eq!(fs::read_to_string(target.join("version")).unwrap(), "new");
        let calls = runner.calls.join("\n");
        for expected in [
            "xattr -dr com.apple.quarantine",
            "Meltype --register-input-source",
            "MeltypeRegisterInputSource",
            "-f",
            "MeltypeSelectInputSource",
        ] {
            assert!(calls.contains(expected), "{expected} not in:\n{calls}");
        }
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains("インストールしました"));
        assert!(out.contains("入力ソースとして選択しました"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn install_distributed_missing_app_and_selector_fallback() {
        let root = temp_root("missing");
        let mut runner = FakeRunner::default();
        let mut out = Vec::new();
        let mut err = Vec::new();
        assert!(install_distributed(
            &mut runner,
            &root,
            &root.join("home"),
            &mut |_| {},
            &mut out,
            &mut err,
        )
        .is_err());
        // 選択ツールが無くSwiftフォールバックも無ければ導入前に止まる。
        let package = root.join("package");
        let app = fixture_app(&package, "Meltype.app", "new");
        fs::remove_file(app.join("Contents/MacOS/MeltypeSelectInputSource")).unwrap();
        assert!(install_distributed(
            &mut runner,
            &package,
            &root.join("home"),
            &mut |_| {},
            &mut out,
            &mut err,
        )
        .is_err());
        assert!(runner.calls.is_empty());
        fs::remove_dir_all(root).unwrap();
    }
}
