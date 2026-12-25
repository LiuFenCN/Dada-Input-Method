//! 解码核心 C ABI（Linux / IBus）—— 与 `ime-win` 同构，产物 `libime_core.so`。
//!
//! 与安卓 `ime-android` 的 JNI 桥、Windows 的 `ime-win` 三方共用同一份解码核心：
//! **逻辑全在 `ime_core::decoder::session`（Rust，平台中立）**，本文件只做
//! C 字符串编组（`*const c_char` ↔ Rust `String`、`|`/`\n` 分隔）并委托共享会话
//! （M0 共享会话层：与安卓 JNI、Windows C-ABI 共用同一份，避免三端漂移）。
//!
//! 之所以还保留一层 C ABI 而不是让 IBus 引擎直接调 Rust：
//! - 与 Windows 端结构完全一致，`dlopen` + `dlsym` 按名字取 `dada_*`，
//!   两端的加载/生命周期代码可以逐行对照，**多端不易走偏**；
//! - 引擎与解码核解耦：换引擎实现（IBus → fcitx5）时解码侧一行不动。
//!
//! 字符串约定：
//! - 输入：`*const c_char` 为 UTF-8 字符串。
//! - 输出：`*mut c_char` 由 Rust 用 `CString::into_raw()` 分配，调用方必须
//!   用 `dada_free_string` 释放；列表以 `|` 分隔，多段以 `\n` 分隔。
//!
//! ⚠️ 许可：解码核是自研（见 `docs/COMPLIANCE.md`）。本文件**不链接任何 LGPL 库**；
//! IBus 引擎走 D-Bus 协议实现，不使用 libibus。

use std::ffi::{c_char, CStr, CString};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use ime_core::decoder::{


    DecoderSession, Dict, DoublePinyinScheme, FuzzyConfig, expand_double_pinyin,
};

/// 【P0】跨 FFI 边界的 panic 防护。
///
/// 为什么必须有：`extern "C"` 函数一旦让 unwind 越过边界，Rust 会直接 abort
/// 整个进程 —— 宿主应用（输入法框架 / Android 进程）会跟着整体崩溃，
/// 而不是"输入法报个错"。解码核里有大量切片索引与 `unwrap`，越界并不遥远。
///
/// 用法：把函数体裹进来，panic 时记录日志并返回该返回类型的安全默认值
/// （指针类 `null_mut()`、整数 `0`、`()`），让宿主继续活着。
/// `AssertUnwindSafe` 是必要的：函数体捕获裸指针与会话 `Mutex`，它们不是
/// `UnwindSafe`；我们只丢弃本次结果、不复用中间态，因此是安全的。
macro_rules! ffi_guard {
    ($default:expr, $body:block) => {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| $body)) {
            Ok(v) => v,
            Err(e) => {
                let msg = e
                    .downcast_ref::<&str>()
                    .map(|s| s.to_string())
                    .or_else(|| e.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "unknown panic".to_string());
                log::error!("[dada-linux] FFI panic caught at boundary: {}", msg);
                $default
            }
        }
    };
}


/// 全局单例（输入法单用户，进程内一个会话足够）
static SESSION: OnceLock<Mutex<DecoderSession>> = OnceLock::new();

fn get_session() -> Option<&'static Mutex<DecoderSession>> {
    SESSION.get()
}

// ---- 字符串编组辅助 ----

