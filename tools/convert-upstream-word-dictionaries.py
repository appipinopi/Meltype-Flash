#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 appipinopi
"""本家 Meltype の語の辞書を Meltype-FLASH の分野の辞書の形式へ変換する。

使い方:
  python3 tools/convert-upstream-word-dictionaries.py <本家の dictionaries ディレクトリー> \
      [--output dictionaries] [--source-revision <本家のコミット>]

本家の dictionaries/words/*.txt (形式: 表記<Tab>CLASS 品詞<Tab>SPELLING 綴り<Tab>READING 読み …)
を、dictionaries/domain-*.txt (形式: 読み<Tab>表記<Tab>表記 …) へ変換する。
domain- で始まらない名前には domain- を付ける (general.txt → domain-general.txt)。
あわせて、形式がそのまま使える tables の辞書 (chemical-*.txt・stock-codes.txt・
keigo-words.txt・katakana-spellings.txt) をそのまま写す。

修飾子の扱い:
- RARE でない読みは、読みの先頭に + を付ける。Core はふだんの候補として出す
  (かな・漢字を含む表記はひらがな・カタカナより前、英字・記号だけの表記は従来どおり後ろ)。
- RARE の読みと MISSPELLED の読みは + を付けない。Core はひらがな・カタカナの後ろに出す
  (MISSPELLED は最初の候補にしないため。SHORTENED は RARE かどうかだけで決める)。
- CLASS (品詞) と SPELLING (綴り) は落とす。SPELLING は表記の小文字化とほぼ同じで、
  活用は変換エンジンに任せる。
- READING の無い行 (SPELLING だけの行を含む) は、かなの読みで引けないので写さず、件数を報告する。
  現在の本家には無い。
- 知らない欄・修飾子があったら、黙って落とさずエラーにする (本家の形式が変わったら見直すため)。

読みの並びは本家で最初に現れた順、同じ読みの表記の並びは本家の行の順を保つ。
"""
import argparse
import sys
from pathlib import Path

# そのまま写す tables の辞書 (Flash の dictionaries/ に同じ名前で置く)。
TABLES = [
    "chemical-compounds.txt",
    "chemical-elements.txt",
    "katakana-spellings.txt",
    "keigo-words.txt",
    "stock-codes.txt",
]
MODIFIERS = {"RARE", "SHORTENED", "MISSPELLED"}


def convert_words(text, source_name, revision):
    """語の辞書 1 ファイルを分野の辞書の本文へ変換し、(本文, 統計) を返す。"""
    header = []
    rows = {}  # (common, reading) -> [surface, ...]。挿入順が読みの並び
    stats = {"rows": 0, "common": 0, "rare": 0, "skipped": 0}
    in_header = True
    for line_no, raw in enumerate(text.splitlines(), 1):
        line = raw.rstrip("\r")
        if not line.strip():
            continue
        if line.startswith("#"):
            # 先頭のコメントだけを出典・ライセンスとして残す。形式と作り直しの行は
            # Flash 側の形式と食い違うので落とす。
            if in_header and not line.startswith(("# 形式:", "# 作り直し:")):
                header.append(line)
            continue
        in_header = False
        fields = line.split("\t")
        surface = fields[0]
        readings = []
        for field in fields[1:]:
            parts = field.split(" ")
            kind = parts[0]
            if kind == "CLASS" or kind == "SPELLING":
                continue
            if kind != "READING" or len(parts) < 2 or not parts[1]:
                raise ValueError(f"{source_name}:{line_no}: 知らない欄「{field}」")
            modifiers = set(parts[2:])
            unknown = modifiers - MODIFIERS
            if unknown:
                raise ValueError(f"{source_name}:{line_no}: 知らない修飾子 {sorted(unknown)}")
            readings.append((parts[1], modifiers))
        stats["rows"] += 1
        if not readings:
            stats["skipped"] += 1
            continue
        for reading, modifiers in readings:
            # MISSPELLED は最初の候補にしないので、RARE と同じ後ろの並びにする。
            common = "RARE" not in modifiers and "MISSPELLED" not in modifiers
            stats["common" if common else "rare"] += 1
            surfaces = rows.setdefault((common, reading), [])
            if surface not in surfaces:
                surfaces.append(surface)
    lines = list(header)
    source = f"dictionaries/words/{source_name}"
    if revision:
        source += f" ({revision})"
    lines.append(f"# 本家 Meltype の {source} を tools/convert-upstream-word-dictionaries.py で変換した。")
    lines.append("# 形式: 読み<Tab>表記<Tab>表記 …。読みの先頭が + の行は RARE でない読みで、ふだんの候補として出る。")
    lines.append("# + の無い行は RARE の読み (MISSPELLED も含む) で、ひらがな・カタカナの後ろに出る。")
    for (common, reading), surfaces in rows.items():
        prefix = "+" if common else ""
        lines.append(prefix + reading + "\t" + "\t".join(surfaces))
    return "\n".join(lines) + "\n", stats


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("upstream", type=Path, help="本家の dictionaries ディレクトリー (words/ と tables/ がある)")
    parser.add_argument("--output", type=Path, default=Path("dictionaries"), help="書き出し先 (既定: dictionaries)")
    parser.add_argument("--source-revision", default="", help="本家のコミット (変換したファイルの冒頭に書く)")
    args = parser.parse_args()

    words_dir = args.upstream / "words"
    if not words_dir.is_dir():
        parser.error(f"{words_dir} が無い。本家の dictionaries ディレクトリーを指定してください")
    args.output.mkdir(parents=True, exist_ok=True)

    total = {"rows": 0, "common": 0, "rare": 0, "skipped": 0}
    for path in sorted(words_dir.glob("*.txt")):
        name = path.name if path.name.startswith("domain-") else f"domain-{path.name}"
        try:
            text, stats = convert_words(path.read_text(encoding="utf-8"), path.name, args.source_revision)
        except ValueError as error:
            print(error, file=sys.stderr)
            return 1
        (args.output / name).write_text(text, encoding="utf-8", newline="\n")
        for key in total:
            total[key] += stats[key]
        print(f"{name}: 本家 {stats['rows']} 行、読み {stats['common'] + stats['rare']} 件"
              f" (+ {stats['common']} 件、無印 {stats['rare']} 件)、写さなかった行 {stats['skipped']} 件")

    for name in TABLES:
        source = args.upstream / "tables" / name
        if not source.is_file():
            print(f"{source} が無いので写さない", file=sys.stderr)
            continue
        text = source.read_text(encoding="utf-8").replace("\r\n", "\n")
        (args.output / name).write_text(text, encoding="utf-8", newline="\n")
        print(f"{name}: tables からそのまま写した ({len(text.splitlines())} 行)")

    print(f"合計: 本家 {total['rows']} 行、読み {total['common'] + total['rare']} 件"
          f" (+ {total['common']} 件、無印 {total['rare']} 件)、写さなかった行 {total['skipped']} 件")
    return 0


if __name__ == "__main__":
    sys.exit(main())
