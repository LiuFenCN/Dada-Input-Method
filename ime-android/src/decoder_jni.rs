//! 解码核心 JNI 桥（Android）：替换 Rime 的解码层
//!
//! Java 类：`com.dadashurufa.ime.DecoderNative`
//!
//! 解码逻辑全部在 `ime_core::decoder::session`（Rust，平台中立），本文件只做
//! JNI 编组（Java `String`/`String[]` <-> Rust `String`/`Vec`）并委托共享会话，
//! 不再持有任何解码/状态机逻辑（M0：与 Windows C-ABI 共用同一份，避免漂移）。
//! 全局 `SESSION` 保存唯一的 `DecoderSession`，跨 JNI 调用保持存活。

use jni::objects::{JClass, JObject, JString};
use jni::sys::{jarray, jboolean, jint, jstring, JNI_FALSE, JNI_TRUE};
use jni::JNIEnv;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use ime_core::decoder::{
    DecoderSession, Dict, DoublePinyinScheme, expand_double_pinyin, FuzzyConfig, UserDictEntry,
};

/// 【哒哒输入法】安卓单键热路径候选上限。
/// 解码核心（Windows 共用）会为多音节整串/分词层生成几百条候选（实测可达 600+），
/// 每条都要在主线程经 JNI 转成 Java String（NewStringUTF + 建数组），逐键复制到
/// Kotlin 是"安卓打字卡顿"的主因之一。此处只对【安卓侧】在编组前截断：既保住
/// 前 100 条常用候选（正常翻选完全够用），又把单键 JNI 转换开销砍到 ~1/6。
/// Windows 不走 JNI，完全不受影响。
const MAX_CAND: usize = 100;

/// 全局单例（输入法单用户，进程内一个会话足够）
static SESSION: OnceLock<Mutex<DecoderSession>> = OnceLock::new();

fn get_session() -> Option<&'static Mutex<DecoderSession>> {
    SESSION.get()
}

fn jstr(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s).map(|x| x.into()).unwrap_or_default()
}

/// 把 &[String] 编组为 Java String[]
fn to_jstring_array(env: &mut JNIEnv, items: &[String]) -> jarray {
    let cls = match env.find_class("java/lang/String") {
        Ok(c) => c,
        Err(_) => return std::ptr::null_mut(),
    };
    let arr = match env.new_object_array(items.len() as i32, cls, JObject::null()) {
        Ok(a) => a,
        Err(_) => return std::ptr::null_mut(),
    };
    for (i, s) in items.iter().enumerate() {
        let js = match env.new_string(s) {
            Ok(j) => j,
            Err(_) => continue,
        };
        let _ = env.set_object_array_element(&arr, i as i32, js);
    }
    arr.into_raw()
}

/// Java: DecoderNative.init(cnDictsDir: String): Boolean
///
/// `cnDictsDir` 是包含 `8105.dict.yaml` / `base.dict.yaml` 等的目录
/// （安卓端首启从 assets 拷到 data 目录后传入）。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_init(
    mut env: JNIEnv,
    _class: JClass,
    dict_dir: JString,
) -> jboolean {
    let dir: String = jstr(&mut env, &dict_dir);
    log::info!("[DecoderJNI] init dict_dir={}", dir);
    let dict = Dict::from_rime_dict_dir(Path::new(&dir));
    if dict.char_by_syll.is_empty() {
        log::error!("[DecoderJNI] dict empty (check path): {}", dir);
        return JNI_FALSE;
    }
    let mut session = DecoderSession::new(dict);
    session.set_dict_dir(&dir);
    // 默认开启全部模糊拼音（与微信输入法默认体验对齐；后续可通过 setFuzzyConfig 动态关闭）。
    session.set_fuzzy_config(FuzzyConfig::all());
    match SESSION.set(Mutex::new(session)) {
        Ok(()) => {
            log::info!("[DecoderJNI] init ok");
            JNI_TRUE
        }
        Err(_) => JNI_TRUE, // 已初始化，视为成功（幂等）
    }
}

