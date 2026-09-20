use std::time::Instant;
fn main() {
    let dir = std::path::Path::new(r"D:\Program Files\DadaIME\data\decoder");
    let mut dict = ime_core::decoder::dict::Dict::from_rime_dict_dir(dir);
    // 模拟批量导入 2000 词（拼音列纯字母，词频列数字）
    let mut content = String::new();
    for i in 0..2000u32 {
        content.push_str(&format!("测试词{}\tshi ce ci\t50\n", i));
    }
    let tmp = std::env::temp_dir().join("bench_import.dict.yaml");
    std::fs::write(&tmp, &content).unwrap();
    let t = Instant::now();
    let n = ime_core::decoder::user_dict::UserDict::import_rime_dict_file(&tmp, &mut dict).unwrap();
    println!("import {} words: {:?}", n, t.elapsed());
    std::fs::remove_file(&tmp).ok();
}
