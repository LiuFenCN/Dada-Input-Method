//! 快捷翻译：内置常用中英互译词典（候选内直翻）
//!
//! 数据文件 `zh_en.txt`：UTF-8、每行 `中文词=english words`，`#` 开头为注释。
//! 同一份数据建两个索引：中文→英文（拼音候选直翻）、英文→中文（英文模式直翻）。

use std::collections::HashMap;
use std::sync::OnceLock;

const ZH_EN: &str = include_str!("zh_en.txt");
const ZH_JA: &str = include_str!("zh_ja.txt");
const ZH_KO: &str = include_str!("zh_ko.txt");
const ZH_RU: &str = include_str!("zh_ru.txt");
const ZH_UG: &str = include_str!("zh_ug.txt");
const ZH_BO: &str = include_str!("zh_bo.txt");
const ZH_FR: &str = include_str!("zh_fr.txt");
const ZH_DE: &str = include_str!("zh_de.txt");
const ZH_ES: &str = include_str!("zh_es.txt");

fn load() -> Vec<(String, String)> {
    ZH_EN.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let eq = l.find('=')?;
            let (zh, en) = (l[..eq].trim(), l[eq + 1..].trim());
            if zh.is_empty() || en.is_empty() {
                return None;
            }
            Some((zh.to_string(), en.to_string()))
        })
        .collect()
}

/// 通用：解析 `中文=译文` 词典文本为 中文→译文 映射（先到先得）。
fn parse_dict(content: &str) -> HashMap<String, String> {
    let mut m = HashMap::new();
    for l in content.lines().map(str::trim) {
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        if let Some(eq) = l.find('=') {
            let (zh, tr) = (l[..eq].trim(), l[eq + 1..].trim());
            if !zh.is_empty() && !tr.is_empty() {
                m.entry(zh.to_string()).or_insert(tr.to_string());
            }
        }
    }
    m
}

/// 中文 → 目标语言本地词典（先到先得；目标语言不支持时返回 None）
pub fn translate_local(text: &str, tgt: &str) -> Option<String> {
    if text.is_empty() {
        return None;
    }
    match normalize_lang(tgt) {
        "en" => zh_en().get(text).cloned(),
        "ja" => zh_ja().get(text).cloned(),
        "ko" => zh_ko().get(text).cloned(),
        "ru" => zh_ru().get(text).cloned(),
        "ug" => zh_ug().get(text).cloned(),
        "bo" => zh_bo().get(text).cloned(),
        "fr" => zh_fr().get(text).cloned(),
        "de" => zh_de().get(text).cloned(),
        "es" => zh_es().get(text).cloned(),
        _ => None,
    }
}

fn zh_ja() -> &'static HashMap<String, String> {
    static M: OnceLock<HashMap<String, String>> = OnceLock::new();
    M.get_or_init(|| parse_dict(ZH_JA))
}
fn zh_ko() -> &'static HashMap<String, String> {
    static M: OnceLock<HashMap<String, String>> = OnceLock::new();
    M.get_or_init(|| parse_dict(ZH_KO))
}
fn zh_ru() -> &'static HashMap<String, String> {
    static M: OnceLock<HashMap<String, String>> = OnceLock::new();
    M.get_or_init(|| parse_dict(ZH_RU))
}
fn zh_ug() -> &'static HashMap<String, String> {
    static M: OnceLock<HashMap<String, String>> = OnceLock::new();
    M.get_or_init(|| parse_dict(ZH_UG))
}
fn zh_bo() -> &'static HashMap<String, String> {
    static M: OnceLock<HashMap<String, String>> = OnceLock::new();
    M.get_or_init(|| parse_dict(ZH_BO))
}
fn zh_fr() -> &'static HashMap<String, String> {
    static M: OnceLock<HashMap<String, String>> = OnceLock::new();
    M.get_or_init(|| parse_dict(ZH_FR))
}
fn zh_de() -> &'static HashMap<String, String> {
    static M: OnceLock<HashMap<String, String>> = OnceLock::new();
    M.get_or_init(|| parse_dict(ZH_DE))
}
fn zh_es() -> &'static HashMap<String, String> {
    static M: OnceLock<HashMap<String, String>> = OnceLock::new();
    M.get_or_init(|| parse_dict(ZH_ES))
}

/// 中文 → 英文
fn zh_en() -> &'static HashMap<String, String> {
    static M: OnceLock<HashMap<String, String>> = OnceLock::new();
    M.get_or_init(|| load().into_iter().collect())
}

/// 英文（小写）→ 中文
fn en_zh() -> &'static HashMap<String, String> {
    static M: OnceLock<HashMap<String, String>> = OnceLock::new();
    M.get_or_init(|| {
        // 先到先得：同一英文词对应多条中文（如 你好=hello / 您好=hello）时，
        // 保留数据文件中靠前的那条（你好），避免后写覆盖导致翻译结果漂移。
        let mut m = HashMap::new();
        for (zh, en) in load() {
            m.entry(en.to_lowercase()).or_insert(zh);
        }
        m
    })
}

/// 中文 → 英文翻译（整词精确匹配，未命中返回 None）
pub fn zh_to_en(text: &str) -> Option<String> {
    zh_en().get(text).cloned()
}

/// 英文 → 中文翻译（小写归一精确匹配）
pub fn en_to_zh(text: &str) -> Option<String> {
    en_zh().get(&text.to_lowercase()).cloned()
}

/// 翻译语言代码白名单（与设置页/后端 C++ 一致）
pub const LANG_CODES: [&str; 10] =
    ["zh-CN", "en", "ja", "ko", "ru", "ug", "bo", "fr", "de", "es"];

