// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! Linux の更新。検証した配布パッケージをシステムの GUI に渡す。
//! ユーザー領域の更新タイマーもここで登録し、systemd 非対応では
//! デスクトップのログイン時に確認する。
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

const RELEASES_URL: &str =
    "https://api.github.com/repos/appipinopi/Meltype-Flash/releases?per_page=20";
const DOWNLOAD_PREFIX: &str = "https://github.com/appipinopi/Meltype-Flash/releases/download/";
const MARKER: &str = "# Meltype-FLASH managed updates\n";
const NAME: &str = "meltype-flash-update";
/// 設定アプリ自身をバックグラウンド更新として起動する隠し引数。
pub const BACKGROUND_ARG: &str = "--background-update-run";

type Fetch<'a> = &'a mut dyn FnMut(&str, &mut dyn Write) -> Result<(), String>;
type Install<'a> = &'a mut dyn FnMut(&Path, bool) -> Result<(), String>;
/// 選んだパッケージのタグ・配布元 URL・SHA-256。
type PackageChoice = (String, String, String);
/// コマンドの終了コード・標準出力・標準エラー。
type CommandOutput = (i32, String, String);
type RunCommand<'a> = &'a mut dyn FnMut(&[PathBuf], Duration) -> Result<CommandOutput, String>;

/// 文字列の中の最初の `数字.数字.数字` を版として取り出す。
fn find_version(text: &str) -> Option<((u64, u64, u64), &str)> {
    let bytes = text.as_bytes();
    let mut start = 0;
    while start < bytes.len() {
        if !bytes[start].is_ascii_digit() {
            start += 1;
            continue;
        }
        let mut parts = [0u64; 3];
        let mut at = start;
        let mut found = true;
        for (index, part) in parts.iter_mut().enumerate() {
            let digits = at;
            while at < bytes.len() && bytes[at].is_ascii_digit() {
                *part = part
                    .saturating_mul(10)
                    .saturating_add(u64::from(bytes[at] - b'0'));
                at += 1;
            }
            if at == digits || (index < 2 && bytes.get(at) != Some(&b'.')) {
                found = false;
                break;
            }
            if index < 2 {
                at += 1;
            }
        }
        if found {
            return Some(((parts[0], parts[1], parts[2]), &text[start..at]));
        }
        start += 1;
    }
    None
}

