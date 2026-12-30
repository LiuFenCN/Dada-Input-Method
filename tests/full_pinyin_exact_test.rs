//! 全拼回归：完整多音节输入时首位应优先给与拼音精确一致的整句，
//! 长整句由随包句子模型在完整音节边界做通顺度择优，不能被前缀词/近似错句顶掉。

use ime_core::decoder::dict::Dict;
use ime_core::decoder::session::DecoderSession;
use std::path::PathBuf;

fn load_dict() -> Dict {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("dadaime/dadaime-sdk/src/main/assets/decoder");
    let mut dict = Dict::from_rime_dict_dir(&dir);
    if let Ok(content) = std::fs::read_to_string(dir.join("core_rare.dict")) {
        let mut idx = dict.word_pool_index();
        for chunk in content.lines().collect::<Vec<_>>().chunks(20_000) {
            let mut block = String::new();
            for l in chunk {
                block.push_str(l);
                block.push('\n');
            }
            ime_core::decoder::dict::parse_dict_lines(&mut dict, &mut idx, &block);
        }
        dict.reap_after_append();
    }
    dict
}

fn top_for(dict: &Dict, pinyin: &str) -> String {
    let mut dec = DecoderSession::new(dict.clone());
    let _ = dec.input_pinyin(pinyin);
    dec.pinyin_candidates().into_iter().next().unwrap_or_default()
}

#[test]
fn full_pinyin_exact_reading_and_long_sentence() {
    let dict = load_dict();
    // 全拼拼音准确时，首选必须与读音一致，不能被同音高频错词抢走。
    for (py, want) in [
        ("shuo", "说"),
        ("kaifang", "开放"),
        ("haimeiyouwanquanzhunque", "还没有完全准确"),
        ("houtaiyunxingshifenzhongzidongguanbi", "后台运行十分钟自动关闭"),
        ("zhegefuhaoshurudefangshishifeichangfangbiande", "这个符号输入的方式是非常方便的"),
        ("fenfenzhongjiejuewenti", "分分钟解决问题"),
        ("buxiaode", "不晓得"),
        ("gerenhuaqingxiang", "个人化倾向"),
        ("qufendubugao", "区分度不高"),
    ] {
        assert_eq!(top_for(&dict, py), want, "pinyin={py}");
    }
}

#[test]
fn full_pinyin_multi_partition_combinations_are_listed() {
    let dict = load_dict();
    let mut dec = DecoderSession::new(dict.clone());
    let _ = dec.input_pinyin("buxiaode");
    let cands = dec.pinyin_candidates();
    // 1+2（不+晓得）应成为首选；2+1（不小+的）应作为另一整串组合保留在候选中。
    assert_eq!(cands.first().map(|s| s.as_str()), Some("不晓得"), "cands={:?}", &cands[..cands.len().min(10)]);
    assert!(cands.iter().any(|w| w == "不小的"), "不应丢掉 2+1 组合: {:?}", &cands[..cands.len().min(15)]);
}