/// C 字符串输入 -> Rust String（null 视作空串）
unsafe fn cstr_in(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

/// Rust String -> C 字符串输出（调用方用 `dada_free_string` 释放）；
/// 失败返回 null。
fn cstr_out(s: String) -> *mut c_char {
    match CString::new(s) {
        Ok(c) => c.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// 多段列表 -> 单字符串：每段内候选用 `|` 分隔，段之间用 `\n` 分隔。
fn join_segments_real(segs: &[Vec<String>]) -> String {
    segs.iter()
        .map(|s| s.join("|"))
        .collect::<Vec<_>>()
        .join("\n")
}

// ---- 生命周期 / 初始化 ----

/// 设置启用的可选词库 id 列表（逗号/空格/分号分隔，如 "idiom,place,net"）。
/// 必须在 `dada_init` 之前调用；不调用则默认全部可选词库启用。
/// 词库管理页（ime_settings.exe）把勾选结果写入注册表 EnabledDicts，后端读取后传入。
#[no_mangle]
pub extern "C" fn dada_set_enabled_dicts(ids: *const c_char) {
    ffi_guard!((), {

        let s = unsafe { cstr_in(ids) };
        log::info!("[dada-win] set_enabled_dicts ids={}", s);
        ime_core::decoder::dict::set_enabled_optional_dicts(&s);
    })
}


/// 设置启用的自定义词库 id 列表（逗号/空格/分号分隔，如 "mywords,company"）。
/// 必须在 `dada_init` 之前调用；不调用则加载词典目录下全部 `custom_*.dict.yaml`。
/// 设置程序「词库管理」页把启用列表写入注册表 CustomDicts，后端读取后传入。
#[no_mangle]
pub extern "C" fn dada_set_custom_dicts(ids: *const c_char) {
    ffi_guard!((), {

        let s = unsafe { cstr_in(ids) };
        log::info!("[dada-win] set_custom_dicts ids={}", s);
        ime_core::decoder::dict::set_enabled_custom_dicts(&s);
    })
}


/// 初始化解码核心：加载词典目录（`*.dict.yaml` 所在目录）。
/// 返回 1=成功，0=失败（路径错误或空词典）。
#[no_mangle]
pub extern "C" fn dada_init(dict_dir: *const c_char) -> i32 {
    ffi_guard!(0, {

        let dir: String = unsafe { cstr_in(dict_dir) };
        log::info!("[dada-win] init dict_dir={}", dir);
        let dict = Dict::from_rime_dict_dir(Path::new(&dir));
        if dict.char_by_syll.is_empty() {
            log::error!("[dada-win] dict empty (check path): {}", dir);
            return 0;
        }
        match SESSION.set(Mutex::new(DecoderSession::new(dict))) {
            Ok(()) => {
                log::info!("[dada-win] init ok");
                1
            }
            Err(_) => 1, // 已初始化，视为成功（幂等）
        }
    })
}


/// 释放 `dada_*` 返回的 C 字符串。
#[no_mangle]
pub extern "C" fn dada_free_string(p: *mut c_char) {
    ffi_guard!((), {

        if !p.is_null() {
            unsafe {
                drop(CString::from_raw(p));
            }
        }
    })
}


/// 清空当前输入状态（拼音结果 + 九键数字串）。
#[no_mangle]
pub extern "C" fn dada_reset() {
    ffi_guard!((), {

        if let Some(g) = get_session() {
            g.lock().unwrap_or_else(|e| e.into_inner()).reset();
        }
    })
}


// ---- 全拼 ----

/// 全拼解码：输入完整/进行中字母串，返回最优组词（composition）。
#[no_mangle]
pub extern "C" fn dada_input_pinyin(input: *const c_char) -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        let s = unsafe { cstr_in(input) };
        cstr_out(match get_session() {
            Some(g) => g.lock().unwrap_or_else(|e| e.into_inner()).input_pinyin(&s),
            None => return std::ptr::null_mut(),
        })
    })
}


/// 取上一次 `dada_input_pinyin` 的候选词（`|` 分隔）。
#[no_mangle]
pub extern "C" fn dada_get_pinyin_candidates() -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        let items = get_session()
            .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()).pinyin_candidates())
            .unwrap_or_default();
        cstr_out(items.join("|"))
    })
}


/// 【哒哒输入法】候选词对应拼音注释（`|` 分隔，与候选顺序一致；无注释为空串）。
/// Windows 候选窗在 ShowComments 开启时调用，与安卓 JNI 共用同一份注释源。
#[no_mangle]
pub extern "C" fn dada_get_pinyin_comments() -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        let items = get_session()
            .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()).pinyin_candidates_with_comments())
            .unwrap_or_default();
        cstr_out(
            items
                .iter()
                .map(|(_, c)| c.clone())
                .collect::<Vec<_>>()
                .join("|"),
        )
    })
}