fn valid_digest(digest: &str) -> bool {
    digest
        .strip_prefix("sha256:")
        .is_some_and(|hex| hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// 公開済みリリースから、この環境向けで一番新しい検証可能なパッケージを選ぶ。
/// GitHub のリリース一覧は版の順に並ぶとは限らない (1.0.9 が 1.0.10 より前に
/// 来ることがある) ため、一覧の先頭ではなく一番新しい版を選ぶ。
/// 現在の版以下しか無ければ `Ok(None)` (最新)。
fn select_package(
    releases: &Value,
    current: (u64, u64, u64),
    arch: &str,
    deb: bool,
) -> Result<Option<PackageChoice>, String> {
    let suffix = if deb {
        format!("_{arch}.deb")
    } else {
        format!(
            ".{}.rpm",
            if arch == "amd64" { "x86_64" } else { "aarch64" }
        )
    };
    let published = format!(
        "Meltype-flash-Linux-{}.{}",
        if arch == "amd64" { "x64" } else { "arm64" },
        if deb { "deb" } else { "rpm" }
    );
    let mut best: Option<((u64, u64, u64), PackageChoice)> = None;
    let mut seen = false;
    for release in releases.as_array().into_iter().flatten() {
        if release["draft"].as_bool().unwrap_or(false)
            || release["prerelease"].as_bool().unwrap_or(false)
        {
            continue;
        }
        let Some(tag) = release["tag_name"].as_str() else {
            continue;
        };
        let Some((version, _)) = find_version(tag) else {
            continue;
        };
        for asset in release["assets"].as_array().into_iter().flatten() {
            let Some(name) = asset["name"].as_str() else {
                continue;
            };
            if name != published && !(name.starts_with("meltype-flash") && name.ends_with(&suffix))
            {
                continue;
            }
            let digest = asset["digest"].as_str().unwrap_or("");
            if !valid_digest(digest) {
                continue;
            }
            let url = asset["browser_download_url"].as_str().unwrap_or("");
            if !url.starts_with(DOWNLOAD_PREFIX) {
                return Err("配布元が一致しません".into());
            }
            seen = true;
            if version <= current {
                continue;
            }
            if best.as_ref().is_none_or(|(known, ..)| version > *known) {
                best = Some((version, (tag.into(), url.into(), digest.into())));
            }
            break;
        }
    }
    match best {
        Some((_, choice)) => Ok(Some(choice)),
        None if seen => Ok(None),
        None => Err("この環境用の検証可能な公開パッケージがありません".into()),
    }
}

fn update_with(
    apply: bool,
    current: &str,
    machine: &str,
    deb: bool,
    rpm_available: bool,
    fetch: Fetch,
    install: Install,
) -> Result<String, String> {
    let arch = match machine {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        _ => return Err("未対応のCPUです".into()),
    };
    // 形式は、たまたまあるコマンドではなくパッケージのデータベースで選ぶ。
    if !deb && !rpm_available {
        return Err("deb / rpm対応の環境で実行してください".into());
    }
    let mut body = Vec::new();
    fetch(RELEASES_URL, &mut body)?;
    let releases: Value = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    let (current_version, _) =
        find_version(current).ok_or_else(|| "バージョンを確認できません".to_string())?;
    let Some((tag, url, digest)) = select_package(&releases, current_version, arch, deb)? else {
        return Ok("現在のバージョンは最新です。".into());
    };
    if !apply {
        return Ok(format!(
            "Linux版 {tag} を利用できます。「ダウンロード・更新」で導入できます。"
        ));
    }
    let directory = tempfile::Builder::new()
        .prefix("meltype-update-")
        .tempdir()
        .map_err(|e| e.to_string())?;
    let package = directory.path().join(if deb {
        "meltype-flash.deb"
    } else {
        "meltype-flash.rpm"
    });
    {
        let mut output = std::fs::File::create(&package).map_err(|e| e.to_string())?;
        fetch(&url, &mut output)?;
    }
    let mut stream = std::fs::File::open(&package).map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 8192];
    loop {
        let read = stream.read(&mut buffer).map_err(|e| e.to_string())?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
    }
    let actual = format!("{:x}", hash.finalize());
    if !actual.eq_ignore_ascii_case(&digest["sha256:".len()..]) {
        return Err("配布ファイルのSHA-256が一致しません".into());
    }
    install(&package, deb)?;
    Ok(format!(
        "{tag} へ更新しました。設定画面を閉じて開き直してください。入力メソッドは再ログイン後に反映されます。"
    ))
}

fn fetch_https(url: &str, output: &mut dyn Write) -> Result<(), String> {
    if !url.starts_with("https://") {
        return Err("HTTPS URL required".into());
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .into();
    let mut response = agent
        .get(url)
        .header("User-Agent", "Meltype-Flash-Updater")
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| e.to_string())?;
    std::io::copy(&mut response.body_mut().as_reader(), output).map_err(|e| e.to_string())?;
    Ok(())
}

fn which(name: &str) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let usable = |path: &Path| {
        path.is_file()
            && std::fs::metadata(path).is_ok_and(|meta| meta.permissions().mode() & 0o111 != 0)
    };
    if name.contains('/') {
        let path = PathBuf::from(name);
        return usable(&path).then_some(path);
    }
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join(name))
            .find(|path| usable(path))
    })
}

