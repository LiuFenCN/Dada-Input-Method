//! 冒烟测试：用 libloading 加载编译出的 ime_core.dll（C ABI），
//! 验证核心解码能力（全拼 / T9 / 笔画 / 英文）。
//! 运行：`cargo test --release`（DLL 位于 target/release/ime_core.dll）。

use std::ffi::{c_char, CStr, CString};
use std::os::raw::c_void;
use std::path::Path;

use libloading::{Library, Symbol};

fn dll_path() -> std::path::PathBuf {
    // 测试可执行文件在 target/<profile>/deps/，动态库在 target/<profile>/。
    // Linux 上产物是 `libime_core.so`（Windows 是 `ime_core.dll`）——
    // crate 名同为 `ime_core`，只是 ELF 的 `lib` 前缀 + `.so` 后缀。
    let exe = std::env::current_exe().expect("current_exe");
    let deps = exe.parent().expect("deps dir");
    let profile = deps.parent().expect("profile dir");
    profile.join("libime_core.so")
}

fn dict_dir() -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../yuyanime/yuyansdk/src/main/assets/decoder")
        .canonicalize()
        .expect("dict dir exists");
    p.to_string_lossy().into_owned()
}

struct Dll {
    lib: Library,
}

impl Dll {
    fn load() -> Self {
        let path = dll_path();
        let lib = unsafe { Library::new(&path) }.expect("load ime_core.dll");
        Dll { lib }
    }

    /// 调一个接收 C 字符串、返回 C 字符串的 dada_* 函数，自动拷贝结果并释放。
    unsafe fn call_s(&self, name: &[u8], arg: Option<&str>) -> String {
        type F = unsafe extern "C" fn(*const c_char) -> *mut c_char;
        let f: Symbol<F> = self.lib.get(name).expect("symbol");
        let c = arg.map(|a| CString::new(a).unwrap());
        let ptr = c.as_ref().map(|c| c.as_ptr()).unwrap_or(std::ptr::null());
        let res = f(ptr);
        let out = if res.is_null() {
            String::new()
        } else {
            CStr::from_ptr(res).to_string_lossy().into_owned()
        };
        if !res.is_null() {
            let free: Symbol<unsafe extern "C" fn(*mut c_char)> =
                self.lib.get(b"dada_free_string").unwrap();
            free(res);
        }
        out
    }

    unsafe fn call_i0(&self, name: &[u8], arg: Option<&str>) -> i32 {
        type F = unsafe extern "C" fn(*const c_char) -> i32;
        let f: Symbol<F> = self.lib.get(name).expect("symbol");
        let c = arg.map(|a| CString::new(a).unwrap());
        let ptr = c.as_ref().map(|c| c.as_ptr()).unwrap_or(std::ptr::null());
        f(ptr)
    }

    unsafe fn call_i2(&self, name: &[u8], a: i32, b: Option<&str>) -> i32 {
        type F = unsafe extern "C" fn(i32, *const c_char) -> i32;
        let f: Symbol<F> = self.lib.get(name).expect("symbol");
        let c = b.map(|x| CString::new(x).unwrap());
        let ptr = c.as_ref().map(|c| c.as_ptr()).unwrap_or(std::ptr::null());
        f(a, ptr)
    }

    unsafe fn call_v1(&self, name: &[u8], a: i32) {
        type F = unsafe extern "C" fn(i32);
        let f: Symbol<F> = self.lib.get(name).expect("symbol");
        f(a);
    }

    unsafe fn call_v0(&self, name: &[u8]) {
        type F = unsafe extern "C" fn();
        let f: Symbol<F> = self.lib.get(name).expect("symbol");
        f();
    }

    unsafe fn init(&self) -> bool {
        self.call_i0(b"dada_init\0", Some(&dict_dir())) == 1
    }
}

#[test]
fn test_full_pinyin_nihao() {
    let dll = Dll::load();
    unsafe {
        assert!(dll.init(), "dada_init failed");
        let comp = dll.call_s(b"dada_input_pinyin\0", Some("nihao"));
        println!("pinyin nihao composition = {:?}", comp);
        let cands = dll.call_s(b"dada_get_pinyin_candidates\0", None);
        println!("pinyin nihao candidates = {:?}", cands);
        assert!(
            cands.contains("你好"),
            "全拼 nihao 候选应含 你好，实际: {}",
            cands
        );
        dll.call_v0(b"dada_reset\0");
    }
}

