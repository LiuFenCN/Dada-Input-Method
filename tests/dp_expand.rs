//! 双拼码展开显示的回归测试（纯函数，不依赖词库）

use ime_core::decoder::{expand_double_pinyin, DoublePinyinScheme};

#[test]
fn flypy_expand_basic() {
    let f = DoublePinyinScheme::Flypy;
    // 完整两音节
    assert_eq!(expand_double_pinyin("nihc", f), "ni'hao");
    // 单音节（n 声母 + n 韵母 iao）
    assert_eq!(expand_double_pinyin("nn", f), "niao");
    // 只按了声母：展开成声母本身，而不是消失
    assert_eq!(expand_double_pinyin("n", f), "n");
    // 特殊声母键：v=zh、i=ch、u=sh
    assert_eq!(expand_double_pinyin("v", f), "zh");
    assert_eq!(expand_double_pinyin("i", f), "ch");
    assert_eq!(expand_double_pinyin("u", f), "sh");
    // 一个完整音节 + 半截声母
    assert_eq!(expand_double_pinyin("nin", f), "ni'n");
    // 空串
    assert_eq!(expand_double_pinyin("", f), "");
}