fn wait_timeout(
    child: &mut std::process::Child,
    timeout: Duration,
) -> Option<std::process::ExitStatus> {
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(50));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// コマンドを実行し、終了コードと標準出力・標準エラーを返す。
/// 出力は一時ファイルに受けるので、大量の出力でも止まらない。
fn run_capture(args: &[PathBuf], timeout: Duration) -> Result<CommandOutput, String> {
    let stdout = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
    let stderr = tempfile::NamedTempFile::new().map_err(|e| e.to_string())?;
    let mut child = std::process::Command::new(&args[0])
        .args(&args[1..])
        .stdin(std::process::Stdio::null())
        .stdout(stdout.reopen().map_err(|e| e.to_string())?)
        .stderr(stderr.reopen().map_err(|e| e.to_string())?)
        .spawn()
        .map_err(|e| e.to_string())?;
    let Some(status) = wait_timeout(&mut child, timeout) else {
        return Err("コマンドが時間切れになりました".into());
    };
    let read = |file: &tempfile::NamedTempFile| {
        let mut handle = file.reopen().map_err(|e| e.to_string())?;
        handle.rewind().map_err(|e| e.to_string())?;
        let mut text = String::new();
        handle
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        Ok::<String, String>(text)
    };
    Ok((status.code().unwrap_or(-1), read(&stdout)?, read(&stderr)?))
}

fn install_package_with(
    package: &Path,
    deb: bool,
    find: &dyn Fn(&str) -> Option<PathBuf>,
    run: RunCommand,
) -> Result<(), String> {
    let manager = find(if deb { "apt-get" } else { "dnf" });
    let authority = find("pkexec");
    let (Some(manager), Some(authority)) = (manager, authority) else {
        return Err(
            "更新にはPolicyKitとapt-get / dnfが必要です。配布パッケージをアプリセンターで開いてください。"
                .into(),
        );
    };
    let args = vec![
        authority,
        manager,
        "install".into(),
        "-y".into(),
        package.to_path_buf(),
    ];
    let (code, stdout, stderr) = run(&args, Duration::from_secs(600))?;
    if matches!(code, 126 | 127) {
        return Err("更新の認証がキャンセルされたか、許可されませんでした。".into());
    }
    if code != 0 {
        let detail = if stderr.is_empty() { &stdout } else { &stderr };
        let tail: String = detail
            .chars()
            .skip(detail.chars().count().saturating_sub(4000))
            .collect();
        return Err(format!("パッケージ更新に失敗しました: {tail}"));
    }
    Ok(())
}

fn install_package(package: &Path, deb: bool) -> Result<(), String> {
    install_package_with(package, deb, &which, &mut run_capture)
}

/// 更新の確認 (`apply` が偽) または導入まで行い、表示する文を返す。
pub fn check_or_apply(apply: bool, current: &str) -> Result<String, String> {
    let deb = Path::new("/var/lib/dpkg/status").exists();
    update_with(
        apply,
        current,
        std::env::consts::ARCH,
        deb,
        which("rpm").is_some(),
        &mut fetch_https,
        &mut install_package,
    )
}

fn systemctl(args: &[&str]) -> bool {
    let spawned = std::process::Command::new("systemctl")
        .arg("--user")
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    match spawned {
        Ok(mut child) => {
            wait_timeout(&mut child, Duration::from_secs(5)).is_some_and(|status| status.success())
        }
        Err(_) => false,
    }
}

/// 管理対象のファイルだけを書き換え・削除する。同名の管理対象外ファイルは保持する。
fn managed(path: &Path, text: Option<&str>) -> Result<(), String> {
    if path.exists() {
        let current = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        if !current.starts_with(MARKER) {
            return Err(format!(
                "同名の管理対象外ファイルがあるため更新設定を変更できません: {}",
                path.display()
            ));
        }
    }
    match text {
        None => match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error.to_string()),
        },
        Some(text) => {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(path, format!("{MARKER}{text}")).map_err(|e| e.to_string())
        }
    }
}

/// systemd のユニットとデスクトップファイルでの引数の囲み方。
fn quote(value: &str, desktop: bool) -> String {
    let mut text = value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%");
    if desktop {
        text = text.replace('`', "\\`").replace('$', "\\$");
    } else {
        text = text.replace('$', "$$");
    }
    let text = format!("\"{text}\"");
    if desktop {
        text.replace('\\', "\\\\")
    } else {
        text
    }
}

