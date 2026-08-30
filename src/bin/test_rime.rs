//! 测试 RIME 引擎
//! 运行: cargo run --bin test_rime

use ime_core::engine::{InputEngine, EngineConfig, InputResult};

fn main() {
    println!("=== IME Core Test ===\n");
    
    // 创建引擎
    let config = EngineConfig::default();
    println!("Shared data dir: {}", config.shared_data_dir);
    println!("User data dir: {}\n", config.user_data_dir);
    
    println!("创建输入引擎...");
    let mut engine = match InputEngine::new(config) {
        Ok(engine) => {
            println!("✓ 引擎创建成功");
            engine
        }
        Err(e) => {
            eprintln!("✗ 引擎创建失败: {}", e);
            return;
        }
    };
    
    println!("RIME 版本: {}", engine.version());
    
    println!("\n初始化引擎...");
    match engine.initialize() {
        Ok(()) => println!("✓ 初始化成功"),
        Err(e) => {
            eprintln!("✗ 初始化失败: {}", e);
            return;
        }
    }
    
    // 模拟输入 "nihao"
    println!("\n=== 模拟输入 'nihao' ===\n");
    
    let test_input = vec![
        (0x6E, 'n'),  // n
        (0x69, 'i'),  // i
        (0x68, 'h'),  // h
        (0x61, 'a'),  // a
        (0x6F, 'o'),  // o
    ];
    
    for (keycode, char) in &test_input {
        let result = engine.input_key(*keycode);
        match result {
            Ok(res) => {
                print!("按键 '{}' (0x{:02X}) -> ", char, keycode);
                if res.committed {
                    println!("上屏: '{}'", res.text);
                } else if !res.candidates.is_empty() {
                    println!("候选: {:?}", res.candidates.iter().take(5).collect::<Vec<_>>());
                } else {
                    println!("(无候选)");
                }
            }
            Err(e) => {
                eprintln!("✗ 按键处理失败: {}", e);
            }
        }
    }
    
    // 测试选择第一个候选
    println!("\n=== 选择第一个候选 ===");
    match engine.select_candidate(0) {
        Ok(()) => {
            // 获取上屏结果
            let result = engine.input_key(0); // 确认
            match result {
                Ok(res) => {
                    if res.committed {
                        println!("✓ 上屏成功: '{}'", res.text);
                    } else {
                        println!("候选: {:?}", res.candidates.iter().take(3).collect::<Vec<_>>());
                    }
                }
                Err(e) => eprintln!("✗ 失败: {}", e),
            }
        }
        Err(e) => eprintln!("✗ 选择失败: {}", e),
    }
    
    engine.destroy();
    println!("\n✓ 测试完成");
}
