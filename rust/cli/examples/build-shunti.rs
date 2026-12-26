// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! 固定した上流ソースから shunti 任意導入パッケージを作る。モデルは含めない。
//! 旧 rust/build-shunti.py の後継で、引数と成果物は同じ。ただし Linux は
//! Python ヘルパー + libshunti.so ではなく、Windows / macOS と同じ
//! shunti-helper.cpp を g++ でコンパイルした実行ファイル 1 つにし、
//! 配布物名 (shunti-helper) と行プロトコルは維持する。
//!
//! 使い方:
//!   cargo run --locked -p meltype-cli --example build-shunti -- <出力.tar.gz>
//!   cargo run --locked -p meltype-cli --example build-shunti -- <出力.zip> --windows
//!   cargo run --locked -p meltype-cli --example build-shunti -- <出力.zip> --macos <x86_64|arm64>

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const COMMIT: &str = "14801bffb90c9ea5f2dd0f594943a97ea35c8a1a";
const REPO: &str = "shuntilettuce/Japanese-IME-for-HarmonyOS-next";
const USAGE: &str = "usage: cargo run --locked -p meltype-cli --example build-shunti -- \
                     <destination> [--windows | --macos <arch>]";

#[derive(Clone, Debug, PartialEq, Eq)]
enum Mode {
    Linux,
    Windows,
    Macos(String),
}

fn parse_args(args: &[String]) -> Result<Option<(PathBuf, Mode)>, String> {
    let mut destination: Option<PathBuf> = None;
    let mut mode = Mode::Linux;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--help" | "-h" => return Ok(None),
            "--windows" => mode = Mode::Windows,
            "--macos" => {
                let arch = iter.next().ok_or(USAGE)?;
                mode = Mode::Macos(arch.clone());
            }
            _ if destination.is_none() && !arg.starts_with('-') => {
                destination = Some(PathBuf::from(arg));
            }
            _ => return Err(USAGE.into()),
        }
    }
    destination
        .map(|path| Some((path, mode)))
        .ok_or_else(|| USAGE.to_owned())
}

fn repo_root() -> PathBuf {
    if let Ok(current) = std::env::current_dir() {
        let mut cursor: Option<&Path> = Some(&current);
        while let Some(directory) = cursor {
            if directory
                .join("rust/cli/examples/build-shunti.rs")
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

fn upstream_url(name: &str) -> String {
    if matches!(
        name,
        "LICENSE" | "THIRD_PARTY_NOTICES.md" | "DATA_SOURCES.md"
    ) {
        format!("https://raw.githubusercontent.com/{REPO}/{COMMIT}/{name}")
    } else {
        format!("https://raw.githubusercontent.com/{REPO}/{COMMIT}/entry/src/main/cpp/{name}")
    }
}

/// 上流ファイルを取得する。テストでは偽物に差し替える。
trait Fetch {
    fn fetch(&self, name: &str) -> Result<Vec<u8>, String>;
}

struct RealFetch;

impl Fetch for RealFetch {
    fn fetch(&self, name: &str) -> Result<Vec<u8>, String> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .https_only(true)
            .timeout_global(Some(Duration::from_secs(60)))
            .build()
            .into();
        let mut response = agent
            .get(&upstream_url(name))
            .header("User-Agent", "Meltype-flash-Shunti-Build")
            .call()
            .map_err(|error| format!("{name}: {error}"))?;
        let mut bytes = Vec::new();
        response
            .body_mut()
            .as_reader()
            .take(64 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("{name}: {error}"))?;
        if bytes.len() > 64 * 1024 * 1024 {
            return Err(format!("{name}: upstream file is too large"));
        }
        Ok(bytes)
    }
}

fn run_command(command: &mut Command, label: &str) -> Result<(), String> {
    let status = command
        .status()
        .map_err(|error| format!("{label}: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{label} failed: {}", status.code().unwrap_or(-1)))
    }
}

/// Linux: エンジンとヘルパーを 1 つの実行ファイルにする。
fn linux_command(root: &Path) -> Command {
    let mut command = Command::new("g++");
    command.args(["-std=c++17", "-O2", "-pthread"]);
    command
        .arg(root.join("engine.cpp"))
        .arg(root.join("shunti-helper.cpp"))
        .arg("-o")
        .arg(root.join("shunti-helper"));
    command
}

/// macOS: 旧版と同じ clang++ + ad-hoc 署名。
fn macos_commands(repo: &Path, root: &Path, arch: &str) -> Result<Vec<Command>, String> {
    let mut compile = Command::new("clang++");
    compile.args([
        "-std=c++17",
        "-O2",
        "-arch",
        arch,
        "-mmacosx-version-min=13.0",
        "-pthread",
    ]);
    if arch == "x86_64" {
        std::fs::copy(repo.join("rust/ai/x86-cpu.h"), root.join("x86-cpu.h"))
            .map_err(|error| error.to_string())?;
        compile.arg("-include").arg(root.join("x86-cpu.h"));
    }
    compile
        .arg(root.join("engine.cpp"))
        .arg(root.join("shunti-helper.cpp"))
        .arg("-o")
        .arg(root.join("shunti-helper"));
    let mut sign = Command::new("codesign");
    sign.args(["--force", "--sign", "-"])
        .arg(root.join("shunti-helper"));
    Ok(vec![compile, sign])
}

/// vcvarsall の出力 (`set`) を環境変数の表にする。キーは大文字化する。
fn parse_vcvars_environment(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter(|line| !line.starts_with('='))
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.to_ascii_uppercase(), value.to_owned()))
        .collect()
}