/// 【哒哒输入法】常用语：按触发文本精确查询（`|` 分隔，词频排序）。
/// 供 Windows 候选窗对符号键（如 @）做常用语触发；无匹配返回空串。
#[no_mangle]
pub extern "C" fn dada_query_phrases(code: *const c_char) -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        let s = unsafe { cstr_in(code) };
        let items = get_session()
            .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()).query_phrase_candidates(&s))
            .unwrap_or_default();
        cstr_out(items.join("|"))
    })
}


/// 组字区拼音显示（音节分词）：如 "wu hu qi fei"、进行中 "wo zhi d"。
/// 替代连续拼音串，与九键 T9 的 "ni hao" 显示一致。C++ 侧负责 `dada_free_string`。
#[no_mangle]
pub extern "C" fn dada_get_pinyin_preedit() -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        cstr_out(match get_session() {
            Some(g) => g.lock().unwrap_or_else(|e| e.into_inner()).pinyin_preedit(),
            None => String::new(),
        })
    })
}


/// 【哒哒输入法】"选前段候选、保留剩余拼音续打"：在最近一次全拼解码结果上，按所选
/// 汉字 `word` 计算未被消费的尾部拼音（如 "fangxing" 里选 "方" → "xing"）。无法判定
/// 或已全部消费则返回空串。仅在 C++ 端用 `input_pinyin` 送入解码后调用。
#[no_mangle]
pub extern "C" fn dada_input_pinyin_remaining(word: *const c_char) -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        let s = unsafe { cstr_in(word) };
        cstr_out(match get_session() {
            Some(g) => g.lock().unwrap_or_else(|e| e.into_inner()).pinyin_input_remaining(&s),
            None => String::new(),
        })
    })
}


// ---- 双拼 ----

/// 设置当前双拼方案（0..7：flypy/natural/abc/mspy/sogou/ziguang/ls17/shoudao）。
#[no_mangle]
pub extern "C" fn dada_set_double_pinyin_scheme(scheme: i32) {
    ffi_guard!((), {

        if let Some(g) = get_session() {
            g.lock().unwrap_or_else(|e| e.into_inner()).set_scheme(DoublePinyinScheme::from_i32(scheme));
        }
    })
}


/// 设置模糊拼音（bitmask，与 FuzzyConfig 字段序一致）：
/// bit0 z_zh, bit1 c_ch, bit2 s_sh, bit3 g_k, bit4 h_f, bit5 n_l, bit6 r_l,
/// bit7 an_ang, bit8 en_eng, bit9 in_ing, bit10 an_ai, bit11 eng_ong,
/// bit12 ian_iang, bit13 on_ong, bit14 uan_uang, bit15 un_ong,
/// bit16 un_iong, bit17 hui_fei, bit18 huang_wang。
/// 每次调用重建词典 fuzzy 映射（保留个人词库叠加）。
#[no_mangle]
pub extern "C" fn dada_set_fuzzy_config(bits: u32) {
    ffi_guard!((), {

        let cfg = FuzzyConfig {
            z_zh: bits & (1 << 0) != 0,
            c_ch: bits & (1 << 1) != 0,
            s_sh: bits & (1 << 2) != 0,
            g_k: bits & (1 << 3) != 0,
            h_f: bits & (1 << 4) != 0,
            n_l: bits & (1 << 5) != 0,
            r_l: bits & (1 << 6) != 0,
            an_ang: bits & (1 << 7) != 0,
            en_eng: bits & (1 << 8) != 0,
            in_ing: bits & (1 << 9) != 0,
            an_ai: bits & (1 << 10) != 0,
            eng_ong: bits & (1 << 11) != 0,
            ian_iang: bits & (1 << 12) != 0,
            on_ong: bits & (1 << 13) != 0,
            uan_uang: bits & (1 << 14) != 0,
            un_ong: bits & (1 << 15) != 0,
            un_iong: bits & (1 << 16) != 0,
            hui_fei: bits & (1 << 17) != 0,
            huang_wang: bits & (1 << 18) != 0,
        };
        if let Some(g) = get_session() {
            g.lock().unwrap_or_else(|e| e.into_inner()).set_fuzzy_config(cfg);
        }
    })
}


