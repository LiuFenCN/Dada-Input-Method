// 诊断：设备 user_dict 是否改变了九键整句候选（PC 与真机结果不一致的定位）
use ime_core::decoder::session::DecoderSession;

fn main() {
    let dir = std::path::Path::new(r"F:\work\vswin\dadashurufa\dadaime\dadaime-sdk\src\main\assets\decoder");
    let ud = r"F:\work\vswin\dadashurufa\target\_dev_user_dict_live.txt";

    for (tag, with_ud) in [("无 user_dict", false), ("有 user_dict", true)] {
        let dict = ime_core::decoder::dict::Dict::from_rime_dict_dir(dir);
        let mut ss = DecoderSession::new(dict);
        if with_ud {
            ss.load_user_dict(ud);
        }
        println!("============================================================");
        println!("{}", tag);
        // 关键索引是否存在
        for key in ["944326", "9694432653", "96944"] {
            let hit = ss.dict.word_by_t9.get(key).map(|l| {
                l.iter()
                    .take(5)
                    .map(|(wi, f)| format!("{}({})", ss.dict.word_pool[*wi as usize], f))
                    .collect::<Vec<_>>()
            });
            println!("  word_by_t9[{:<12}] = {:?}", key, hit);
        }
        let chars944 = ss
            .dict
            .char_by_t9
            .get("944")
            .map(|l| l.iter().take(6).map(|(c, w)| format!("{}({})", c, w)).collect::<Vec<_>>());
        println!("  char_by_t9[944] top6 = {:?}", chars944);

        for digits in ["9694432653", "946463"] {
            ss.reset();
            for c in digits.chars() {
                ss.input_t9_digit(c);
            }
            let w: Vec<String> = ss.get_t9_words().into_iter().filter(|s| !s.is_empty()).collect();
            println!("  {} comp='{}' top8={:?}", digits, ss.get_t9_composition(), &w[..w.len().min(8)]);
        }
    }
}
