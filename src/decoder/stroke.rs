//! 笔画解码：H/S/P/N/Z（横竖撇捺折）序列 -> 候选汉字（前缀匹配）
//!
//! 编码规则与 `rime/stroke.schema.yaml` 一致（键盘以大写 H,S,P,N,Z 发送，
//! 也兼容数字 1~5）。`Dict.stroke_entries` 已加载 `stroke.dict.yaml`
//! （`字符\t笔画码`，笔画码为 h/s/p/n/z 序列）。解码做前缀匹配，常用字优先。

use crate::decoder::dict::Dict;
use std::collections::HashSet;

/// 把任意输入规范化为 h/s/p/n/z 笔画序列；非法字符丢弃。空串返回空。
pub fn normalize_stroke(input: &str) -> String {
    input
        .chars()
        .flat_map(|c| match c.to_ascii_lowercase() {
            '1' => Some('h'),
            '2' => Some('s'),
            '3' => Some('p'),
            '4' => Some('n'),
            '5' => Some('z'),
            'h' => Some('h'),
            's' => Some('s'),
            'p' => Some('p'),
            'n' => Some('n'),
            'z' => Some('z'),
            _ => None,
        })
        .collect()
}

/// 笔画解码：返回候选 `(汉字, 权重)`，高频字优先，最多 200 个。
///
/// 排序依据是 `Dict::char_weight`（单字在各读音下的最大词频）。不要退回用
/// `known_common` 做二值排序：8105 字表连 `㙍`/`㧐` 这类扩展 A 区生僻字都收录，
/// 二值权重会让所有候选同权 → 实际按码位排序 → 敲「横竖」首选是 `㙍` 而不是 `十`。
/// 同时按字去重（stroke.dict.yaml 存在重复行）。
pub fn decode_stroke(input: &str, dict: &Dict) -> Vec<(String, u64)> {
    let code = normalize_stroke(input);
    if code.is_empty() {
        return vec![];
    }
    let mut seen: HashSet<char> = HashSet::new();
    // (字, 完整码匹配=1, 词频, 笔画数)
    let mut out: Vec<(char, u8, u64, usize)> = Vec::new();
    for (ch, seq) in &dict.stroke_entries {
        if seq.starts_with(&code) && seen.insert(*ch) {
            let w = dict.char_weight.get(ch).copied().unwrap_or(0);
            let exact = if seq.len() == code.len() { 1u8 } else { 0u8 };
            out.push((*ch, exact, w, seq.len()));
        }
    }
    // 排序：有词频的字优先 → 完整码优先 → 词频降序 → 笔画少优先 → 码位。
    //   第一层不能省：stroke.dict.yaml 收了大量零频生僻字/偏旁/西夏文，
    //   若让"完整码"凌驾一切，敲「折」会先出 〇 ⺄ ㇁ 而不是 乙/那/也。
    //   先全量排序再截断，否则高频字会被前 200 个低频字挤掉。
    out.sort_by(|a, b| {
        let (ha, hb) = ((a.2 > 0) as u8, (b.2 > 0) as u8);
        hb.cmp(&ha)
            .then(b.1.cmp(&a.1))
            .then(b.2.cmp(&a.2))
            .then(a.3.cmp(&b.3))
            .then(a.0.cmp(&b.0))
    });
    out.truncate(200);
    out.into_iter().map(|(c, _, w, _)| (c.to_string(), w)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normalize_stroke() {
        assert_eq!(normalize_stroke("12345"), "hspnz");
        assert_eq!(normalize_stroke("HSPNZ"), "hspnz");
        assert_eq!(normalize_stroke("1a2b"), "hs");
    }
}