/// 双拼解码：把连续键码串（每 2 字符一音节）转为全拼后组词，返回最优组词。
#[no_mangle]
pub extern "C" fn dada_input_double_pinyin(input: *const c_char) -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        let s = unsafe { cstr_in(input) };
        cstr_out(match get_session() {
            Some(g) => g.lock().unwrap_or_else(|e| e.into_inner()).input_double_pinyin(&s),
            None => return std::ptr::null_mut(),
        })
    })
}


/// 双拼键码串展开成可读全拼（音节间 `'` 分隔），只展开不解码。
#[no_mangle]
pub extern "C" fn dada_double_pinyin_expand(input: *const c_char) -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        let s = unsafe { cstr_in(input) };
        let out = match get_session() {
            Some(g) => g.lock().unwrap_or_else(|e| e.into_inner()).double_pinyin_expand(&s),
            None => expand_double_pinyin(&s, DoublePinyinScheme::Flypy),
        };
        cstr_out(out)
    })
}


// ---- 笔画 ----

/// 笔画解码：输入 h/s/p/n/z（横竖撇捺折）序列，返回前缀匹配候选汉字（`|` 分隔）。
#[no_mangle]
pub extern "C" fn dada_input_stroke(input: *const c_char) -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        let s = unsafe { cstr_in(input) };
        let items = get_session()
            .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()).input_stroke(&s))
            .unwrap_or_default();
        cstr_out(items.join("|"))
    })
}


// ---- 五笔 86 ----

/// 五笔解码：输入 1~4 位字根码（a~y，z 为学习键），返回候选（`|` 分隔）。
/// 排序：精确码优先 → 短码优先 → 同长按词频。码不完整时走前缀匹配。
#[no_mangle]
pub extern "C" fn dada_input_wubi(input: *const c_char) -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        let s = unsafe { cstr_in(input) };
        let items = get_session()
            .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()).input_wubi(&s))
            .unwrap_or_default();
        cstr_out(items.join("|"))
    })
}


/// 该五笔码是否已满 4 码（UI 判断是否自动上屏唯一候选）。1 = 是，0 = 否。
#[no_mangle]
pub extern "C" fn dada_is_wubi_full_code(input: *const c_char) -> i32 {
    ffi_guard!(0, {

        let s = unsafe { cstr_in(input) };
        if ime_core::decoder::is_wubi_full_code(&s) {
            1
        } else {
            0
        }
    })
}


// ---- 英文 ----

/// 英文解码：直通输入 + 词表前缀匹配，返回候选词（`|` 分隔，首项为用户输入本身）。
#[no_mangle]
pub extern "C" fn dada_input_english(input: *const c_char) -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        let s = unsafe { cstr_in(input) };
        let items = get_session()
            .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()).input_english(&s))
            .unwrap_or_default();
        cstr_out(items.join("|"))
    })
}


// ---- 九键 T9 ----

/// 追加一个数字键（2~9），自动切分 + 整词候选。
/// 返回各切分位置的候选拼音（段内 `|` 分隔，段间 `\n` 分隔）。
#[no_mangle]
pub extern "C" fn dada_input_t9_digit(digit: *const c_char) -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        let d = unsafe { cstr_in(digit) };
        let ch = d.chars().next().unwrap_or('\0');
        cstr_out(match get_session() {
            Some(g) => join_segments_real(&g.lock().unwrap_or_else(|e| e.into_inner()).input_t9_digit(ch)),
            None => return std::ptr::null_mut(),
        })
    })
}