fn find_in_path(program: &str, path: &str) -> Option<PathBuf> {
    path.split(';')
        .filter(|directory| !directory.is_empty())
        .map(|directory| Path::new(directory).join(program))
        .find(|candidate| candidate.is_file())
}

/// Windows: MSVC でエンジン (AVX2 版含む) とヘルパーを静的リンクする。
fn windows_build(root: &Path) -> Result<(), String> {
    let program_files =
        std::env::var_os("ProgramFiles(x86)").ok_or("MSVC x64 build tools are required")?;
    let vswhere = Path::new(&program_files).join("Microsoft Visual Studio/Installer/vswhere.exe");
    let output = Command::new(&vswhere)
        .args([
            "-latest",
            "-products",
            "*",
            "-requires",
            "Microsoft.VisualStudio.Component.VC.Tools.x86.x64",
            "-property",
            "installationPath",
        ])
        .output()
        .map_err(|error| format!("vswhere: {error}"))?;
    let vs = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if !output.status.success() || vs.is_empty() {
        return Err("MSVC x64 build tools are required".into());
    }
    let vcvars = Path::new(&vs).join("VC/Auxiliary/Build/vcvarsall.bat");
    let environment = Command::new("cmd.exe")
        .args(["/d", "/s", "/c"])
        .arg(format!("\"\"{}\" x64 >nul && set\"", vcvars.display()))
        .output()
        .map_err(|error| format!("vcvarsall: {error}"))?;
    if !environment.status.success() {
        return Err("MSVC x64 build tools are required".into());
    }
    let env = parse_vcvars_environment(&String::from_utf8_lossy(&environment.stdout));
    let compiler = env
        .get("PATH")
        .and_then(|path| find_in_path("cl.exe", path))
        .ok_or("Cannot locate MSVC compiler")?;
    let objects = root.join("objects");
    std::fs::create_dir(&objects).map_err(|error| error.to_string())?;
    let common = [
        "/nologo",
        "/utf-8",
        "/std:c++17",
        "/EHsc",
        "/O2",
        "/MT",
        "/D_CRT_SECURE_NO_WARNINGS",
    ];
    // AVX2 実装だけ AVX2 有効でコンパイルし、実行時判定で使い分ける。
    for name in ["engine.cpp", "engine_avx2.cpp", "shunti-helper.cpp"] {
        let mut command = Command::new(&compiler);
        command
            .args(common)
            .arg("/c")
            .arg(root.join(name))
            .arg(format!(
                "/Fo{}",
                objects
                    .join(Path::new(name).with_extension("obj"))
                    .display()
            ));
        if name == "engine_avx2.cpp" {
            command.arg("/arch:AVX2");
        }
        command.env_clear().envs(&env).current_dir(&objects);
        run_command(&mut command, "cl.exe")?;
    }
    let mut link = Command::new(&compiler);
    link.args(common);
    for name in ["engine.obj", "engine_avx2.obj", "shunti-helper.obj"] {
        link.arg(objects.join(name));
    }
    link.arg(format!("/Fe{}", root.join("shunti-helper.exe").display()));
    link.env_clear().envs(&env).current_dir(&objects);
    run_command(&mut link, "cl.exe")?;
    std::fs::remove_dir_all(&objects).map_err(|error| error.to_string())?;
    for extension in ["lib", "exp"] {
        let _ = std::fs::remove_file(root.join(format!("shunti-helper.{extension}")));
    }
    Ok(())
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn build_with(
    repo: &Path,
    destination: &Path,
    mode: &Mode,
    fetch: &dyn Fetch,
) -> Result<(), String> {
    let temp = tempfile::Builder::new()
        .prefix("meltype-shunti-build-")
        .tempdir()
        .map_err(|error| error.to_string())?;
    let root = temp.path();
    let mut sources = vec!["engine.cpp", "engine.h", "engine_simd.h", "ai_learn.h"];
    if *mode == Mode::Windows {
        sources.push("engine_avx2.cpp");
    }
    for name in sources
        .into_iter()
        .chain(["LICENSE", "THIRD_PARTY_NOTICES.md", "DATA_SOURCES.md"])
    {
        std::fs::write(root.join(name), fetch.fetch(name)?).map_err(|error| error.to_string())?;
    }
    match mode {
        Mode::Windows | Mode::Macos(_) => {
            std::fs::copy(
                repo.join("rust/shunti-helper.cpp"),
                root.join("shunti-helper.cpp"),
            )
            .map_err(|error| error.to_string())?;
            std::fs::copy(repo.join("LICENSE"), root.join("MELTYPE-LICENSE.txt"))
                .map_err(|error| error.to_string())?;
            match mode {
                Mode::Windows => windows_build(root)?,
                Mode::Macos(arch) => {
                    for mut command in macos_commands(repo, root, arch)? {
                        run_command(&mut command, "clang++/codesign")?;
                    }
                }
                Mode::Linux => unreachable!(),
            }
        }
        Mode::Linux => {
            // Windows / macOS と同じヘルパーを直接コンパイルする。
            // libshunti.so と Python ヘルパーはもう配布しない。
            std::fs::copy(
                repo.join("rust/shunti-helper.cpp"),
                root.join("shunti-helper.cpp"),
            )
            .map_err(|error| error.to_string())?;
            run_command(&mut linux_command(root), "g++")?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(
                    root.join("shunti-helper"),
                    std::fs::Permissions::from_mode(0o755),
                )
                .map_err(|error| error.to_string())?;
            }
        }
    }
    std::fs::write(
        root.join("UPSTREAM.txt"),
        format!(
            "shunti IME / shuntilettuce\nhttps://github.com/{REPO}/tree/{COMMIT}\n\
             コード: MIT、モデル: CC BY 4.0、辞書: CC BY-SA 4.0（各詳細は同梱文書参照）\n\
             モデル・辞書は任意導入時に別途取得します。\n"
        ),
    )
    .map_err(|error| error.to_string())?;
    let mut files: Vec<PathBuf> = std::fs::read_dir(root)
        .map_err(|error| error.to_string())?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .collect();
    files.sort();
    let hashes: BTreeMap<String, String> = files
        .iter()
        .map(|path| {
            let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
            Ok((
                path.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
                sha256_hex(&bytes),
            ))
        })
        .collect::<Result<_, String>>()?;
    let receipt = serde_json::json!({"commit": COMMIT, "files": hashes});
    std::fs::write(
        root.join("runtime-receipt.json"),
        serde_json::to_string(&receipt).map_err(|error| error.to_string())?,
    )
    .map_err(|error| error.to_string())?;
    files.push(root.join("runtime-receipt.json"));
    files.sort();
    if let Some(parent) = destination.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
    }
    match mode {
        Mode::Windows | Mode::Macos(_) => {
            // 旧版と同じく、既存 ZIP は上書きしない。
            let file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(destination)
                .map_err(|error| format!("{}: {error}", destination.display()))?;
            let mut zip = zip::ZipWriter::new(file);
            let options = zip::write::FileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated)
                .unix_permissions(0o644);
            for path in &files {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                let permissions = if name == "shunti-helper" {
                    0o755
                } else {
                    0o644
                };
                zip.start_file(name.as_ref(), options.unix_permissions(permissions))
                    .map_err(|error| error.to_string())?;
                let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
                use std::io::Write;
                zip.write_all(&bytes).map_err(|error| error.to_string())?;
            }
            zip.finish().map_err(|error| error.to_string())?;
        }
        Mode::Linux => {
            // 旧版の tarfile "w:gz" と同じく、既存ファイルは作り直す。
            let file = std::fs::File::create(destination)
                .map_err(|error| format!("{}: {error}", destination.display()))?;
            let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::best());
            let mut builder = tar::Builder::new(encoder);
            for path in &files {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                builder
                    .append_path_with_name(path, name.as_ref())
                    .map_err(|error| error.to_string())?;
            }
            builder
                .into_inner()
                .map_err(|error| error.to_string())?
                .finish()
                .map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (destination, mode) = match parse_args(&args) {
        Ok(Some(parsed)) => parsed,
        Ok(None) => {
            println!("{USAGE}");
            return;
        }
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(2);
        }
    };
    if let Err(error) = build_with(&repo_root(), &destination, &mode, &RealFetch) {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeFetch;

    impl Fetch for FakeFetch {
        fn fetch(&self, name: &str) -> Result<Vec<u8>, String> {
            Ok(match name {
                "engine.h" => ENGINE_H.as_bytes().to_vec(),
                "engine.cpp" => ENGINE_CPP.as_bytes().to_vec(),
                _ => format!("fixture {name}\n").into_bytes(),
            })
        }
    }

    const ENGINE_H: &str = "\
#pragma once\n\
#include <cstddef>\n\
#include <cstdint>\n\
struct kkc_engine;\n\
extern \"C\" {\n\
kkc_engine* kkc_open(const char*, std::size_t, const char*, std::size_t);\n\
void kkc_close(kkc_engine*);\n\
void kkc_set_threads(kkc_engine*, int);\n\
int kkc_convert(kkc_engine*, const uint16_t*, int, const uint16_t*, int, int, int, uint16_t*, int);\n\
}\n";

    const ENGINE_CPP: &str = "\
#include \"engine.h\"\n\
struct kkc_engine { int value; };\n\
extern \"C\" {\n\
kkc_engine* kkc_open(const char*, std::size_t, const char*, std::size_t) { return new kkc_engine{1}; }\n\
void kkc_close(kkc_engine* engine) { delete engine; }\n\
void kkc_set_threads(kkc_engine*, int) {}\n\
int kkc_convert(kkc_engine*, const uint16_t*, int, const uint16_t*, int, int, int, uint16_t* output, int capacity) {\n\
    const uint16_t candidate[] = {0x5909, 0x63db, 0};\n\
    if (capacity < 3) return 0;\n\
    output[0] = candidate[0]; output[1] = candidate[1]; output[2] = 0;\n\
    return 1;\n\
}\n\
}\n";

    fn fixture_repo(root: &Path) -> PathBuf {
        let repo = root.join("repo");
        std::fs::create_dir_all(repo.join("rust")).unwrap();
        // 実物のヘルパーソースをそのまま使う。
        std::fs::write(
            repo.join("rust/shunti-helper.cpp"),
            include_str!("../../shunti-helper.cpp"),
        )
        .unwrap();
        std::fs::write(repo.join("LICENSE"), "fixture license").unwrap();
        repo
    }

    #[test]
    fn arguments_match_the_python_version() {
        let args: Vec<String> = ["out.zip", "--windows"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(
            parse_args(&args).unwrap(),
            Some((PathBuf::from("out.zip"), Mode::Windows))
        );
        let args: Vec<String> = ["out.zip", "--macos", "arm64"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(
            parse_args(&args).unwrap(),
            Some((PathBuf::from("out.zip"), Mode::Macos("arm64".into())))
        );
        let args: Vec<String> = ["out.tar.gz"].iter().map(|s| s.to_string()).collect();
        assert_eq!(
            parse_args(&args).unwrap(),
            Some((PathBuf::from("out.tar.gz"), Mode::Linux))
        );
        assert!(parse_args(&[]).is_err());
        assert!(upstream_url("engine.cpp").contains("/entry/src/main/cpp/engine.cpp"));
        assert!(upstream_url("LICENSE").ends_with(&format!("{COMMIT}/LICENSE")));
    }

    #[test]
    fn vcvars_environment_is_parsed() {
        let env = parse_vcvars_environment(
            "Path=C:\\VS\\bin;C:\\Windows\n=ExitCode=0\nINCLUDE=C:\\VS\\include\n",
        );
        assert_eq!(env["PATH"], "C:\\VS\\bin;C:\\Windows");
        assert_eq!(env["INCLUDE"], "C:\\VS\\include");
        assert!(!env.contains_key(""));
    }

    // Linux 配布の形を確かめる検査。g++ の実コンパイルまで行う。
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_package_has_compiled_helper_and_no_python_or_shared_library() {
        if Command::new("g++").arg("--version").output().is_err() {
            return; // g++ が無い環境ではコンパイル検査をしない。
        }
        let root = tempfile::tempdir().unwrap();
        let repo = fixture_repo(root.path());
        let destination = root
            .path()
            .join("dist/Meltype-flash-Shunti-Linux-x64.tar.gz");
        build_with(&repo, &destination, &Mode::Linux, &FakeFetch).unwrap();
        let extract = root.path().join("extract");
        std::fs::create_dir_all(&extract).unwrap();
        let archive = std::fs::File::open(&destination).unwrap();
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
        let mut names = Vec::new();
        for entry in tar.entries().unwrap() {
            let mut entry = entry.unwrap();
            names.push(entry.path().unwrap().to_string_lossy().into_owned());
            entry.unpack_in(&extract).unwrap();
        }
        assert!(names.contains(&"shunti-helper".to_owned()));
        assert!(names.contains(&"runtime-receipt.json".to_owned()));
        assert!(names.contains(&"UPSTREAM.txt".to_owned()));
        assert!(!names.contains(&"libshunti.so".to_owned()));
        // 受領記録のハッシュが実ファイルと合う。
        let receipt: serde_json::Value =
            serde_json::from_slice(&std::fs::read(extract.join("runtime-receipt.json")).unwrap())
                .unwrap();
        assert_eq!(receipt["commit"], COMMIT);
        let helper_bytes = std::fs::read(extract.join("shunti-helper")).unwrap();
        assert_eq!(receipt["files"]["shunti-helper"], sha256_hex(&helper_bytes));
        // 行プロトコル: READY の後に C<tab>文脈<tab>読み へ候補を返す。
        std::fs::write(extract.join("kkc_lex.bin"), b"lex").unwrap();
        std::fs::write(extract.join("kkc_model.bin"), b"model").unwrap();
        let mut child = Command::new(extract.join("shunti-helper"))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        {
            use std::io::Write;
            let stdin = child.stdin.as_mut().unwrap();
            stdin.write_all("C\t\tかな\n".as_bytes()).unwrap();
        }
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        let text = String::from_utf8(output.stdout).unwrap();
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("READY"));
        assert_eq!(lines.next(), Some("かな\u{1f}変換"));
    }
}
