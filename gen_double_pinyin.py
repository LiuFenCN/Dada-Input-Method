#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""
Generate static double-pinyin code->syllable tables for the Rust decoder.

For each scheme we parse its Rime `speller/algebra` from the schema YAML and
*simulate* it forward over the dictionary's syllable inventory, producing the
2-key code for every pinyin syllable. The reverse map (code -> [syllables]) is
then baked into `src/decoder/double_pinyin_data.rs` as static data.

This is faithful to Rime: the same algebra Rime uses to normalize input is used
here, so the decoder accepts exactly the spellings Rime would accept.

Schemes: flypy, natural, abc, mspy, sogou, ziguang, ls17
"""
import re
import os

ROOT = r"F:\work\vswin\dadashurufa"
DECODER_DIR = os.path.join(ROOT, "dadaime", "dadaime-sdk", "src", "main", "assets", "decoder")
CN_DICTS = os.path.join(ROOT, "dadaime", "dadaime-sdk", "src", "main", "assets", "rime", "cn_dicts")
ASSETS_RIME = os.path.join(ROOT, "dadaime", "dadaime-sdk", "src", "main", "assets", "rime")
RIME_ICE = os.path.join(ROOT, "rime-ice")

SCHEMES = {
    "flypy":   [os.path.join(ASSETS_RIME, "double_pinyin_flypy.schema.yaml"),
                os.path.join(RIME_ICE, "double_pinyin_flypy.schema.yaml")],
    "natural": [os.path.join(RIME_ICE, "double_pinyin.schema.yaml"),
                os.path.join(ASSETS_RIME, "double_pinyin_natural.schema.yaml")],
    "abc":     [os.path.join(ASSETS_RIME, "double_pinyin_abc.schema.yaml"),
                os.path.join(RIME_ICE, "double_pinyin_abc.schema.yaml")],
    "mspy":    [os.path.join(RIME_ICE, "double_pinyin_mspy.schema.yaml"),
                os.path.join(ASSETS_RIME, "double_pinyin_mspy.schema.yaml")],
    "sogou":   [os.path.join(RIME_ICE, "double_pinyin_sogou.schema.yaml"),
                os.path.join(ASSETS_RIME, "double_pinyin_sogou.schema.yaml")],
    "ziguang": [os.path.join(RIME_ICE, "double_pinyin_ziguang.schema.yaml"),
                os.path.join(ASSETS_RIME, "double_pinyin_ziguang.schema.yaml")],
    "ls17":    [os.path.join(ASSETS_RIME, "double_pinyin_ls17.schema.yaml")],
}

# enumeration order -> Rust enum order (must match decoder_jni.rs)
ENUM_ORDER = ["flypy", "natural", "abc", "mspy", "sogou", "ziguang", "ls17"]


def load_syllables():
    """Parse the dictionary for its syllable inventory + per-syllable frequency.
    Using the dict directly guarantees the produced syllable strings match
    exactly what `decode_pinyin` expects (ü representation, etc.)."""
    syll_w = {}
    dict_dirs = []
    for d in (DECODER_DIR, CN_DICTS):
        if os.path.isdir(d):
            dict_dirs.append(d)
    for d in dict_dirs:
        for fname in ("8105.dict.yaml", "base.dict.yaml"):
            p = os.path.join(d, fname)
            if not os.path.exists(p):
                continue
            with open(p, encoding="utf-8") as f:
                for line in f:
                    s = line.strip()
                    if not s or s.startswith("#") or s.startswith("---") or s.startswith("..."):
                        continue
                    if "\t" not in s:
                        continue
                    parts = s.split("\t")
                    if len(parts) < 2:
                        continue
                    pinyin = parts[1].strip()
                    # single-syllable, tone-less, ascii (v used for ü after l/n)
                    if " " in pinyin or "'" in pinyin:
                        continue
                    if not re.fullmatch(r"[a-z]+", pinyin):
                        continue
                    w = 1
                    if len(parts) >= 3:
                        try:
                            w = int(parts[2].strip())
                        except ValueError:
                            w = 1
                    if pinyin not in syll_w or w > syll_w[pinyin]:
                        syll_w[pinyin] = w
    return syll_w


def find_schema_file(scheme):
    for cand in SCHEMES[scheme]:
        if os.path.exists(cand):
            with open(cand, encoding="utf-8") as f:
                if "algebra:" in f.read():
                    return cand
    for cand in SCHEMES[scheme]:
        if os.path.exists(cand):
            return cand
    raise FileNotFoundError("no schema file for %s" % scheme)


def parse_algebra(path):
    with open(path, encoding="utf-8") as f:
        lines = f.readlines()
    ops = []
    in_algebra = False
    base_indent = None
    for line in lines:
        if re.search(r"^\s*algebra:\s*$", line):
            in_algebra = True
            base_indent = len(line) - len(line.lstrip())
            continue
        if not in_algebra:
            continue
        left = line.lstrip()
        indent = len(line) - len(left)
        # strip trailing comments (Rime algebra patterns never contain '#')
        if "#" in left:
            left = left.split("#", 1)[0].rstrip()
        if left == "":
            continue
        if indent <= base_indent:
            break  # exited the algebra list (next sibling key)
        m = re.match(r"^-\s*(erase|derive|xform|xlit|substitute)/(.*)$", left)
        if not m:
            if not left.startswith("-"):
                break
            continue
        op = m.group(1)
        rest = m.group(2)
        mm = re.match(r"^([^/]*)/([^/]*)/?$", rest)
        if not mm:
            continue
        a, b = mm.group(1), mm.group(2)
        if op == "xlit":
            ops.append(("xlit", a, b))
        else:
            ops.append((op, a, b))
    return ops


def fix_repl(b):
    # Rime uses $1 backreferences; Python re uses \1
    return re.sub(r"\$(\d)", r"\\\1", b)


def apply_ops(s, ops):
    candidates = [s]
    for op, a, b in ops:
        new = []
        for c in candidates:
            if op == "erase":
                if re.search(a, c):
                    continue
                new.append(c)
            elif op == "derive":
                new.append(c)
                if re.search(a, c):
                    new.append(re.sub(a, fix_repl(b), c))
            elif op in ("xform", "substitute"):
                new.append(re.sub(a, fix_repl(b), c))
            elif op == "xlit":
                table = {}
                for i, ch in enumerate(a):
                    if i < len(b):
                        table[ch] = b[i]
                out = "".join(table.get(ch, ch) for ch in c)
                new.append(out)
        candidates = new
    return set(candidates)


def codes_for(syll, ops):
    out = set()
    for r in apply_ops(syll, ops):
        if len(r) == 2 and re.fullmatch(r"[a-z;]+", r):
            out.add(r)
    return out


def load_ls17(syll_w):
    """ls17 (乱序17) is NOT a Rime algebra scheme. Its authoritative mapping is the
    `lx17PinyinMap` in LX17PinYinUtils.kt: a 2-letter UPPERCASE code -> pinyin syllables.
    We reverse it directly. The decoder receives lowercase input (DecoderEngine.onDoublePinyin
    lowercases), so we store codes lowercased. Only 2-letter codes are real syllable codes
    (1-letter entries are auxiliary prefix fragments); keep only dict-known syllables."""
    path = os.path.join(ROOT, "dadaime", "dadaime-sdk", "src", "main", "java",
                        "com", "dadashurufa", "ime", "engine", "util", "LX17PinYinUtils.kt")
    code_to_syll = {}
    with open(path, encoding="utf-8") as f:
        for line in f:
            m = re.search(r'lx17PinyinMap\.put\("([A-Za-z]{2})",\s*"([^"]*)"\)', line)
            if not m:
                continue
            code = m.group(1).lower()
            sylls = [x.strip() for x in m.group(2).split(",") if x.strip()]
            for s in sylls:
                if s in syll_w and s not in code_to_syll.get(code, []):
                    code_to_syll.setdefault(code, []).append(s)
    return code_to_syll


def main():
    syll_w = load_syllables()
    print("syllable inventory size: %d" % len(syll_w))

    scheme_tables = {}
    for scheme in ENUM_ORDER:
        if scheme == "ls17":
            code_to_syll = load_ls17(syll_w)
            ops = None
        else:
            path = find_schema_file(scheme)
            ops = parse_algebra(path)
            code_to_syll = {}
            for syll, w in syll_w.items():
                for code in codes_for(syll, ops):
                    code_to_syll.setdefault(code, []).append((syll, w))
            # sort syllables per code by descending frequency
            for code in code_to_syll:
                code_to_syll[code].sort(key=lambda x: -x[1])
                code_to_syll[code] = [s for s, _ in code_to_syll[code]]
        scheme_tables[scheme] = code_to_syll
        if ops is None:
            covered = sum(1 for s in syll_w
                          if any(s in v for v in code_to_syll.values()))
            print("%-8s ops=-- codes=%4d syllables_with_code=%d/%d  ni=%s hao=%s"
                  % (scheme, len(code_to_syll), covered, len(syll_w),
                     sorted(code_to_syll.get("nj", [])), sorted(code_to_syll.get("hb", []))))
        else:
            covered = sum(1 for s in syll_w if codes_for(s, ops))
            print("%-8s ops=%2d codes=%4d syllables_with_code=%d/%d  ni=%s hao=%s"
                  % (scheme, len(ops), len(code_to_syll), covered, len(syll_w),
                     sorted(codes_for("ni", ops)), sorted(codes_for("hao", ops))))

    emit(scheme_tables)


def emit(scheme_tables):
    lines = []
    lines.append("// AUTO-GENERATED by gen_double_pinyin.py -- do not edit by hand.")
    lines.append("// Double-pinyin code -> syllable tables, one per scheme,")
    lines.append("// produced by simulating each scheme's Rime speller/algebra.")
    lines.append("")
    lines.append("use crate::decoder::dict::Dict;")
    lines.append("use crate::decoder::engine::{decode_pinyin, PinyinResult};")
    lines.append("")
    lines.append("/// 双拼方案（顺序必须与 JNI `setDoublePinyinScheme` 的 i32 映射一致）")
    lines.append("#[derive(Clone, Copy, PartialEq, Eq, Debug)]")
    lines.append("pub enum DoublePinyinScheme {")
    for s in ENUM_ORDER:
        lines.append("    %s," % s.capitalize())
    lines.append("}")
    lines.append("")
    lines.append("impl DoublePinyinScheme {")
    lines.append("    /// 由 JNI 传入的 i32 还原方案（0..6）")
    lines.append("    pub fn from_i32(v: i32) -> DoublePinyinScheme {")
    lines.append("        match v {")
    for i, s in enumerate(ENUM_ORDER):
        lines.append("            %d => DoublePinyinScheme::%s," % (i, s.capitalize()))
    lines.append("            _ => DoublePinyinScheme::Flypy,")
    lines.append("        }")
    lines.append("    }")
    lines.append("}")
    lines.append("")

    for s in ENUM_ORDER:
        table = scheme_tables[s]
        items = sorted(table.items())  # sorted by code for binary search
        lines.append("/// %s 双拼：码(2字符) -> 合法全拼音节（按词频降序）" % s)
        lines.append("static %s: &[(&str, &[&str])] = &[" % s.upper())
        for code, sylls in items:
            inner = "[" + ", ".join('"%s"' % x for x in sylls) + "]"
            lines.append('    ("%s", &%s),' % (code, inner))
        lines.append("];")
        lines.append("")

    lines.append("fn table_for(scheme: DoublePinyinScheme) -> &'static [(&'static str, &'static [&'static str])] {")
    lines.append("    match scheme {")
    for s in ENUM_ORDER:
        lines.append("        DoublePinyinScheme::%s => %s," % (s.capitalize(), s.upper()))
    lines.append("    }")
    lines.append("}")
    lines.append("")
    lines.append("/// 双拼解码：把连续键码串（每 2 字符一音节）按指定方案转为全拼后组词。")
    lines.append("/// 末尾不足 2 字符的半截音节忽略（等下次补全）。任意码无合法音节则整体无效。")
    lines.append("pub fn decode_double_pinyin_scheme(input: &str, scheme: DoublePinyinScheme, dict: &Dict) -> PinyinResult {")
    lines.append("    let input = input.to_lowercase();")
    lines.append("    if input.is_empty() || input.chars().any(|c| !(c.is_ascii_lowercase() || c == ';')) {")
    lines.append("        return PinyinResult {")
    lines.append("            composition: String::new(),")
    lines.append("            candidates: vec![],")
    lines.append("        };")
    lines.append("    }")
    lines.append("    let bytes = input.len();")
    lines.append("    let table = table_for(scheme);")
    lines.append("    let mut pinyin = String::new();")
    lines.append("    let mut valid = true;")
    lines.append("    let mut i = 0;")
    lines.append("    while i + 2 <= bytes {")
    lines.append("        let code = &input[i..i + 2];")
    lines.append("        match table.binary_search_by_key(&code, |(c, _)| c) {")
    lines.append("            Ok(idx) => {")
    lines.append("                let sylls = table[idx].1;")
    lines.append("                if sylls.is_empty() {")
    lines.append("                    valid = false;")
    lines.append("                    break;")
    lines.append("                }")
    lines.append("                pinyin.push_str(sylls[0]);")
    lines.append("            }")
    lines.append("            Err(_) => {")
    lines.append("                valid = false;")
    lines.append("                break;")
    lines.append("            }")
    lines.append("        }")
    lines.append("        i += 2;")
    lines.append("    }")
    lines.append("    if !valid || pinyin.is_empty() {")
    lines.append("        return PinyinResult {")
    lines.append("            composition: String::new(),")
    lines.append("            candidates: vec![],")
    lines.append("        };")
    lines.append("    }")
    lines.append("    decode_pinyin(&pinyin, dict)")
    lines.append("}")
    lines.append("")

    out_path = os.path.join(ROOT, "src", "decoder", "double_pinyin_data.rs")
    with open(out_path, "w", encoding="utf-8") as f:
        f.write("\n".join(lines))
    print("wrote %s (%d lines)" % (out_path, len(lines)))


if __name__ == "__main__":
    main()