/// 九键退格：删掉当前数字串最后一位，重新切分。
#[no_mangle]
pub extern "C" fn dada_t9_backspace() -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        cstr_out(match get_session() {
            Some(g) => join_segments_real(&g.lock().unwrap_or_else(|e| e.into_inner()).t9_backspace()),
            None => return std::ptr::null_mut(),
        })
    })
}


/// 直接设置九键数字串（支持退格：上层维护数字串，删一位后整体回设）。
/// 自动切分并返回各切分位置的候选拼音（格式同 `dada_input_t9_digit`）。
#[no_mangle]
pub extern "C" fn dada_set_t9_pending(pending: *const c_char) -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        let p = unsafe { cstr_in(pending) };
        cstr_out(match get_session() {
            Some(g) => join_segments_real(&g.lock().unwrap_or_else(|e| e.into_inner()).set_t9_pending(&p)),
            None => return std::ptr::null_mut(),
        })
    })
}


/// 当前九键输入的候选汉字：整词候选在前，单字候选在后。
#[no_mangle]
pub extern "C" fn dada_get_t9_chars() -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        let items = get_session()
            .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()).get_t9_chars())
            .unwrap_or_default();
        cstr_out(items.join("|"))
    })
}


/// 当前九键输入的整词候选（`|` 分隔，如 ni+hao -> 你好）。
#[no_mangle]
pub extern "C" fn dada_get_t9_words() -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        let words = get_session()
            .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()).get_t9_words())
            .unwrap_or_default();
        cstr_out(words.join("|"))
    })
}


/// 当前九键输入的顶部拼音串（如 "ni hao"）。显示时把空格换成撇号。
#[no_mangle]
pub extern "C" fn dada_get_t9_composition() -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        let comp = get_session()
            .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()).get_t9_composition())
            .unwrap_or_default();
        cstr_out(comp)
    })
}


/// 每段候选拼音（active 排首，其余字母序），段内 `|` 分隔、段间 `\n` 分隔。
#[no_mangle]
pub extern "C" fn dada_get_t9_syllables() -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        cstr_out(match get_session() {
            Some(g) => join_segments_real(&g.lock().unwrap_or_else(|e| e.into_inner()).get_t9_syllables()),
            None => return std::ptr::null_mut(),
        })
    })
}


/// 当前九键进行中尾音节的候选首字母（`|` 分隔），无进行中则为空。
#[no_mangle]
pub extern "C" fn dada_get_t9_pending_alts() -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        let items = get_session()
            .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()).get_t9_pending_alts())
            .unwrap_or_default();
        cstr_out(items.join("|"))
    })
}


/// 歧义修正：以 `\n` 分隔的强制拼音串（每段一个，空串=自动）重新解码。
#[no_mangle]
pub extern "C" fn dada_set_t9_forced(forced: *const c_char) {
    ffi_guard!((), {

        let f = unsafe { cstr_in(forced) };
        let forced_vec: Vec<String> = if f.is_empty() {
            Vec::new()
        } else {
            f.split('\n').map(|s| s.to_string()).collect()
        };
        if let Some(g) = get_session() {
            g.lock().unwrap_or_else(|e| e.into_inner()).set_t9_forced(&forced_vec);
        }
    })
}


/// 返回当前九键强制拼音串（`\n` 分隔），供上层同步 t9Forced 状态。
#[no_mangle]
pub extern "C" fn dada_get_t9_forced() -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        let f = get_session()
            .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()).get_t9_forced().join("\n"))
            .unwrap_or_default();
        cstr_out(f)
    })
}


