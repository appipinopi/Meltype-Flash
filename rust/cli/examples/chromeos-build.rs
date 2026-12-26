// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 appipinopi
//! Build the shared Rust engine and a load-unpacked ChromeOS extension ZIP.
//!
//! 使い方: cargo run --locked -p meltype-cli --example chromeos-build --
//!   [--refresh-dictionary] [--wasm-bindgen <実行ファイル>] [--out <出力先>]

use flate2::Compression;
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode};

const VERSION: &str = "0.2.129";
const FILES: &[&str] = &[
    "manifest.json",
    "background.mjs",
    "controller.mjs",
    "keys.mjs",
    "site-profiles.mjs",
    "options.html",
    "options.mjs",
    "options.css",
    "analytics.mjs",
    "shunti.mjs",
    "update.mjs",
    "ai-offscreen.html",
    "ai-offscreen.mjs",
    "ai-worker.mjs",
];

fn repo_root() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    root.canonicalize().unwrap_or(root)
}

fn sha256_hex(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let bytes = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = u32::from_be_bytes([0, bytes[0], bytes[1], bytes[2]]);
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn run(root: &Path, program: &str, args: &[String]) -> Result<(), String> {
    let status = Command::new(program)
        .args(args)
        .current_dir(root)
        .status()
        .map_err(|e| format!("{program}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} が失敗しました ({status})"))
    }
}