fn configure_with(
    config: &Path,
    exe: &Path,
    root: &Path,
    binary_dir: &Path,
    version: &str,
    enabled: bool,
    run_systemctl: &mut dyn FnMut(&[&str]) -> bool,
) -> Result<&'static str, String> {
    let service = config.join("systemd/user").join(format!("{NAME}.service"));
    let timer = service.with_extension("timer");
    let desktop = config.join("autostart").join(format!("{NAME}.desktop"));
    if !enabled {
        run_systemctl(&["disable", "--now", &format!("{NAME}.timer")]);
        for path in [&desktop, &timer, &service] {
            managed(path, None)?;
        }
        run_systemctl(&["daemon-reload"]);
        return Ok("disabled");
    }
    let args = [
        exe.to_string_lossy().into_owned(),
        BACKGROUND_ARG.into(),
        root.to_string_lossy().into_owned(),
        binary_dir.to_string_lossy().into_owned(),
        version.into(),
    ];
    let joined = |desktop: bool| {
        args.iter()
            .map(|arg| quote(arg, desktop))
            .collect::<Vec<_>>()
            .join(" ")
    };
    managed(
        &service,
        Some(&format!(
            "[Unit]\nDescription=Meltype-FLASH update check\n[Service]\nType=oneshot\nExecStart={}\n",
            joined(false)
        )),
    )?;
    managed(
        &timer,
        Some("[Unit]\nDescription=Meltype-FLASH daily update check\n[Timer]\nOnStartupSec=5min\nOnUnitActiveSec=1d\nOnCalendar=daily\nPersistent=true\n[Install]\nWantedBy=timers.target\n"),
    )?;
    if run_systemctl(&["daemon-reload"])
        && run_systemctl(&["enable", "--now", &format!("{NAME}.timer")])
    {
        managed(&desktop, None)?;
        return Ok("daily");
    }
    run_systemctl(&["disable", "--now", &format!("{NAME}.timer")]);
    managed(
        &desktop,
        Some(&format!(
            "[Desktop Entry]\nType=Application\nName=Meltype-FLASH 更新確認\nNoDisplay=true\nTerminal=false\nExec={}\n",
            joined(true)
        )),
    )?;
    Ok("login")
}

fn config_home() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("XDG_CONFIG_HOME") {
        return Ok(PathBuf::from(path));
    }
    std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join(".config"))
        .ok_or_else(|| "ホームフォルダーを確認できません".to_string())
}

fn data_home() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("XDG_DATA_HOME") {
        return Some(PathBuf::from(path));
    }
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
}

/// 自動更新の登録・解除。設定アプリ自身をタイマーとログイン時の起動先にする。
pub fn configure(
    root: &Path,
    binary_dir: &Path,
    version: &str,
    enabled: bool,
) -> Result<&'static str, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    configure_with(
        &config_home()?,
        &exe,
        root,
        binary_dir,
        version,
        enabled,
        &mut systemctl,
    )
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|n| n != 0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(items) => !items.is_empty(),
    }
}

fn same_local_date(first: f64, second: f64) -> bool {
    let date = |stamp: f64| {
        let seconds = stamp.floor();
        chrono::DateTime::from_timestamp(seconds as i64, ((stamp - seconds) * 1e9) as u32)
            .map(|moment| moment.with_timezone(&chrono::Local).date_naive())
    };
    date(first).is_some() && date(first) == date(second)
}