/// 左侧栏【逐段额外可选读音】：每段 "拼音:覆盖键数" 以 `|` 分隔，段间 `\n` 分隔。
#[no_mangle]
pub extern "C" fn dada_get_t9_seg_extra() -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        let items = get_session()
            .map(|g| {
                g.lock()
                    .unwrap()
                    .get_t9_seg_extra()
                    .iter()
                    .map(|ex| {
                        ex.iter()
                            .map(|(syl, len)| format!("{}:{}", syl, len))
                            .collect::<Vec<_>>()
                            .join("|")
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        cstr_out(items)
    })
}


/// 左栏点选某段的【额外读音】（短音/单字母，键数 != 段长）：把整串按该读音重切分。
#[no_mangle]
pub extern "C" fn dada_t9_select_seg_option(seg: i32, pinyin: *const c_char) {
    ffi_guard!((), {

        let p = unsafe { cstr_in(pinyin) };
        if let Some(g) = get_session() {
            g.lock().unwrap_or_else(|e| e.into_inner()).t9_select_seg_option(seg as usize, &p);
        }
    })
}


/// 九键【逐字组词】：消费当前数字串的第一个完整音节（把对应汉字上屏），
/// 保留剩余音节继续组词。返回 1=成功消费（仍有剩余音节）；0=无可消费或仍有进行中音节。
#[no_mangle]
pub extern "C" fn dada_consume_t9_first_syllable() -> i32 {
    ffi_guard!(0, {

        match get_session() {
            Some(g) => {
                if g.lock().unwrap_or_else(|e| e.into_inner()).consume_t9_first_syllable() {
                    1
                } else {
                    0
                }
            }
            None => 0,
        }
    })
}


/// 九键【灵活组词】：提交一个多音节候选词，只消费该词对应的前 N 个音节，保留剩余音节。
/// 返回 1=成功消费；0=词典无此词或音节不足。
#[no_mangle]
pub extern "C" fn dada_consume_t9_word(word: *const c_char) -> i32 {
    ffi_guard!(0, {

        let w = unsafe { cstr_in(word) };
        match get_session() {
            Some(g) => {
                if g.lock().unwrap_or_else(|e| e.into_inner()).consume_t9_word(&w) {
                    1
                } else {
                    0
                }
            }
            None => 0,
        }
    })
}


// ---- 个人词库 / 自学习 ----

/// 加载个人词库文件并叠加进工作词典（持久化文件路径：app 私有目录下 user_dict.txt）。
/// 返回 1=成功；0=路径为空或会话未初始化。
#[no_mangle]
pub extern "C" fn dada_load_user_dict(path: *const c_char) -> i32 {
    ffi_guard!(0, {

        let p = unsafe { cstr_in(path) };
        if p.is_empty() {
            log::warn!("[dada-win] load_user_dict: empty path");
            return 0;
        }
        match get_session() {
            Some(g) => {
                let mut s = g.lock().unwrap_or_else(|e| e.into_inner());
                s.load_user_dict(&p);
                s.save_user_dict(); // 首次会落盘一份空/已存在的记录文件
                log::info!("[dada-win] load_user_dict path={} applied", p);
                1
            }
            None => 0,
        }
    })
}


/// 保存个人词库到已记录的路径。返回 1=已记录路径并保存；0=未设置路径或会话未初始化。
#[no_mangle]
pub extern "C" fn dada_save_user_dict() -> i32 {
    ffi_guard!(0, {

        match get_session() {
            Some(g) => {
                let s = g.lock().unwrap_or_else(|e| e.into_inner());
                if s.user_dict_path.is_some() {
                    s.save_user_dict();
                    return 1;
                }
                0
            }
            None => 0,
        }
    })
}


/// 热重载个人词库：从磁盘重新读取并叠加进工作词典（跨端合并落盘后刷新用）。
/// 返回 1=成功；0=会话未初始化。
#[no_mangle]
pub extern "C" fn dada_reload_user_dict() -> i32 {
    ffi_guard!(0, {

        match get_session() {
            Some(g) => {
                let mut s = g.lock().unwrap_or_else(|e| e.into_inner());
                s.reload_user_dict();
                log::info!("[dada-win] reload_user_dict applied");
                1
            }
            None => 0,
        }
    })
}


/// 记录一次用户选择并立即生效（叠加进工作词典）+ 落盘。
/// `mode`: 0=全拼/双拼, 1=九键；`key` 对应 lookup key（全拼去空格拼音 / 九键数字串）；
/// `pinyin_spaced` 仅全拼需要（带空格拼音），可传空串。
#[no_mangle]
pub extern "C" fn dada_record_user_choice(mode: i32, key: *const c_char,
                                          word: *const c_char,
                                          pinyin_spaced: *const c_char) {
    ffi_guard!((), {

        if key.is_null() || word.is_null() {
            return;
        }
        let k = unsafe { cstr_in(key) };
        let w = unsafe { cstr_in(word) };
        let p = unsafe { cstr_in(pinyin_spaced) };
        if k.is_empty() || w.is_empty() {
            return;
        }
        if let Some(g) = get_session() {
            let mut s = g.lock().unwrap_or_else(|e| e.into_inner());
            s.record_user_choice(mode as u8, &k, &w, &p);
            s.save_user_dict();
            log::info!("[dada-win] record_user_choice mode={} key={} word={}", mode, k, w);
        }
    })
}


// ---- 简繁转换（纯函数，不依赖会话） ----

/// 简体 → 繁体（词级优先 + 字符级兜底）。
#[no_mangle]
pub extern "C" fn dada_s2t(text: *const c_char) -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        let s = unsafe { cstr_in(text) };
        cstr_out(ime_core::decoder::s2t(&s))
    })
}