fn capture(root: &Path, program: &str, args: &[&str]) -> Result<String, String> {
    let output = Command::new(program)
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        Err(format!(
            "{program} が失敗しました ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| s.to_string()).collect()
}

/// 固定版Mozcの語彙・接続コストを、WASMが直接参照できる形式にする。
fn build_kanji_dictionary(root: &Path) -> Result<(), String> {
    let commit = fs::read_to_string(root.join("native/mozc/MOZC_COMMIT"))
        .map_err(|e| e.to_string())?
        .trim()
        .to_string();
    let cache = root.join("tools/data/chromeos-mozc").join(&commit);
    fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
    let mut hashes: Vec<(String, String)> = Vec::new();
    let source =
        |name: &str, path: &str, hashes: &mut Vec<(String, String)>| -> Result<String, String> {
            let target = cache.join(name);
            if !target.exists() {
                // Python版 urllib.request.urlopen(timeout=120) の代わりに curl を使う。
                let temporary = target.with_extension("download");
                let url =
                    format!("https://raw.githubusercontent.com/google/mozc/{commit}/{path}{name}");
                let status = Command::new("curl")
                    .args(["-fsSL", "--max-time", "120", "-o"])
                    .arg(&temporary)
                    .arg(&url)
                    .status()
                    .map_err(|e| format!("curl: {e}"))?;
                if !status.success() {
                    return Err(format!("curl が失敗しました ({status}): {url}"));
                }
                fs::rename(&temporary, &target).map_err(|e| e.to_string())?;
            }
            let data = fs::read(&target).map_err(|e| e.to_string())?;
            hashes.push((name.to_string(), sha256_hex(&data)));
            String::from_utf8(data).map_err(|e| e.to_string())
        };

    let connection = source(
        "connection_single_column.txt",
        "src/data/dictionary_oss/",
        &mut hashes,
    )?;
    let mut lines = connection.lines();
    let dimension: usize = lines
        .next()
        .ok_or("Mozc接続コストの形式が不正です")?
        .trim()
        .parse()
        .map_err(|_| "Mozc接続コストの形式が不正です".to_string())?;
    let matrix: Vec<u16> = lines
        .map(|line| line.trim().parse::<u16>())
        .collect::<Result<_, _>>()
        .map_err(|_| "Mozc接続コストの形式が不正です".to_string())?;
    if matrix.len() != dimension * dimension || dimension > 8192 {
        return Err("Mozc接続コストの形式が不正です".to_string());
    }
    type Entry = (Vec<u8>, Vec<u8>, u16, u16, i32);
    let mut entries: Vec<Entry> = Vec::new();
    for index in 0..10 {
        let text = source(
            &format!("dictionary{index:02}.txt"),
            "src/data/dictionary_oss/",
            &mut hashes,
        )?;
        for line in text.lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            if fields.len() < 5 {
                return Err("Mozc語彙の形式が不正です".to_string());
            }
            let (reading, left, right, cost, word) =
                (fields[0], fields[1], fields[2], fields[3], fields[4]);
            let left: i64 = left
                .parse()
                .map_err(|_| "Mozc語彙の形式が不正です".to_string())?;
            let right: i64 = right
                .parse()
                .map_err(|_| "Mozc語彙の形式が不正です".to_string())?;
            let cost: i32 = cost
                .parse()
                .map_err(|_| "Mozc語彙の形式が不正です".to_string())?;
            if reading.is_empty()
                || word.is_empty()
                || !(0 <= left && left < dimension as i64)
                || !(0 <= right && right < dimension as i64)
            {
                return Err("Mozc語彙の値が不正です".to_string());
            }
            entries.push((
                reading.as_bytes().to_vec(),
                word.as_bytes().to_vec(),
                left as u16,
                right as u16,
                cost,
            ));
        }
    }
    entries.sort();
    let mut pool: Vec<u8> = Vec::new();
    let mut offsets: HashMap<Vec<u8>, u32> = HashMap::new();
    let intern = |value: &[u8], pool: &mut Vec<u8>, offsets: &mut HashMap<Vec<u8>, u32>| -> u32 {
        if let Some(offset) = offsets.get(value) {
            return *offset;
        }
        let offset = pool.len() as u32;
        pool.extend(value);
        offsets.insert(value.to_vec(), offset);
        offset
    };
    let mut records: Vec<u8> = Vec::new();
    for (reading, word, left, right, cost) in &entries {
        let reading_offset = intern(reading, &mut pool, &mut offsets);
        let word_offset = intern(word, &mut pool, &mut offsets);
        for value in [
            reading_offset,
            reading.len() as u32,
            word_offset,
            word.len() as u32,
        ] {
            records.extend(value.to_le_bytes());
        }
        records.extend(left.to_le_bytes());
        records.extend(right.to_le_bytes());
        records.extend(cost.to_le_bytes());
    }
    let pkg = root.join("chromeos/pkg");
    fs::create_dir_all(&pkg).map_err(|e| e.to_string())?;
    let mut kanji = b"MTKKC001".to_vec();
    let max_reading = entries.iter().map(|e| e.0.len()).max().unwrap_or(0);
    for value in [dimension as u32, entries.len() as u32, max_reading as u32] {
        kanji.extend(value.to_le_bytes());
    }
    for value in &matrix {
        kanji.extend(value.to_le_bytes());
    }
    kanji.extend(&records);
    kanji.extend(&pool);
    fs::write(pkg.join("kanji.bin"), &kanji).map_err(|e| e.to_string())?;
    let license_text = source("LICENSE", "", &mut hashes)?;
    // Python版 json.dumps(hashes, indent=2): 取得順のまま字下げ2で書く。
    let mut hashes_json = String::from("{\n");
    for (index, (name, digest)) in hashes.iter().enumerate() {
        let comma = if index + 1 == hashes.len() { "" } else { "," };
        hashes_json.push_str(&format!("  \"{name}\": \"{digest}\"{comma}\n"));
    }
    hashes_json.push('}');
    fs::write(
        pkg.join("MOZC-DICTIONARY-NOTICES.txt"),
        format!(
            "Mozc dictionary data: https://github.com/google/mozc/tree/{commit}/src/data/dictionary_oss\n\
             Meltypeで語彙と接続コストを別形式へ変換。Mozc本体の変換エンジンとは異なります。\n\n\
             {license_text}\n\nSource SHA256:\n{hashes_json}\n"
        ),
    )
    .map_err(|e| e.to_string())?;
    println!(
        "{{\"kanji_entries\": {}, \"dictionary_bytes\": {}}}",
        entries.len(),
        kanji.len()
    );
    Ok(())
}

fn extract_dictionary(root: &Path) -> Result<(), String> {
    let packed = root.join("native/mozc/portable");
    let pkg = root.join("chromeos/pkg");
    fs::create_dir_all(&pkg).map_err(|e| e.to_string())?;
    let mut decoder = flate2::read::GzDecoder::new(
        fs::File::open(packed.join("kanji.bin.gz")).map_err(|e| e.to_string())?,
    );
    let mut data = Vec::new();
    decoder.read_to_end(&mut data).map_err(|e| e.to_string())?;
    fs::write(pkg.join("kanji.bin"), data).map_err(|e| e.to_string())?;
    fs::copy(
        packed.join("NOTICES.txt"),
        pkg.join("MOZC-DICTIONARY-NOTICES.txt"),
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn copy_tree(source: &Path, target: &Path) -> Result<(), String> {
    fs::create_dir_all(target).map_err(|e| e.to_string())?;
    for entry in fs::read_dir(source).map_err(|e| e.to_string())?.flatten() {
        let (from, to) = (entry.path(), target.join(entry.file_name()));
        if from.is_dir() {
            copy_tree(&from, &to)?;
        } else {
            fs::copy(&from, &to).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn collect_files(dir: &Path, found: &mut Vec<PathBuf>) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_files(&path, found);
            } else if path.is_file() {
                found.push(path);
            }
        }
    }
}

fn package_extension(root: &Path, out: &Path) -> Result<(), String> {
    fs::create_dir_all(out).map_err(|e| e.to_string())?;
    for name in FILES.iter().chain(["README.md"].iter()) {
        fs::copy(root.join("chromeos").join(name), out.join(name)).map_err(|e| e.to_string())?;
    }
    for name in ["LICENSE", "THIRD-PARTY-NOTICES.md"] {
        fs::copy(root.join(name), out.join(name)).map_err(|e| e.to_string())?;
    }
    copy_tree(&root.join("chromeos/ai"), &out.join("ai"))?;
    fs::create_dir_all(out.join("pkg")).map_err(|e| e.to_string())?;
    for name in [
        "meltype_browser.js",
        "meltype_browser_bg.wasm",
        "kanji.bin",
        "MOZC-DICTIONARY-NOTICES.txt",
    ] {
        fs::copy(
            root.join("chromeos/pkg").join(name),
            out.join("pkg").join(name),
        )
        .map_err(|e| e.to_string())?;
    }
    // Include the license texts from the actual resolved engine/build dependency
    // graph, rather than assuming desktop package notices cover new WASM crates.
    let tree = capture(
        root,
        "cargo",
        &[
            "tree",
            "--locked",
            "-p",
            "meltype-browser",
            "--target",
            "wasm32-unknown-unknown",
            "--edges",
            "normal,build",
            "--prefix",
            "none",
            "--format",
            "{p}",
        ],
    )?;
    let mut dependencies: HashSet<(String, String)> = HashSet::new();
    for line in tree.lines() {
        // Python版 re.match(r"^([\w-]+) v(\S+)", line) 相当。
        if let Some((name, rest)) = line.split_once(" v") {
            if !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
            {
                if let Some(version) = rest.split_whitespace().next() {
                    dependencies.insert((name.to_string(), version.to_string()));
                }
            }
        }
    }
    let graph_text = capture(
        root,
        "cargo",
        &[
            "metadata",
            "--locked",
            "--format-version",
            "1",
            "--filter-platform",
            "wasm32-unknown-unknown",
        ],
    )?;
    let graph: serde_json::Value = serde_json::from_str(&graph_text).map_err(|e| e.to_string())?;
    let mut packages: Vec<&serde_json::Value> = graph["packages"]
        .as_array()
        .map(|v| v.iter().collect())
        .unwrap_or_default();
    packages.sort_by(|a, b| {
        (
            a["name"].as_str().unwrap_or(""),
            a["version"].as_str().unwrap_or(""),
        )
            .cmp(&(
                b["name"].as_str().unwrap_or(""),
                b["version"].as_str().unwrap_or(""),
            ))
    });
    let mut notices = String::from("Meltype ChromeOS Rust/WASM dependency license texts\n");
    for package in packages {
        let name = package["name"].as_str().unwrap_or("");
        let version = package["version"].as_str().unwrap_or("");
        if !dependencies.contains(&(name.to_string(), version.to_string())) {
            continue;
        }
        let license = match &package["license"] {
            serde_json::Value::String(text) => text.clone(),
            serde_json::Value::Null => "None".to_string(),
            other => other.to_string(),
        };
        notices.push_str(&format!("\n=== {name} {version} ({license}) ===\n"));
        let folder = Path::new(package["manifest_path"].as_str().unwrap_or(""))
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        let mut license_files: BTreeSet<PathBuf> = BTreeSet::new();
        if let Ok(entries) = fs::read_dir(&folder) {
            for entry in entries.flatten() {
                let path = entry.path();
                let upper = entry.file_name().to_string_lossy().to_uppercase();
                if path.is_file()
                    && ["LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "NOTICE"]
                        .iter()
                        .any(|prefix| upper.starts_with(prefix))
                {
                    license_files.insert(path);
                }
            }
        }
        if let Some(license_file) = package["license_file"].as_str() {
            license_files.insert(folder.join(license_file));
        }
        if license_files.is_empty() && name.starts_with("meltype-") {
            license_files.insert(root.join("LICENSE"));
        }
        if license_files.is_empty() {
            return Err(format!("No license text found for {name}"));
        }
        for path in &license_files {
            let text =
                String::from_utf8_lossy(&fs::read(path).map_err(|e| e.to_string())?).to_string();
            notices.push_str(&format!(
                "\n--- {} ---\n{text}\n",
                path.file_name().unwrap_or_default().to_string_lossy()
            ));
        }
    }
    fs::write(out.join("RUST-DEPENDENCY-NOTICES.txt"), notices).map_err(|e| e.to_string())?;
    let mut packaged: Vec<PathBuf> = FILES.iter().map(|name| out.join(name)).collect();
    packaged.push(out.join("README.md"));
    packaged.push(out.join("LICENSE"));
    packaged.push(out.join("THIRD-PARTY-NOTICES.md"));
    packaged.push(out.join("pkg/meltype_browser.js"));
    packaged.push(out.join("pkg/meltype_browser_bg.wasm"));
    packaged.push(out.join("pkg/kanji.bin"));
    packaged.push(out.join("pkg/MOZC-DICTIONARY-NOTICES.txt"));
    packaged.push(out.join("RUST-DEPENDENCY-NOTICES.txt"));
    let mut ai_files = Vec::new();
    collect_files(&out.join("ai"), &mut ai_files);
    ai_files.sort();
    packaged.extend(ai_files);
    // Python版 dict の挿入順のまま SHA256SUMS.json へ書く。
    let mut checksums: Vec<(String, String)> = Vec::new();
    for path in &packaged {
        let relative = path
            .strip_prefix(out)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        checksums.push((
            relative,
            sha256_hex(&fs::read(path).map_err(|e| e.to_string())?),
        ));
    }
    let mut sums_json = String::from("{\n");
    for (index, (name, digest)) in checksums.iter().enumerate() {
        let comma = if index + 1 == checksums.len() {
            ""
        } else {
            ","
        };
        sums_json.push_str(&format!("  \"{name}\": \"{digest}\"{comma}\n"));
    }
    sums_json.push_str("}\n");
    fs::write(out.join("SHA256SUMS.json"), sums_json).map_err(|e| e.to_string())?;
    let zip_path = out.with_extension("zip");
    let mut writer = zip::ZipWriter::new(fs::File::create(&zip_path).map_err(|e| e.to_string())?);
    for path in packaged.iter().chain([out.join("SHA256SUMS.json")].iter()) {
        let relative = path
            .strip_prefix(out)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        // Python版 ZipFile.write と同じく実行権限を含むunix権限を保持する。
        let options =
            zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        #[cfg(unix)]
        let options = {
            use std::os::unix::fs::PermissionsExt;
            match fs::metadata(path) {
                Ok(metadata) => options.unix_permissions(metadata.permissions().mode()),
                Err(_) => options,
            }
        };
        writer
            .start_file(relative, options)
            .map_err(|e| e.to_string())?;
        writer
            .write_all(&fs::read(path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    }
    writer.finish().map_err(|e| e.to_string())?;
    println!(
        "{{\"directory\": \"{}\", \"zip\": \"{}\", \"files\": {}}}",
        out.to_string_lossy(),
        zip_path.to_string_lossy(),
        checksums.len()
    );
    Ok(())
}

fn absolute(path: &Path) -> PathBuf {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    let mut normalized = PathBuf::new();
    for component in joined.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

fn which(program: &str) -> Option<PathBuf> {
    if program.contains('/') {
        return None;
    }
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join(program))
            .find(|candidate| candidate.is_file())
    })
}

fn main() -> ExitCode {
    let root = repo_root();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut refresh = false;
    let mut wasm_bindgen = "wasm-bindgen".to_string();
    let mut out = root.join("dist/chromeos-preview");
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--refresh-dictionary" => refresh = true,
            "--wasm-bindgen" => match iter.next() {
                Some(value) => wasm_bindgen = value.clone(),
                None => {
                    eprintln!("--wasm-bindgen には値が必要です");
                    return ExitCode::from(2);
                }
            },
            "--out" => match iter.next() {
                Some(value) => out = PathBuf::from(value),
                None => {
                    eprintln!("--out には値が必要です");
                    return ExitCode::from(2);
                }
            },
            "--help" | "-h" => {
                println!(
                    "Build the shared Rust engine and a load-unpacked ChromeOS extension ZIP."
                );
                println!("  --refresh-dictionary  regenerate the bundled offline dictionary from the pinned Mozc sources");
                println!("  --wasm-bindgen <実行ファイル>  (既定: wasm-bindgen)");
                println!("  --out <出力先>  (既定: dist/chromeos-preview)");
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("不明な引数です: {other}");
                return ExitCode::from(2);
            }
        }
    }
    match build(&root, refresh, &wasm_bindgen, &out) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            // Python版 argparse の parser.error は終了コード2。
            if error.starts_with("wasm-bindgen ") && error.contains("is required")
                || error.starts_with("output ")
            {
                ExitCode::from(2)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

fn build(root: &Path, refresh: bool, wasm_bindgen: &str, out_arg: &Path) -> Result<(), String> {
    if refresh {
        build_kanji_dictionary(root)?;
        let packed = root.join("native/mozc/portable");
        let kanji = fs::read(root.join("chromeos/pkg/kanji.bin")).map_err(|e| e.to_string())?;
        // Python版 GzipFile(filename="", compresslevel=6, mtime=0) 相当。
        let mut encoder = flate2::GzBuilder::new()
            .mtime(0)
            .write(Vec::new(), Compression::new(6));
        encoder.write_all(&kanji).map_err(|e| e.to_string())?;
        let compressed = encoder.finish().map_err(|e| e.to_string())?;
        fs::write(packed.join("kanji.bin.gz"), compressed).map_err(|e| e.to_string())?;
        let digest = Sha256::digest(&kanji);
        fs::write(
            packed.join("integrity.txt"),
            format!("sha256-{}\n", base64_encode(&digest)),
        )
        .map_err(|e| e.to_string())?;
        fs::copy(
            root.join("chromeos/pkg/MOZC-DICTIONARY-NOTICES.txt"),
            packed.join("NOTICES.txt"),
        )
        .map_err(|e| e.to_string())?;
        return Ok(());
    }
    let tool = which(wasm_bindgen).unwrap_or_else(|| absolute(Path::new(wasm_bindgen)));
    let version = capture(root, &tool.to_string_lossy(), &["--version"])?
        .trim()
        .to_string();
    if version != format!("wasm-bindgen {VERSION}") {
        return Err(format!(
            "wasm-bindgen {VERSION} is required; found {version}"
        ));
    }
    let out = absolute(out_arg);
    if out == root
        || root.starts_with(&out)
        || out
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink())
    {
        return Err("output must be a dedicated generated directory".to_string());
    }
    let mut allowed: HashSet<&str> = FILES.iter().copied().collect();
    allowed.extend([
        "ai",
        "pkg",
        "LICENSE",
        "THIRD-PARTY-NOTICES.md",
        "RUST-DEPENDENCY-NOTICES.txt",
        "README.md",
        "SHA256SUMS.json",
    ]);
    if out.exists() {
        let unrelated = fs::read_dir(&out)
            .map_err(|e| e.to_string())?
            .flatten()
            .any(|entry| !allowed.contains(entry.file_name().to_string_lossy().as_ref()));
        if unrelated {
            return Err("output contains unrelated files; choose an empty directory".to_string());
        }
    }
    run(
        root,
        "cargo",
        &strings(&[
            "build",
            "--release",
            "--locked",
            "--target",
            "wasm32-unknown-unknown",
            "-p",
            "meltype-browser",
        ]),
    )?;
    let metadata_text = capture(
        root,
        "cargo",
        &["metadata", "--no-deps", "--format-version", "1"],
    )?;
    let metadata: serde_json::Value =
        serde_json::from_str(&metadata_text).map_err(|e| e.to_string())?;
    let wasm = Path::new(metadata["target_directory"].as_str().unwrap_or(""))
        .join("wasm32-unknown-unknown/release/meltype_browser.wasm");
    run(
        root,
        &tool.to_string_lossy(),
        &[
            wasm.to_string_lossy().to_string(),
            "--target".to_string(),
            "web".to_string(),
            "--out-dir".to_string(),
            root.join("chromeos/pkg").to_string_lossy().to_string(),
        ],
    )?;
    extract_dictionary(root)?;
    // 旧 chromeos/build-shunti.py の代わりに同じexample群を呼ぶ。
    run(
        root,
        "cargo",
        &[
            "run".to_string(),
            "--locked".to_string(),
            "-p".to_string(),
            "meltype-cli".to_string(),
            "--example".to_string(),
            "chromeos-build-shunti".to_string(),
            "--".to_string(),
            root.join("chromeos/ai").to_string_lossy().to_string(),
        ],
    )?;
    let mut tests: Vec<PathBuf> = fs::read_dir(root.join("chromeos/tests"))
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.to_string_lossy().ends_with(".test.mjs"))
        .collect();
    tests.sort();
    let mut node_args = vec!["--test".to_string()];
    node_args.extend(tests.iter().map(|path| path.to_string_lossy().to_string()));
    run(root, "node", &node_args)?;
    package_extension(root, &out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_python() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(&[0xff, 0xee, 0xdd]), "/+7d");
    }

    #[test]
    fn absolute_normalizes_parent() {
        // "/a/..." はWindowsではドライブ無しのルート相対パスで絶対パスにならないため、
        // 相対パスで確かめる。期待値は現在のフォルダー基準で組み立てる。
        assert_eq!(
            absolute(Path::new("a/b/../c")),
            std::env::current_dir().unwrap().join("a").join("c")
        );
    }

    #[test]
    fn extract_dictionary_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let packed = dir.path().join("native/mozc/portable");
        fs::create_dir_all(&packed).unwrap();
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(b"kanji-fixture").unwrap();
        fs::write(packed.join("kanji.bin.gz"), encoder.finish().unwrap()).unwrap();
        fs::write(packed.join("NOTICES.txt"), "notices").unwrap();
        extract_dictionary(dir.path()).unwrap();
        assert_eq!(
            fs::read(dir.path().join("chromeos/pkg/kanji.bin")).unwrap(),
            b"kanji-fixture"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("chromeos/pkg/MOZC-DICTIONARY-NOTICES.txt"))
                .unwrap(),
            "notices"
        );
    }

    #[test]
    fn files_list_is_stable() {
        assert_eq!(FILES.len(), 14);
    }
}