#[test]
fn test_t9_sequential_64426() {
    let dll = Dll::load();
    unsafe {
        assert!(dll.init(), "dada_init failed");
        // 逐位输入 6 4 4 2 6 -> 64426
        for d in ["6", "4", "4", "2", "6"] {
            dll.call_s(b"dada_input_t9_digit\0", Some(d));
        }
        let words = dll.call_s(b"dada_get_t9_words\0", None);
        println!("t9 64426 words = {:?}", words);
        assert!(
            words.contains("你好"),
            "九键 64426 整词候选应含 你好，实际: {}",
            words
        );
        let syll = dll.call_s(b"dada_get_t9_syllables\0", None);
        println!("t9 64426 syllables = {:?}", syll);
        assert_eq!(syll.split('\n').count(), 2, "应有 2 段拼音");
        dll.call_v0(b"dada_reset\0");
    }
}

#[test]
fn test_t9_backspace() {
    let dll = Dll::load();
    unsafe {
        assert!(dll.init(), "dada_init failed");
        for d in ["6", "4", "4"] {
            dll.call_s(b"dada_input_t9_digit\0", Some(d));
        }
        let comp_before = dll.call_s(b"dada_get_t9_composition\0", None);
        dll.call_v0(b"dada_t9_backspace\0");
        let comp_after = dll.call_s(b"dada_get_t9_composition\0", None);
        println!("t9 backspace: before={:?} after={:?}", comp_before, comp_after);
        assert_ne!(comp_before, comp_after, "退格应改变数字串/拼音");
        dll.call_v0(b"dada_reset\0");
    }
}

#[test]
fn test_stroke() {
    let dll = Dll::load();
    unsafe {
        assert!(dll.init(), "dada_init failed");
        let chars = dll.call_s(b"dada_input_stroke\0", Some("h"));
        println!("stroke h candidates = {:?}", chars);
        assert!(!chars.is_empty(), "笔画 h 应返回候选汉字");
        dll.call_v0(b"dada_reset\0");
    }
}

#[test]
fn test_wubi() {
    // 🔴 PC 端**不做五笔**（2026-10-12 定）：wubi86 码表已从随包词库移出
    //（挪到 yuyanime/reference-dicts-NOT-SHIPPED/，只给安卓参考）。词表不在，
    //  `dada_input_wubi` 必然返回空 —— 这是设计如此，不是坏了。留个常年红灯
    // 会把「验证回路全绿」变成不可能，反而让人忽略真正的回归。
    if !Path::new(&dict_dir()).join("wubi86.dict.yaml").is_file() {
        eprintln!("跳过 test_wubi：PC 端不装五笔码表（2026-10-12 的决定，能力只在安卓保留）");
        return;
    }
    let dll = Dll::load();
    unsafe {
        assert!(dll.init(), "dada_init failed");
        // 四码整词：中国 = khlg
        let items = dll.call_s(b"dada_input_wubi\0", Some("khlg"));
        println!("wubi khlg = {items}");
        assert!(
            items.split('|').any(|w| w == "中国"),
            "五笔 khlg 应出「中国」，实际: {items}"
        );
        // 一级简码 a = 工（精确码排第一）
        let one = dll.call_s(b"dada_input_wubi\0", Some("a"));
        println!("wubi a = {}", &one.chars().take(40).collect::<String>());
        assert_eq!(one.split('|').next(), Some("工"), "一级简码 a 应首出「工」");
        // 码长判定
        assert_eq!(dll.call_i0(b"dada_is_wubi_full_code\0", Some("khlg")), 1);
        assert_eq!(dll.call_i0(b"dada_is_wubi_full_code\0", Some("kh")), 0);
        dll.call_v0(b"dada_reset\0");
    }
}

#[test]
fn test_english() {
    let dll = Dll::load();
    unsafe {
        assert!(dll.init(), "dada_init failed");
        let cands = dll.call_s(b"dada_input_english\0", Some("hello"));
        println!("english hello candidates = {:?}", cands);
        assert!(
            cands.contains("hello"),
            "英文 hello 候选顶部应为 hello，实际: {}",
            cands
        );
        dll.call_v0(b"dada_reset\0");
    }
}

#[test]
fn test_double_pinyin_expand() {
    let dll = Dll::load();
    unsafe {
        assert!(dll.init(), "dada_init failed");
        dll.call_v1(b"dada_set_double_pinyin_scheme\0", 0); // flypy
        let expanded = dll.call_s(b"dada_double_pinyin_expand\0", Some("nihc"));
        println!("double pinyin nihc expand = {:?}", expanded);
        assert!(
            expanded.contains("ni") && expanded.contains("hao"),
            "双拼 nihc 应展开为 ni'hao，实际: {}",
            expanded
        );
        dll.call_v0(b"dada_reset\0");
    }
}