/// 繁体 → 简体（字符级）。
#[no_mangle]
pub extern "C" fn dada_t2s(text: *const c_char) -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        let s = unsafe { cstr_in(text) };
        cstr_out(ime_core::decoder::t2s(&s))
    })
}


// ---- 快捷翻译（纯函数，内置常用中英词典） ----

/// 中文 → 英文翻译（整词精确匹配，未命中返回空串）。
#[no_mangle]
pub extern "C" fn dada_translate_zh_en(text: *const c_char) -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        let s = unsafe { cstr_in(text) };
        cstr_out(ime_core::decoder::zh_to_en(&s).unwrap_or_default())
    })
}


/// 英文 → 中文翻译（小写归一精确匹配，未命中返回空串）。
#[no_mangle]
pub extern "C" fn dada_translate_en_zh(text: *const c_char) -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        let s = unsafe { cstr_in(text) };
        cstr_out(ime_core::decoder::en_to_zh(&s).unwrap_or_default())
    })
}


/// 本地多语言翻译（中文 → 目标语言本地词典，不联网）：
/// text=中文词、tgt=目标语言（en/ja/ko/ru/ug/bo/fr/de/es）。未命中返回空串。
#[no_mangle]
pub extern "C" fn dada_translate_local(text: *const c_char, tgt: *const c_char) -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        let s = unsafe { cstr_in(text) };
        let g = unsafe { cstr_in(tgt) };
        cstr_out(ime_core::decoder::translate::translate_local(&s, &g).unwrap_or_default())
    })
}

/// 在线翻译（多语言，MyMemory/Google gtx）：text 原文、src 源语言（"auto"=自动检测）、
/// tgt 目标语言（zh-CN/en/ja/ko/ru/ug/bo/fr/de/es）。成功返回译文，失败返回空串。
/// 多语言词库转写（日/维/藏）：text=拉丁转写，lang=ja/ug/bo，返回 | 分隔候选；其他语言返回空。
#[no_mangle]
pub extern "C" fn dada_multilang_input(text: *const c_char, lang: *const c_char) -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        let s = unsafe { cstr_in(text) };
        let l = unsafe { cstr_in(lang) };
        cstr_out(ime_core::decoder::multilang::multilang_input(&s, &l))
    })
}


/// 阻塞式（内部 reqwest blocking），供服务端候选直翻在后台线程调用。
#[no_mangle]
pub extern "C" fn dada_translate_online(
    text: *const c_char,
    src: *const c_char,
    tgt: *const c_char,
) -> *mut c_char {
    ffi_guard!(std::ptr::null_mut(), {

        let t = unsafe { cstr_in(text) };
        let s = unsafe { cstr_in(src) };
        let g = unsafe { cstr_in(tgt) };
        let out = ime_core::decoder::translate::translate_online(&t, &s, &g).unwrap_or_default();
        cstr_out(out)
    })
}