fn run_with(
    root: &Path,
    binary_dir: &Path,
    data: Option<PathBuf>,
    fallback: &str,
    now: &dyn Fn() -> f64,
    probe: &dyn Fn(&Path) -> Result<String, String>,
    apply: &mut dyn FnMut(&str) -> Result<(), String>,
) -> Result<(), String> {
    let settings: Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("config.json")).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    if !truthy(&settings["AutoUpdate"]) {
        return Ok(());
    }
    let lock = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(root.join(".update-check.lock"))
        .map_err(|e| e.to_string())?;
    match fs2::FileExt::try_lock_exclusive(&lock) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return Ok(()),
        Err(error) => return Err(error.to_string()),
    }
    let stamp = root.join(".last-update-check");
    if let Ok(previous) = std::fs::read_to_string(&stamp)
        .map_err(|_| ())
        .and_then(|text| text.trim().parse::<f64>().map_err(|_| ()))
    {
        let current = now();
        if previous <= current && same_local_date(previous, current) {
            return Ok(());
        }
    }
    let mut choices = vec![
        binary_dir.join("meltype-rs"),
        PathBuf::from("/usr/libexec/meltype-flash/ibus/meltype-rs"),
    ];
    if let Some(data) = data {
        choices.push(data.join("Meltype-flash/ibus/meltype-rs"));
    }
    let cli = choices
        .iter()
        .find(|path| path.is_file())
        .unwrap_or(&choices[0]);
    let mut version = fallback.to_owned();
    if cli.is_file() {
        let output = probe(cli)?;
        if let Some((_, matched)) = find_version(&output) {
            version = matched.to_owned();
        }
    }
    apply(&version)?;
    std::fs::write(&stamp, now().to_string()).map_err(|e| e.to_string())
}

fn probe_version(cli: &Path) -> Result<String, String> {
    let args = vec![cli.to_path_buf(), "--version".into()];
    let (code, stdout, _) = run_capture(&args, Duration::from_secs(5))?;
    if code != 0 {
        return Err(format!("バージョン確認に失敗しました（終了コード {code}）"));
    }
    Ok(stdout)
}