/// Java: DecoderNative.inputPinyin(input: String): String
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_inputPinyin(
    mut env: JNIEnv,
    _class: JClass,
    input: JString,
) -> jstring {
    let s = jstr(&mut env, &input);
    let composition = match get_session() {
        Some(g) => g.lock().unwrap().input_pinyin(&s),
        None => return std::ptr::null_mut(),
    };
    env.new_string(&composition)
        .map(|x| x.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

/// Java: DecoderNative.getPinyinCandidates(): String[]
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_getPinyinCandidates(
    mut env: JNIEnv,
    _class: JClass,
) -> jarray {
    let items = get_session()
        .map(|g| g.lock().unwrap().pinyin_candidates())
        .unwrap_or_default();
    // 【哒哒输入法】候选截断：见 MAX_CAND 注释（安卓单键热路径性能）。
    let items: Vec<String> = items.into_iter().take(MAX_CAND).collect();
    to_jstring_array(&mut env, &items)
}

/// Java: DecoderNative.setDoublePinyinScheme(scheme: Int): void
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_setDoublePinyinScheme(
    _env: JNIEnv,
    _class: JClass,
    scheme: i32,
) {
    if let Some(g) = get_session() {
        g.lock().unwrap().set_scheme(DoublePinyinScheme::from_i32(scheme));
    }
}

/// Java: DecoderNative.inputDoublePinyin(input: String): String
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_inputDoublePinyin(
    mut env: JNIEnv,
    _class: JClass,
    input: JString,
) -> jstring {
    let s = jstr(&mut env, &input);
    let composition = match get_session() {
        Some(g) => g.lock().unwrap().input_double_pinyin(&s),
        None => return std::ptr::null_mut(),
    };
    env.new_string(&composition)
        .map(|x| x.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

/// Java: DecoderNative.doublePinyinExpand(input: String): String
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_doublePinyinExpand(
    mut env: JNIEnv,
    _class: JClass,
    input: JString,
) -> jstring {
    let s = jstr(&mut env, &input);
    let out = match get_session() {
        Some(g) => g.lock().unwrap().double_pinyin_expand(&s),
        None => expand_double_pinyin(&s, DoublePinyinScheme::Flypy),
    };
    env.new_string(&out)
        .map(|x| x.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

/// Java: DecoderNative.inputStroke(input: String): String[]
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_inputStroke(
    mut env: JNIEnv,
    _class: JClass,
    input: JString,
) -> jarray {
    let s = jstr(&mut env, &input);
    let items = get_session()
        .map(|g| g.lock().unwrap().input_stroke(&s))
        .unwrap_or_default();
    // 【哒哒输入法】候选截断：见 MAX_CAND 注释（安卓单键热路径性能）。
    let items: Vec<String> = items.into_iter().take(MAX_CAND).collect();
    to_jstring_array(&mut env, &items)
}

/// Java: DecoderNative.inputEnglish(input: String): String[]
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_inputEnglish(
    mut env: JNIEnv,
    _class: JClass,
    input: JString,
) -> jarray {
    let s = jstr(&mut env, &input);
    let items = get_session()
        .map(|g| g.lock().unwrap().input_english(&s))
        .unwrap_or_default();
    to_jstring_array(&mut env, &items)
}

/// Java: DecoderNative.inputT9Digit(digit: String): String[]
///
/// 九键追加一个数字键，自动切分 + 整词候选。返回各切分位置候选拼音（扁平化，拼音栏）。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_inputT9Digit(
    mut env: JNIEnv,
    _class: JClass,
    digit: JString,
) -> jarray {
    let d = jstr(&mut env, &digit);
    let ch = d.chars().next().unwrap_or('\0');
    let sylls: Vec<String> = match get_session() {
        Some(g) => g
            .lock()
            .unwrap()
            .input_t9_digit(ch)
            .into_iter()
            .flatten()
            .collect(),
        None => return std::ptr::null_mut(),
    };
    to_jstring_array(&mut env, &sylls)
}

/// Java: DecoderNative.appendT9Digit(digit: String): String[]
///
/// 九键追加一个数字键（保留已选拼音 forced，仅延伸进行中音节）。返回各段拼音（段内 `|` 分隔）。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_appendT9Digit(
    mut env: JNIEnv,
    _class: JClass,
    digit: JString,
) -> jarray {
    let d = jstr(&mut env, &digit);
    let ch = d.chars().next().unwrap_or('\0');
    let sylls: Vec<String> = match get_session() {
        Some(g) => g
            .lock()
            .unwrap()
            .append_t9_digit(ch)
            .iter()
            .map(|s| s.join("|"))
            .collect(),
        None => return std::ptr::null_mut(),
    };
    to_jstring_array(&mut env, &sylls)
}

/// Java: DecoderNative.setT9Pending(pending: String): String[]
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_setT9Pending(
    mut env: JNIEnv,
    _class: JClass,
    pending: JString,
) -> jarray {
    let p = jstr(&mut env, &pending);
    let sylls: Vec<String> = match get_session() {
        Some(g) => g
            .lock()
            .unwrap()
            .set_t9_pending(&p)
            .into_iter()
            .flatten()
            .collect(),
        None => return std::ptr::null_mut(),
    };
    to_jstring_array(&mut env, &sylls)
}

/// Java: DecoderNative.getT9Chars(): String[]
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_getT9Chars(
    mut env: JNIEnv,
    _class: JClass,
) -> jarray {
    let items = get_session()
        .map(|g| g.lock().unwrap().get_t9_chars())
        .unwrap_or_default();
    // 【哒哒输入法】候选截断：见 MAX_CAND 注释（安卓单键热路径性能）。
    let items: Vec<String> = items.into_iter().take(MAX_CAND).collect();
    to_jstring_array(&mut env, &items)
}

/// Java: DecoderNative.getT9Composition(): String
///
/// 顶部拼音串（空格已替换为撇号，如 "ni'hao"），供候选栏拼音行显示。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_getT9Composition(
    env: JNIEnv,
    _class: JClass,
) -> jstring {
    let comp = get_session()
        .map(|g| g.lock().unwrap().get_t9_composition().replace(' ', "'"))
        .unwrap_or_default();
    env.new_string(&comp)
        .map(|x| x.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

/// Java: DecoderNative.getT9Syllables(): String[]
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_getT9Syllables(
    mut env: JNIEnv,
    _class: JClass,
) -> jarray {
    let items: Vec<String> = get_session()
        .map(|g| {
            g.lock()
                .unwrap()
                .get_t9_syllables()
                .iter()
                .map(|s| s.join("|"))
                .collect()
        })
        .unwrap_or_default();
    to_jstring_array(&mut env, &items)
}

/// Java: DecoderNative.getT9PendingAlts(): String[]
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_getT9PendingAlts(
    mut env: JNIEnv,
    _class: JClass,
) -> jarray {
    let items = get_session()
        .map(|g| g.lock().unwrap().get_t9_pending_alts())
        .unwrap_or_default();
    to_jstring_array(&mut env, &items)
}

/// Java: DecoderNative.setT9Forced(forced: String): void
///
/// 歧义修正：以 '|' 分隔的强制拼音串（每段一个，空串=自动）重新解码。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_setT9Forced(
    mut env: JNIEnv,
    _class: JClass,
    forced: JString,
) {
    let f = jstr(&mut env, &forced);
    let forced_vec: Vec<String> = if f.is_empty() {
        Vec::new()
    } else {
        f.split('|').map(|s| s.to_string()).collect()
    };
    if let Some(g) = get_session() {
        g.lock().unwrap().set_t9_forced(&forced_vec);
    }
}

/// Java: DecoderNative.getT9SegExtra(): String[]
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_getT9SegExtra(
    mut env: JNIEnv,
    _class: JClass,
) -> jarray {
    let items: Vec<String> = get_session()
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
                .collect()
        })
        .unwrap_or_default();
    to_jstring_array(&mut env, &items)
}

/// Java: DecoderNative.t9SelectSegOption(segment: Int, pinyin: String): void
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_t9SelectSegOption(
    mut env: JNIEnv,
    _class: JClass,
    segment: i32,
    pinyin: JString,
) {
    let p = jstr(&mut env, &pinyin);
    if let Some(g) = get_session() {
        g.lock().unwrap().t9_select_seg_option(segment as usize, &p);
    }
}

/// Java: DecoderNative.selectT9Syllable(syll: String): void
///
/// 歧义修正（预留）：当前九键通过整词候选已覆盖不同拼音组合（如 ni+hao / mi+hao），
/// 用户直接点不同整词候选即可，无需单独切音节。保留接口以便后续支持"上滑数字键切音"。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_selectT9Syllable(
    mut env: JNIEnv,
    _class: JClass,
    syll: JString,
) {
    let _s = jstr(&mut env, &syll);
    // 预留：歧义修正。当前实现由整词候选覆盖，此处为空。
}

/// Java: DecoderNative.consumeT9FirstSyllable(): Boolean
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_consumeT9FirstSyllable(
    _env: JNIEnv,
    _class: JClass,
) -> jboolean {
    match get_session() {
        Some(g) => {
            if g.lock().unwrap().consume_t9_first_syllable() {
                JNI_TRUE
            } else {
                JNI_FALSE
            }
        }
        None => JNI_FALSE,
    }
}

/// Java: DecoderNative.getT9Forced(): String
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_getT9Forced(
    env: JNIEnv,
    _class: JClass,
) -> jstring {
    let f = get_session()
        .map(|g| g.lock().unwrap().get_t9_forced().join("|"))
        .unwrap_or_default();
    env.new_string(&f)
        .map(|x| x.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

/// Java: DecoderNative.getT9Digits(): String
///
/// 返回当前九键数字串（已消费音节被裁掉后的剩余部分）。
/// 供 Kotlin 侧 `pendingDigits` 镜像在"逐字组词消费"后重新对齐。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_getT9Digits(
    env: JNIEnv,
    _class: JClass,
) -> jstring {
    let d = get_session()
        .map(|g| g.lock().unwrap().get_t9_digits())
        .unwrap_or_default();
    env.new_string(&d)
        .map(|x| x.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

/// Java: DecoderNative.consumeT9Word(word: String): Boolean
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_consumeT9Word(
    mut env: JNIEnv,
    _class: JClass,
    word: JString,
) -> jboolean {
    let w = jstr(&mut env, &word);
    match get_session() {
        Some(g) => {
            if g.lock().unwrap().consume_t9_word(&w) {
                JNI_TRUE
            } else {
                JNI_FALSE
            }
        }
        None => JNI_FALSE,
    }
}

/// Java: DecoderNative.getT9Words(): String[]
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_getT9Words(
    mut env: JNIEnv,
    _class: JClass,
) -> jarray {
    let words = get_session()
        .map(|g| g.lock().unwrap().get_t9_words())
        .unwrap_or_default();
    // 【哒哒输入法】候选截断：见 MAX_CAND 注释（安卓单键热路径性能）。
    let words: Vec<String> = words.into_iter().take(MAX_CAND).collect();
    to_jstring_array(&mut env, &words)
}

/// Java: DecoderNative.reset(): void
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_reset(
    _env: JNIEnv,
    _class: JClass,
) {
    if let Some(g) = get_session() {
        g.lock().unwrap().reset();
    }
}

/// Java: DecoderNative.initUserDict(path: String): void
///
/// 设置个人词库文件路径并加载（Kotlin 传入 app 私有目录下的 user_dict.txt）。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_initUserDict(
    mut env: JNIEnv,
    _class: JClass,
    path: JString,
) {
    let p = jstr(&mut env, &path);
    if let Some(g) = get_session() {
        g.lock().unwrap().load_user_dict(&p);
    }
}

/// 访问解码会话（共享：供 lib.rs 的词库同步轮询读取/合并，跨模块不持有所有权）。
pub(crate) fn access_session<R>(f: impl FnOnce(&DecoderSession) -> R) -> Option<R> {
    let g = SESSION.get()?;
    let s = g.lock().unwrap();
    Some(f(&s))
}

/// 可变访问解码会话（词库合并/重载需要 &mut）。
pub(crate) fn access_session_mut<R>(f: impl FnOnce(&mut DecoderSession) -> R) -> Option<R> {
    let g = SESSION.get()?;
    let mut s = g.lock().unwrap();
    Some(f(&mut s))
}

/// Java: DecoderNative.userDictSnapshot(): String
///
/// 返回当前个人词库全量快照（JSON 数组：UserDictEntry 列表），供跨端同步广播。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_userDictSnapshot(
    mut env: JNIEnv,
    _class: JClass,
) -> jstring {
    let json = access_session(|s| {
        let entries = s.user_dict_snapshot();
        serde_json::to_string(&entries).unwrap_or_else(|_| "[]".to_string())
    })
    .unwrap_or_else(|| "[]".to_string());
    env.new_string(&json)
        .map(|x| x.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

/// Java: DecoderNative.mergeUserDictEntries(json: String): int
///
/// 双向对等合并对端词库快照（JSON 数组：UserDictEntry 列表），返回发生变更的条目数。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_mergeUserDictEntries(
    mut env: JNIEnv,
    _class: JClass,
    json: JString,
) -> jint {
    let text = jstr(&mut env, &json);
    let entries: Vec<UserDictEntry> = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(_) => return 0,
    };
    access_session_mut(|s| s.merge_user_dict_entries(&entries) as jint).unwrap_or(0)
}

/// Java: DecoderNative.recordUserChoice(mode: Int, key: String, word: String, pinyin: String): void
///
/// 记录一次用户选择（自学习）。`mode`: 0=全拼/双拼, 1=九键；`key` 为 lookup key
/// （全拼去空格拼音 / 九键数字串）；`pinyin` 仅全拼需要（带空格拼音）。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_recordUserChoice(
    mut env: JNIEnv,
    _class: JClass,
    mode: i32,
    key: JString,
    word: JString,
    pinyin: JString,
) {
    let k = jstr(&mut env, &key);
    let w = jstr(&mut env, &word);
    let py = jstr(&mut env, &pinyin);
    if let Some(g) = get_session() {
        g.lock().unwrap().record_user_choice(mode as u8, &k, &w, &py);
    }
}

/// Java: DecoderNative.saveUserDict(): void
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_saveUserDict(
    _env: JNIEnv,
    _class: JClass,
) {
    if let Some(g) = get_session() {
        g.lock().unwrap().save_user_dict();
    }
}

/// Java: DecoderNative.resetUserDict(): void
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_resetUserDict(
    _env: JNIEnv,
    _class: JClass,
) {
    if let Some(g) = get_session() {
        g.lock().unwrap().reset_user_dict();
    }
}

/// Java: DecoderNative.importRimeDict(path: String): Int
///
/// 运行时导入 rime 标准 `词\t拼音\t权重` 词库，合并进当前索引。返回新增词条数（失败 -1）。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_importRimeDict(
    mut env: JNIEnv,
    _class: JClass,
    path: JString,
) -> i32 {
    let p = jstr(&mut env, &path);
    get_session()
        .map(|g| g.lock().unwrap().import_rime_dict(&p) as i32)
        .unwrap_or(-1)
}