/// 本地语言检测：按字符集返回语言代码；拉丁语系（英/法/德/西）无法区分 → None
/// （交给服务端自动检测）。
pub fn detect_lang(text: &str) -> Option<&'static str> {
    for c in text.chars() {
        let u = c as u32;
        if (0x4E00..=0x9FFF).contains(&u) || (0x3400..=0x4DBF).contains(&u) {
            return Some("zh-CN"); // 汉字 → 中文
        }
        if (0x3040..=0x30FF).contains(&u) {
            return Some("ja"); // 平/片假名 → 日语
        }
        if (0xAC00..=0xD7AF).contains(&u) {
            return Some("ko"); // 谚文 → 韩语
        }
        if (0x0400..=0x04FF).contains(&u) {
            return Some("ru"); // 西里尔 → 俄语
        }
        if (0x0F00..=0x0FFF).contains(&u) {
            return Some("bo"); // 藏文 → 藏语
        }
        if (0x0600..=0x06FF).contains(&u) {
            return Some("ug"); // 阿拉伯字母 → 维语
        }
    }
    None
}

/// 归一化语言代码（非法值回退 "en"）
fn normalize_lang(code: &str) -> &str {
    if LANG_CODES.contains(&code) {
        code
    } else {
        "en"
    }
}

/// 百分号编码（UTF-8 字节级，与 C++ 版 DadaUrlEncodeUtf8 一致）
fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

/// 在线翻译（MyMemory 优先，Google gtx 兜底；阻塞式，供 FFI/后台线程调用）。
/// src="auto" 或空时：先本地字符检测，检测不出再交给服务端自动检测。
/// 单次上限 4000 字符；失败返回 None（调用方保留原文）。
pub fn translate_online(text: &str, src: &str, tgt: &str) -> Option<String> {
    if text.trim().is_empty() || text.chars().count() > 4000 {
        return None;
    }
    let tgt = normalize_lang(tgt);
    let src = if src.is_empty() || src == "auto" {
        detect_lang(text).unwrap_or("auto").to_string()
    } else {
        normalize_lang(src).to_string()
    };
    if let Some(t) = mymemory_translate(text, &src, tgt) {
        if !t.trim().is_empty() {
            return Some(t);
        }
    }
    google_translate(text, &src, tgt)
}

/// MyMemory 免费翻译 API（GET /get?q=&langpair=src|tgt，响应 responseData.translatedText）
fn mymemory_translate(text: &str, src: &str, tgt: &str) -> Option<String> {
    let lp_src = if src == "auto" { "Autodetect" } else { src };
    let url = format!(
        "https://api.mymemory.translated.net/get?q={}&langpair={}%7C{}",
        urlencode(text),
        lp_src,
        tgt
    );
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .ok()?;
    let resp = client.get(&url).send().ok()?;
    let body: serde_json::Value = resp.json().ok()?;
    if body.get("responseStatus").and_then(|v| v.as_i64()) != Some(200) {
        return None;
    }
    let tr = body
        .get("responseData")?
        .get("translatedText")?
        .as_str()?
        .to_string();
    // 过滤占位符残留（如 "(OS) <Haha>"）与明显未翻译
    if tr.contains('<') || tr.contains('>') {
        return None;
    }
    Some(tr)
}

/// Google gtx 兜底（sl=auto 时服务端自动检测；响应双层数组第一段拼接）
fn google_translate(text: &str, src: &str, tgt: &str) -> Option<String> {
    let sl = if src == "auto" { "auto" } else { src };
    let url = format!(
        "https://translate.googleapis.com/translate_a/single?client=gtx&dt=t&sl={}&tl={}&q={}",
        sl,
        tgt,
        urlencode(text)
    );
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .ok()?;
    let resp = client.get(&url).send().ok()?;
    let body: serde_json::Value = resp.json().ok()?;
    let arr = body.as_array()?.first()?.as_array()?;
    let mut out = String::new();
    for seg in arr {
        if let Some(s) = seg
            .as_array()
            .and_then(|a| a.first())
            .and_then(|v| v.as_str())
        {
            out.push_str(s);
        }
    }
    if out.trim().is_empty() {
        None
    } else {
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic() {
        assert_eq!(zh_to_en("你好").as_deref(), Some("hello"));
        assert_eq!(en_to_zh("hello").as_deref(), Some("你好"));
        assert_eq!(en_to_zh("HELLO").as_deref(), Some("你好"));
    }

    #[test]
    fn local_multi_lang() {
        assert_eq!(translate_local("你好", "ja").as_deref(), Some("こんにちは"));
        assert_eq!(translate_local("你好", "ko").as_deref(), Some("안녕하세요"));
        assert_eq!(translate_local("你好", "ru").as_deref(), Some("привет"));
        assert_eq!(translate_local("你好", "fr").as_deref(), Some("bonjour"));
        assert_eq!(translate_local("你好", "de").as_deref(), Some("hallo"));
        assert_eq!(translate_local("你好", "es").as_deref(), Some("hola"));
        assert_eq!(translate_local("你好", "ug").as_deref(), Some("ياخشىمۇسىز"));
        assert_eq!(translate_local("你好", "bo").as_deref(), Some("བཀྲ་ཤིས་བདེ་ལེགས།"));
        assert_eq!(translate_local("谢谢", "ja").as_deref(), Some("ありがとう"));
        assert_eq!(translate_local("水", "bo").as_deref(), Some("ཆུ།"));
        // 未收录词返回 None（不联网）
        assert_eq!(translate_local("量子计算机", "ja"), None);
        // en 走原中英表
        assert_eq!(translate_local("你好", "en").as_deref(), Some("hello"));
    }
}