/// バックグラウンド更新の実行。自動更新が入っているときだけ、1 日 1 回まで確認する。
pub fn background_run(root: &Path, binary_dir: &Path, fallback: &str) -> Result<(), String> {
    run_with(
        root,
        binary_dir,
        data_home(),
        fallback,
        &|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0.0, |elapsed| elapsed.as_secs_f64())
        },
        &probe_version,
        &mut |version| check_or_apply(true, version).map(|_| ()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::{Cell, RefCell};

    fn asset(name: &str) -> Value {
        json!({
            "name": name,
            "digest": format!("sha256:{}", "a".repeat(64)),
            "browser_download_url":
                "https://github.com/appipinopi/Meltype-Flash/releases/download/v1.0.2/test.deb",
        })
    }

    /// ネットワークとインストールを行わない更新の実行。
    fn run_update(
        releases: Value,
        current: &str,
        apply: bool,
        package: &[u8],
    ) -> (Result<String, String>, usize) {
        let installed = Cell::new(0);
        let mut fetch = |url: &str, output: &mut dyn Write| -> Result<(), String> {
            let bytes = if url.contains("api.github.com") {
                serde_json::to_vec(&releases).unwrap()
            } else {
                package.to_vec()
            };
            output.write_all(&bytes).map_err(|e| e.to_string())
        };
        let mut install = |_: &Path, _: bool| -> Result<(), String> {
            installed.set(installed.get() + 1);
            Ok(())
        };
        let result = update_with(
            apply,
            current,
            "x86_64",
            true,
            false,
            &mut fetch,
            &mut install,
        );
        (result, installed.get())
    }

    #[test]
    fn newer_release_is_offered() {
        let releases =
            json!([{"tag_name": "v1.0.2", "assets": [asset("meltype-flash_1.0.2_amd64.deb")]}]);
        let (result, _) = run_update(releases, "1.0.1", false, b"");
        assert!(result.unwrap().contains("利用できます"));
    }

    #[test]
    fn published_asset_name_is_offered() {
        let releases =
            json!([{"tag_name": "v1.0.2", "assets": [asset("Meltype-flash-Linux-x64.deb")]}]);
        let (result, _) = run_update(releases, "1.0.1", false, b"");
        assert!(result.unwrap().contains("利用できます"));
    }

    #[test]
    fn newest_version_wins_and_drafts_are_skipped() {
        let releases = json!([
            {"tag_name": "v1.0.9", "assets": [asset("Meltype-flash-Linux-x64.deb")]},
            {"tag_name": "v1.0.11", "draft": true, "assets": [asset("Meltype-flash-Linux-x64.deb")]},
            {"tag_name": "v1.0.12", "prerelease": true, "assets": [asset("Meltype-flash-Linux-x64.deb")]},
            {"tag_name": "v1.0.10", "assets": [asset("Meltype-flash-Linux-x64.deb")]},
        ]);
        let (result, _) = run_update(releases, "1.0.1", false, b"");
        assert!(result.unwrap().contains("v1.0.10"));
    }

    #[test]
    fn current_release_is_latest() {
        let releases =
            json!([{"tag_name": "v1.0.2", "assets": [asset("meltype-flash_1.0.2_amd64.deb")]}]);
        let (result, _) = run_update(releases, "1.0.2", false, b"");
        assert_eq!(result.unwrap(), "現在のバージョンは最新です。");
    }

    #[test]
    fn missing_digest_is_not_offered() {
        let mut broken = asset("meltype-flash_1.0.2_amd64.deb");
        broken["digest"] = json!("");
        let releases = json!([{"tag_name": "v1.0.2", "assets": [broken]}]);
        let (result, _) = run_update(releases, "1.0.1", false, b"");
        assert!(result.unwrap_err().contains("公開パッケージ"));
    }

    #[test]
    fn foreign_download_url_is_rejected() {
        let mut foreign = asset("Meltype-flash-Linux-x64.deb");
        foreign["browser_download_url"] = json!("https://example.com/test.deb");
        let releases = json!([{"tag_name": "v1.0.2", "assets": [foreign]}]);
        let (result, _) = run_update(releases, "1.0.1", false, b"");
        assert!(result.unwrap_err().contains("配布元が一致しません"));
    }

    #[test]
    fn rpm_names_are_selected_on_rpm_systems() {
        for name in [
            "Meltype-flash-Linux-arm64.rpm",
            "meltype-flash-1.0.2-1.aarch64.rpm",
        ] {
            let releases = json!([{"tag_name": "v1.0.2", "assets": [asset(name)]}]);
            let mut fetch = |_: &str, output: &mut dyn Write| -> Result<(), String> {
                output
                    .write_all(&serde_json::to_vec(&releases).unwrap())
                    .map_err(|e| e.to_string())
            };
            let mut install = |_: &Path, _: bool| -> Result<(), String> { Ok(()) };
            let result = update_with(
                false,
                "1.0.1",
                "aarch64",
                false,
                true,
                &mut fetch,
                &mut install,
            );
            assert!(result.unwrap().contains("利用できます"), "{name}");
        }
    }

    #[test]
    fn unsupported_environment_is_rejected() {
        let mut fetch = |_: &str, _: &mut dyn Write| -> Result<(), String> { Ok(()) };
        let mut install = |_: &Path, _: bool| -> Result<(), String> { Ok(()) };
        assert!(update_with(
            false,
            "1.0.1",
            "riscv64",
            true,
            false,
            &mut fetch,
            &mut install
        )
        .unwrap_err()
        .contains("未対応のCPU"));
        assert!(update_with(
            false,
            "1.0.1",
            "x86_64",
            false,
            false,
            &mut fetch,
            &mut install
        )
        .unwrap_err()
        .contains("deb / rpm"));
    }

    #[test]
    fn corrupt_download_never_opens_installer() {
        let releases =
            json!([{"tag_name": "v1.0.2", "assets": [asset("meltype-flash_1.0.2_amd64.deb")]}]);
        let (result, installed) = run_update(releases, "1.0.1", true, b"corrupt package");
        assert!(result.unwrap_err().contains("SHA-256"));
        assert_eq!(installed, 0);
    }

    #[test]
    fn verified_download_is_installed() {
        let mut good = asset("Meltype-flash-Linux-x64.deb");
        good["digest"] = json!(format!("sha256:{:x}", Sha256::digest(b"package")));
        let releases = json!([{"tag_name": "v1.0.2", "assets": [good]}]);
        let (result, installed) = run_update(releases, "1.0.1", true, b"package");
        assert!(result.unwrap().contains("v1.0.2 へ更新しました"));
        assert_eq!(installed, 1);
    }

    #[test]
    fn install_waits_for_package_manager_and_reports_cancellation() {
        let find = |name: &str| Some(PathBuf::from(format!("/usr/bin/{name}")));
        let seen = RefCell::new(Vec::new());
        let mut run = |args: &[PathBuf], timeout: Duration| {
            seen.borrow_mut().push((args.to_vec(), timeout));
            Ok((0, String::new(), String::new()))
        };
        install_package_with(Path::new("/tmp/package.deb"), true, &find, &mut run).unwrap();
        let seen = seen.borrow();
        assert_eq!(
            seen[0].0,
            [
                PathBuf::from("/usr/bin/pkexec"),
                PathBuf::from("/usr/bin/apt-get"),
                PathBuf::from("install"),
                PathBuf::from("-y"),
                PathBuf::from("/tmp/package.deb"),
            ]
        );
        assert_eq!(seen[0].1, Duration::from_secs(600));
        drop(seen);
        for code in [126, 127] {
            let mut cancelled =
                |_: &[PathBuf], _: Duration| Ok((code, String::new(), String::new()));
            let error =
                install_package_with(Path::new("/tmp/package.deb"), true, &find, &mut cancelled)
                    .unwrap_err();
            assert!(error.contains("キャンセル"), "{code}");
        }
    }

    #[test]
    fn package_manager_failure_is_not_reported_as_success() {
        let find = |name: &str| Some(PathBuf::from(format!("/usr/bin/{name}")));
        let mut run =
            |_: &[PathBuf], _: Duration| Ok((1, String::new(), "dependency failure".to_string()));
        let error =
            install_package_with(Path::new("/tmp/package.deb"), true, &find, &mut run).unwrap_err();
        assert!(error.contains("dependency failure"));
        // 失敗の文は末尾 4000 字まで。
        let mut loud = |_: &[PathBuf], _: Duration| Ok((1, "x".repeat(5000), String::new()));
        let error = install_package_with(Path::new("/tmp/package.deb"), false, &find, &mut loud)
            .unwrap_err();
        assert_eq!(
            error.chars().count(),
            "パッケージ更新に失敗しました: ".chars().count() + 4000
        );
        // PolicyKit やパッケージマネージャが無ければ案内する。
        let missing = |_: &str| None;
        let mut never = |_: &[PathBuf], _: Duration| -> Result<CommandOutput, String> {
            panic!("起動しないはず")
        };
        assert!(
            install_package_with(Path::new("/tmp/package.deb"), true, &missing, &mut never)
                .unwrap_err()
                .contains("PolicyKit")
        );
    }

    fn configure_in(
        root: &Path,
        enabled: bool,
        systemctl_ok: bool,
    ) -> Result<&'static str, String> {
        let mut run = |_: &[&str]| systemctl_ok;
        configure_with(
            &root.join("config"),
            &root.join("meltype-flash"),
            &root.join("data"),
            root,
            "1.0.4",
            enabled,
            &mut run,
        )
    }

    #[test]
    fn daily_timer_and_disable_remove_only_owned_files() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(configure_in(root.path(), true, true).unwrap(), "daily");
        let timer = root
            .path()
            .join("config/systemd/user/meltype-flash-update.timer");
        assert!(std::fs::read_to_string(&timer)
            .unwrap()
            .contains("OnCalendar=daily"));
        let service = std::fs::read_to_string(
            root.path()
                .join("config/systemd/user/meltype-flash-update.service"),
        )
        .unwrap();
        assert!(service.contains("ExecStart="));
        assert!(service.contains(BACKGROUND_ARG));
        assert!(service.contains("meltype-flash\""));
        assert_eq!(configure_in(root.path(), false, true).unwrap(), "disabled");
        assert!(!timer.exists());
    }

    #[test]
    fn login_fallback_when_user_systemd_is_unavailable() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(configure_in(root.path(), true, false).unwrap(), "login");
        let desktop = std::fs::read_to_string(
            root.path()
                .join("config/autostart/meltype-flash-update.desktop"),
        )
        .unwrap();
        assert!(desktop.contains("Exec="));
        assert!(desktop.contains(BACKGROUND_ARG));
    }

    #[test]
    fn foreign_file_is_preserved() {
        let root = tempfile::tempdir().unwrap();
        let desktop = root
            .path()
            .join("config/autostart/meltype-flash-update.desktop");
        std::fs::create_dir_all(desktop.parent().unwrap()).unwrap();
        std::fs::write(&desktop, "foreign").unwrap();
        assert!(configure_in(root.path(), true, false).is_err());
        assert_eq!(std::fs::read_to_string(&desktop).unwrap(), "foreign");
    }

    #[test]
    fn quoting_matches_systemd_and_desktop_rules() {
        assert_eq!(quote("a$b\"c%d\\e", false), "\"a$$b\\\"c%%d\\\\e\"");
        assert_eq!(quote("a$b\"c%d\\e", true), "\"a\\\\$b\\\\\"c%%d\\\\\\\\e\"");
        assert_eq!(
            quote("/home/a b/meltype-flash", false),
            "\"/home/a b/meltype-flash\""
        );
    }

    /// バックグラウンド実行。更新の導入は記録だけする。
    fn run_background(root: &Path, now: f64) -> Vec<String> {
        let applied = RefCell::new(Vec::new());
        let probe = |_: &Path| Ok("Meltype-FLASH 1.0.4".to_string());
        let mut apply = |version: &str| -> Result<(), String> {
            applied.borrow_mut().push(version.to_owned());
            Ok(())
        };
        run_with(
            root,
            root,
            Some(root.join("share")),
            "1.0.3",
            &|| now,
            &probe,
            &mut apply,
        )
        .unwrap();
        applied.into_inner()
    }

    #[test]
    fn successful_recent_check_does_not_run_again() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("config.json"), "{\"AutoUpdate\": true}").unwrap();
        let now = 1_700_000_000.0;
        std::fs::write(root.path().join(".last-update-check"), now.to_string()).unwrap();
        assert!(run_background(root.path(), now).is_empty());
    }

    #[test]
    fn previous_day_does_not_block_the_daily_check() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("config.json"), "{\"AutoUpdate\": true}").unwrap();
        std::fs::write(root.path().join("meltype-rs"), "").unwrap();
        let now = 1_700_000_000.0;
        std::fs::write(
            root.path().join(".last-update-check"),
            (now - 86400.0).to_string(),
        )
        .unwrap();
        // meltype-rs の版 (1.0.4) で更新する。
        assert_eq!(run_background(root.path(), now), ["1.0.4"]);
        assert_eq!(
            std::fs::read_to_string(root.path().join(".last-update-check")).unwrap(),
            now.to_string()
        );
    }

    #[test]
    fn manual_mode_never_starts_a_download() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("config.json"), "{\"AutoUpdate\": false}").unwrap();
        assert!(run_background(root.path(), 1_700_000_000.0).is_empty());
        assert!(!root.path().join(".last-update-check").exists());
    }

    #[test]
    fn concurrent_check_is_skipped() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("config.json"), "{\"AutoUpdate\": true}").unwrap();
        let lock = std::fs::File::create(root.path().join(".update-check.lock")).unwrap();
        fs2::FileExt::lock_exclusive(&lock).unwrap();
        assert!(run_background(root.path(), 1_700_000_000.0).is_empty());
    }
}