/// Java: DecoderNative.setFuzzyConfig(mask: Int): void
///
/// 按位开启/关闭模糊拼音规则。位定义与 `FuzzyConfig` 字段顺序一致：
/// bit0=z_zh, bit1=c_ch, bit2=s_sh, bit3=g_k, bit4=h_f, bit5=n_l, bit6=r_l,
/// bit7=an_ang, bit8=en_eng, bit9=in_ing, bit10=an_ai, bit11=eng_ong,
/// bit12=ian_iang, bit13=on_ong, bit14=uan_uang, bit15=un_ong, bit16=un_iong,
/// bit17=hui_fei, bit18=huang_wang。
/// mask=0 关闭全部；mask=(1<<19)-1 开启全部。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_setFuzzyConfig(
    _env: JNIEnv,
    _class: JClass,
    mask: i32,
) {
    let m = mask as u32;
    let cfg = FuzzyConfig {
        z_zh: (m & (1 << 0)) != 0,
        c_ch: (m & (1 << 1)) != 0,
        s_sh: (m & (1 << 2)) != 0,
        g_k: (m & (1 << 3)) != 0,
        h_f: (m & (1 << 4)) != 0,
        n_l: (m & (1 << 5)) != 0,
        r_l: (m & (1 << 6)) != 0,
        an_ang: (m & (1 << 7)) != 0,
        en_eng: (m & (1 << 8)) != 0,
        in_ing: (m & (1 << 9)) != 0,
        an_ai: (m & (1 << 10)) != 0,
        eng_ong: (m & (1 << 11)) != 0,
        ian_iang: (m & (1 << 12)) != 0,
        on_ong: (m & (1 << 13)) != 0,
        uan_uang: (m & (1 << 14)) != 0,
        un_ong: (m & (1 << 15)) != 0,
        un_iong: (m & (1 << 16)) != 0,
        hui_fei: (m & (1 << 17)) != 0,
        huang_wang: (m & (1 << 18)) != 0,
    };
    if let Some(g) = get_session() {
        g.lock().unwrap().set_fuzzy_config(cfg);
    }
}
