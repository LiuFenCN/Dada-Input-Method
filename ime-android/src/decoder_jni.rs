//! 解码核心 JNI 桥（Android）：替换 Rime 的解码层
//!
//! Java 类：`com.dadashurufa.ime.DecoderNative`
//!
//! 解码逻辑全部在 `ime_core::decoder::session`（Rust，平台中立），本文件只做
//! JNI 编组（Java `String`/`String[]` <-> Rust `String`/`Vec`）并委托共享会话，
//! 不再持有任何解码/状态机逻辑（M0：与 Windows C-ABI 共用同一份，避免漂移）。
//! 全局 `SESSION` 保存唯一的 `DecoderSession`，跨 JNI 调用保持存活。

use jni::objects::{JByteArray, JClass, JIntArray, JObject, JString};
use jni::sys::{jarray, jboolean, jint, jstring, JNI_FALSE, JNI_TRUE};
use jni::JNIEnv;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use ime_core::decoder::{
    DecoderSession, Dict, DoublePinyinScheme, expand_double_pinyin, FuzzyConfig, UserDictEntry,
};
use ime_core::decoder::handwriting::{HwTemplates, TEMPLATE_AUG};
use ime_core::decoder::hw_nn::HwNet;

/// 【P0】跨 FFI 边界的 panic 防护。
///
/// 为什么必须有：`extern "system"` 函数一旦让 unwind 越过边界，Rust 会直接 abort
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
                log::error!("[DecoderJNI] FFI panic caught at boundary: {}", msg);
                $default
            }
        }
    };
}


/// 【部署取证】自研解码核版本串 —— 每次改动核心必须递增。
///
/// 与 Windows 侧 `dada-tsf/src/tsf.rs::DLL_VERSION` 同一做法：**每次部署必须能
/// 证明"跑的是哪一版"**。踩过的坑：「部署了」≠「测到了」——只看到"文件已更新"
/// 或"端口能连上"都不足以证明新代码在跑（Windows 侧曾因旧进程占端口、新进程按
/// 守卫自杀，连续两轮都在测旧代码，得出"修复无效"的错误结论）。
///
/// 校验三处（都应 grep 到同一串）：
///   1. 构建产物 `target/aarch64-linux-android/release/libime_android.so`
///   2. APK 内 `lib/arm64-v8a/libime_android.so`
///   3. 运行时 `adb logcat -s DadashurufaIME`（init 日志会打印）
pub const CORE_VERSION: &str = "core-2026-11-12-t9-compose-py2";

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

/// 【PC → 安卓 移植】生僻字词库（`core_rare.dict`）**后台**加载。
///
/// `Dict::from_rime_dict_dir()` 只读 `core.dict`（常用层）。生僻词那 45.7 万条在
/// `core_rare.dict` 里，不加载则生僻词全部打不出 —— PC 端当初拆分词库时也补了这一步
/// （对照 `src/bin/dada_engine.rs::spawn_rare_loader`）。
///
/// 分块解析、**每块之间释放会话锁**：整表同步解析需 1.3~1.8s，压在主线程会让首启卡住；
/// 分块后按键请求可穿插，最坏只给某次按键加约 40ms。
fn spawn_rare_loader(dir: String) {
    std::thread::spawn(move || {
        let path = Path::new(&dir).join("core_rare.dict");
        let content = match std::fs::read_to_string(&path) {
            Ok(c) => c,
            Err(_) => {
                log::info!("[DecoderJNI] 未发现 core_rare.dict，生僻字词库跳过");
                return;
            }
        };
        let t0 = std::time::Instant::now();
        // 取词池反查索引（短暂持锁）；parse_dict_lines 靠它做 O(1) 入池
        let mut idx = match get_session() {
            Some(g) => match g.lock() {
                Ok(s) => s.dict.word_pool_index(),
                Err(_) => return,
            },
            None => return,
        };
        let lines: Vec<&str> = content.lines().collect();
        let total = lines.len();
        const CHUNK_LINES: usize = 20_000;
        for chunk in lines.chunks(CHUNK_LINES) {
            let mut block = String::with_capacity(chunk.iter().map(|l| l.len() + 1).sum());
            for l in chunk {
                block.push_str(l);
                block.push('\n');
            }
            {
                let mut g = match get_session() {
                    Some(g) => g,
                    None => return,
                };
                if let Ok(mut s) = g.lock() {
                    ime_core::decoder::dict::parse_dict_lines(&mut s.dict, &mut idx, &block);
                }
            } // 立即释放锁：按键请求可穿插
            // 【按键跟手】块间让出 CPU 给按键。原先只 sleep 1ms，后台线程几乎独占一核，
            // 真机上表现为打字偶发卡顿（按键耗时 P90 71ms、最坏 666ms）。
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
        // 【按键跟手】`reap_after_append` 要对几十万条的表做 sort+truncate，**全程持锁**，
        // 若正好撞上打字，那一次按键会被阻塞到几百毫秒（上面的长尾由此而来）。
        // 这里先让出一下，尽量让它落在用户还没开始打字的空窗期。
        std::thread::sleep(std::time::Duration::from_millis(120));
        // 追加后必须重新排序，否则生僻词按文件顺序排、词频权重不生效
        if let Some(g) = get_session() {
            if let Ok(mut s) = g.lock() {
                let t_reap = std::time::Instant::now();
                s.dict.reap_after_append();
                log::info!("[DecoderJNI] 生僻库 reap_after_append = {:?}", t_reap.elapsed());
            }
        }
        log::info!(
            "[DecoderJNI] 生僻字词库后台加载完成: {} 行, 耗时 {:?}",
            total,
            t0.elapsed()
        );
    });
}

fn jstr(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s).map(|x| x.into()).unwrap_or_default()
}

/// 把 &[String] 编组为 Java String[]
fn to_jstring_array(env: &mut JNIEnv, items: &[String]) -> jarray {    let cls = match env.find_class("java/lang/String") {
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
    ffi_guard!(0, {

        // DecoderNative 独立入口（不走 ImeCore.init 时 logger 未初始化，Rust log 全丢）：
        // 这里确保 android logger 就绪，让 record/apply/t9sync 的诊断日志能进 logcat。
        #[cfg(target_os = "android")]
        android_logger::init_once(
            android_logger::Config::default()
                .with_max_level(log::LevelFilter::Info)
                .with_tag("DadashurufaIME"),
        );
        let dir: String = jstr(&mut env, &dict_dir);
        log::info!("[DecoderJNI] init dict_dir={}", dir);
        // 【v382】安卓端恢复加载 wubi86.dict.yaml（五笔已进入本端功能矩阵）。
        // 代价是常驻多约 25MB native 内存，用户已知情；此前这里是 set_skip_wubi(true)。
        ime_core::decoder::dict::set_skip_wubi(false);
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
                log::info!("[DecoderJNI] init ok (core {})", CORE_VERSION);
                // 【PC → 安卓 移植】会话就绪后，后台补加载生僻字词库（core_rare.dict）。
                // 放在 SESSION.set 之后：解析时要对该会话加锁，必须先存在。
                spawn_rare_loader(dir.clone());
                JNI_TRUE
            }
            Err(_) => JNI_TRUE, // 已初始化，视为成功（幂等）
        }
    })
}


/// Java: DecoderNative.inputPinyin(input: String): String
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_inputPinyin(
    mut env: JNIEnv,
    _class: JClass,
    input: JString,
) -> jstring {
    ffi_guard!(std::ptr::null_mut(), {

        let s = jstr(&mut env, &input);
        let composition = match get_session() {
            Some(g) => g.lock().unwrap_or_else(|e| e.into_inner()).input_pinyin(&s),
            None => return std::ptr::null_mut(),
        };
        env.new_string(&composition)
            .map(|x| x.into_raw())
            .unwrap_or(std::ptr::null_mut())
    })
}


/// Java: DecoderNative.getPinyinCandidates(): String[]
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_getPinyinCandidates(
    mut env: JNIEnv,
    _class: JClass,
) -> jarray {
    ffi_guard!(std::ptr::null_mut(), {

        let items = get_session()
            .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()).pinyin_candidates())
            .unwrap_or_default();
        // 【哒哒输入法】候选截断：见 MAX_CAND 注释（安卓单键热路径性能）。
        let items: Vec<String> = items.into_iter().take(MAX_CAND).collect();
        to_jstring_array(&mut env, &items)
    })
}


/// Java: DecoderNative.getPinyinComments(): String[]
///
/// 与 `getPinyinCandidates()` 一一对应的拼音注释（每项为候选词的拼音，如 "ni hao"；
/// 无注释的词条为空串）。由共享 `pinyin_candidates_with_comments()` 一次取回，
/// 候选与注释同源同序，Kotlin 侧按 index 对齐即可。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_getPinyinComments(
    mut env: JNIEnv,
    _class: JClass,
) -> jarray {
    ffi_guard!(std::ptr::null_mut(), {

        let items: Vec<String> = get_session()
            .map(|g| {
                g.lock()
                    .unwrap()
                    .pinyin_candidates_with_comments()
                    .into_iter()
                    .take(MAX_CAND)
                    .map(|(_, cm)| cm)
                    .collect()
            })
            .unwrap_or_default();
        to_jstring_array(&mut env, &items)
    })
}


/// Java: DecoderNative.setDoublePinyinScheme(scheme: Int): void
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_setDoublePinyinScheme(
    _env: JNIEnv,
    _class: JClass,
    scheme: i32,
) {
    ffi_guard!((), {

        if let Some(g) = get_session() {
            g.lock().unwrap_or_else(|e| e.into_inner()).set_scheme(DoublePinyinScheme::from_i32(scheme));
        }
    })
}

/// Java: DecoderNative.setT9DoublePinyinMode(enabled: Boolean): void
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_setT9DoublePinyinMode(
    _env: JNIEnv,
    _class: JClass,
    enabled: jboolean,
) {
    ffi_guard!((), {
        if let Some(g) = get_session() {
            g.lock()
                .unwrap_or_else(|e| e.into_inner())
                .set_t9_double_pinyin(enabled != 0);
        }
    })
}


/// Java: DecoderNative.setAuxScheme(scheme: Int): void
/// 0=关闭，1..8 = 墨奇/鹤形/自然码/简单鹤/仓颉首末/虎码首末/五笔前2/汉心码
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_setAuxScheme(
    _env: JNIEnv,
    _class: JClass,
    scheme: i32,
) {
    ffi_guard!((), {
        if let Some(g) = get_session() {
            g.lock()
                .unwrap_or_else(|e| e.into_inner())
                .set_aux_scheme(scheme.clamp(0, 8) as u8);
        }
    })
}

/// Java: DecoderNative.setDoublePinyinFolded(folded: Boolean): void
/// 14 键双拼折叠模式：输入是 14 个代表键（q/e/t/u/o/a/d/g/j/l/z/c/b/m）
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_setDoublePinyinFolded(
    _env: JNIEnv,
    _class: JClass,
    folded: jboolean,
) {
    ffi_guard!((), {
        if let Some(g) = get_session() {
            g.lock()
                .unwrap_or_else(|e| e.into_inner())
                .set_double_pinyin_folded(folded != 0);
        }
    })
}

/// Java: DecoderNative.inputDoublePinyin(input: String): String
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_inputDoublePinyin(
    mut env: JNIEnv,
    _class: JClass,
    input: JString,
) -> jstring {
    ffi_guard!(std::ptr::null_mut(), {

        let s = jstr(&mut env, &input);
        let composition = match get_session() {
            Some(g) => g.lock().unwrap_or_else(|e| e.into_inner()).input_double_pinyin(&s),
            None => return std::ptr::null_mut(),
        };
        env.new_string(&composition)
            .map(|x| x.into_raw())
            .unwrap_or(std::ptr::null_mut())
    })
}


/// Java: DecoderNative.doublePinyinExpand(input: String): String
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_doublePinyinExpand(
    mut env: JNIEnv,
    _class: JClass,
    input: JString,
) -> jstring {
    ffi_guard!(std::ptr::null_mut(), {

        let s = jstr(&mut env, &input);
        let out = match get_session() {
            Some(g) => g.lock().unwrap_or_else(|e| e.into_inner()).double_pinyin_expand(&s),
            None => expand_double_pinyin(&s, DoublePinyinScheme::Flypy),
        };
        env.new_string(&out)
            .map(|x| x.into_raw())
            .unwrap_or(std::ptr::null_mut())
    })
}


/// Java: DecoderNative.inputStroke(input: String): String[]
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_inputStroke(
    mut env: JNIEnv,
    _class: JClass,
    input: JString,
) -> jarray {
    ffi_guard!(std::ptr::null_mut(), {

        let s = jstr(&mut env, &input);
        let items = get_session()
            .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()).input_stroke(&s))
            .unwrap_or_default();
        // 【哒哒输入法】候选截断：见 MAX_CAND 注释（安卓单键热路径性能）。
        let items: Vec<String> = items.into_iter().take(MAX_CAND).collect();
        to_jstring_array(&mut env, &items)
    })
}


/// Java: DecoderNative.wubiSyncState(input: String): String
///
/// 五笔一次拉全部状态（对齐九键 t9SyncState 的「一次 JNI 拿齐」做法）：
/// 行1 = 组字串（大写码串，如 "KHLG"）
/// 行2 = 候选（`\u0001` 分隔）
/// 行3 = 自动上屏词（四码全码且该码位只有一个候选时非空，Kotlin 侧据此直接上屏）
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_wubiSyncState(
    mut env: JNIEnv,
    _class: JClass,
    input: JString,
) -> jstring {
    ffi_guard!(std::ptr::null_mut(), {
        let s = jstr(&mut env, &input);
        let (code, cands, auto) = match get_session() {
            Some(g) => {
                let mut sess = g.lock().unwrap_or_else(|e| e.into_inner());
                let cands: Vec<String> = sess.input_wubi(&s).into_iter().take(MAX_CAND).collect();
                // 字根码只收字母并截到 4 码（与 Rust 侧 normalize_wubi 同规则）
                let code: String = s
                    .chars()
                    .filter(|c| c.is_ascii_alphabetic())
                    .map(|c| c.to_ascii_uppercase())
                    .take(4)
                    .collect();
                // 四码唯一 → 直接上屏（86 版惯例，与 PC 端 tsf_proto 的 redecode_wubi 一致）
                let auto = if code.chars().count() == 4 && cands.len() == 1 {
                    cands[0].clone()
                } else {
                    String::new()
                };
                (code, cands, auto)
            }
            None => (String::new(), Vec::new(), String::new()),
        };
        let payload = format!("{code}\n{}\n{auto}", cands.join("\u{1}"));
        match env.new_string(payload) {
            Ok(js) => js.into_raw(),
            Err(_) => std::ptr::null_mut(),
        }
    })
}


/// Java: DecoderNative.inputEnglish(input: String): String[]
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_inputEnglish(
    mut env: JNIEnv,
    _class: JClass,
    input: JString,
) -> jarray {
    ffi_guard!(std::ptr::null_mut(), {

        let s = jstr(&mut env, &input);
        let items = get_session()
            .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()).input_english(&s))
            .unwrap_or_default();
        to_jstring_array(&mut env, &items)
    })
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
    ffi_guard!(std::ptr::null_mut(), {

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
    })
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
    ffi_guard!(std::ptr::null_mut(), {

        let t0 = std::time::Instant::now();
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
        if t0.elapsed().as_millis() > 100 {
            log::error!("[DecoderJNI] SLOW_APPEND d={} cost={:?}", ch, t0.elapsed());
        }
        log::info!(
            "[DecoderJNI] appendT9Digit d={} sylls={} cost={:?}",
            ch,
            sylls.join("/"),
            t0.elapsed()
        );
        to_jstring_array(&mut env, &sylls)
    })
}


/// Java: DecoderNative.setT9Pending(pending: String): String[]
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_setT9Pending(
    mut env: JNIEnv,
    _class: JClass,
    pending: JString,
) -> jarray {
    ffi_guard!(std::ptr::null_mut(), {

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
    })
}


/// Java: DecoderNative.getT9Chars(): String[]
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_getT9Chars(
    mut env: JNIEnv,
    _class: JClass,
) -> jarray {
    ffi_guard!(std::ptr::null_mut(), {

        let items = get_session()
            .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()).get_t9_chars())
            .unwrap_or_default();
        // 【哒哒输入法】单字候选【全部返回】：候选必须完整显示（用户要求），
        // 任何截断都会让后面的字永远看不到。卡顿由 RecyclerView 虚拟化承担。
        log::info!("[DecoderJNI] getT9Chars n={}", items.len());
        to_jstring_array(&mut env, &items)
    })
}


/// Java: DecoderNative.getT9Composition(): String
///
/// 顶部拼音串（空格已替换为撇号，如 "ni'hao"），供候选栏拼音行显示。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_getT9Composition(
    env: JNIEnv,
    _class: JClass,
) -> jstring {
    ffi_guard!(std::ptr::null_mut(), {

        let comp = get_session()
            .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()).get_t9_composition().replace(' ', "'"))
            .unwrap_or_default();
        env.new_string(&comp)
            .map(|x| x.into_raw())
            .unwrap_or(std::ptr::null_mut())
    })
}


/// Java: DecoderNative.getT9Syllables(): String[]
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_getT9Syllables(
    mut env: JNIEnv,
    _class: JClass,
) -> jarray {
    ffi_guard!(std::ptr::null_mut(), {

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
    })
}


/// Java: DecoderNative.getT9PendingAlts(): String[]
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_getT9PendingAlts(
    mut env: JNIEnv,
    _class: JClass,
) -> jarray {
    ffi_guard!(std::ptr::null_mut(), {

        let items = get_session()
            .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()).get_t9_pending_alts())
            .unwrap_or_default();
        to_jstring_array(&mut env, &items)
    })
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
    ffi_guard!((), {

        let f = jstr(&mut env, &forced);
        let forced_vec: Vec<String> = if f.is_empty() {
            Vec::new()
        } else {
            f.split('|').map(|s| s.to_string()).collect()
        };
        if let Some(g) = get_session() {
            g.lock().unwrap_or_else(|e| e.into_inner()).set_t9_forced(&forced_vec);
        }
    })
}


/// Java: DecoderNative.getT9SegExtra(): String[]
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_getT9SegExtra(
    mut env: JNIEnv,
    _class: JClass,
) -> jarray {
    ffi_guard!(std::ptr::null_mut(), {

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
    })
}


/// Java: DecoderNative.t9SyncState(): String
///
/// 【哒哒输入法】九键一次同步全部状态（合并多次 JNI 往返，提升打字性能）。
/// 返回格式（\n 分行，共 6 行；\x01 分数组元素；| 分段内备选）：
///   行1 段拼音：段间 \x01，段内 "syl|syl"
///   行2 forced：| 分隔
///   行3 pendingAlts：\x01 分隔
///   行4 composition：原文
///   行5 候选：\x01 分隔
///   行6 segExtra：段间 \x01，段内 "syl:len|syl:len"
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_t9SyncState(
    env: JNIEnv,
    _class: JClass,
) -> jstring {
    ffi_guard!(std::ptr::null_mut(), {

        let s: String = get_session()
            .map(|g| {
                let t0 = std::time::Instant::now();
                let mut g = g.lock().unwrap_or_else(|e| e.into_inner());
                let segs: Vec<String> = g
                    .get_t9_syllables()
                    .iter()
                    .map(|s| s.join("|"))
                    .collect();
                let forced = g.get_t9_forced().join("|");
                let pending = g.get_t9_pending_alts().join("\u{1}");
                let comp = g.get_t9_composition();
                let chars = g.get_t9_chars();
                let words = g.get_t9_words();
                if words.len() > 2000 || chars.len() > 2000 {
                    log::error!("[DecoderJNI] HUGE_CAND n_words={} n_chars={} digits={}", words.len(), chars.len(), g.t9_digits);
                }
                log::info!(
                    "[DecoderJNI] t9sync pend={} words[0..4]={:?} chars[0..4]={:?} n_words={} n_chars={} cost={:?}",
                    g.t9_digits,
                    words.iter().take(4).collect::<Vec<_>>(),
                    chars.iter().take(4).collect::<Vec<_>>(),
                    words.len(),
                    chars.len(),
                    t0.elapsed()
                );
                // 候选 = 整词(words) + 单字(chars)，谁在前由
                // `DecoderSession::t9_display_candidates` 统一决定（v329）。
                //
                // 旧逻辑写在这里：`has_forced && !w_first_ok ⇒ chars 全在前面`。
                // 问题是锁定之后 words 只针对**未锁定段**生成，读音必然不含锁定段
                // ⇒ `w_first_ok` 恒 false ⇒ 组合词永远排到单字后面几页（用户报障
                // 「选多个分词后只见单字、看不到组合词」）。规则已下沉到 core，
                // 剩余 ≥2 段时整词在前，剩余 1 段时才单字在前。
                let cands: Vec<String> = g.t9_display_candidates();
                let extra: Vec<String> = g
                    .get_t9_seg_extra()
                    .iter()
                    .map(|ex| {
                        ex.iter()
                            .map(|(syl, len)| format!("{}:{}", syl, len))
                            .collect::<Vec<_>>()
                            .join("|")
                    })
                    .collect();
                format!(
                    "{}\n{}\n{}\n{}\n{}\n{}",
                    segs.join("\u{1}"),
                    forced,
                    pending,
                    comp,
                    cands.join("\u{1}"),
                    extra.join("\u{1}")
                )
            })
            .unwrap_or_default();
        env.new_string(&s)
            .map(|x| x.into_raw())
            .unwrap_or(std::ptr::null_mut())
    })
}


/// Java: DecoderNative.t9SelectSegOption(segment: Int, pinyin: String): void
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_t9SelectSegOption(
    mut env: JNIEnv,
    _class: JClass,
    segment: i32,
    pinyin: JString,
) {
    ffi_guard!((), {

        let p = jstr(&mut env, &pinyin);
        if let Some(g) = get_session() {
            g.lock().unwrap_or_else(|e| e.into_inner()).t9_select_seg_option(segment as usize, &p);
        }
    })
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
    ffi_guard!((), {

        let _s = jstr(&mut env, &syll);
        // 预留：歧义修正。当前实现由整词候选覆盖，此处为空。
    })
}


/// Java: DecoderNative.consumeT9FirstSyllable(): Boolean
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_consumeT9FirstSyllable(
    _env: JNIEnv,
    _class: JClass,
) -> jboolean {
    ffi_guard!(0, {

        match get_session() {
            Some(g) => {
                if g.lock().unwrap_or_else(|e| e.into_inner()).consume_t9_first_syllable() {
                    JNI_TRUE
                } else {
                    JNI_FALSE
                }
            }
            None => JNI_FALSE,
        }
    })
}


/// Java: DecoderNative.consumeT9Char(word: String): Boolean
///
/// 九键【逐字组词-按字音消费】：按所选汉字 `word` 的真实读音消费对应数字键，
/// 保留剩余音节继续组词（修复"选字后候选拼音错位成 niang 且无候选"）。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_consumeT9Char(
    mut env: JNIEnv,
    _class: JClass,
    word: JString,
) -> jboolean {
    ffi_guard!(0, {

        let w = jstr(&mut env, &word);
        let ok = w
            .chars()
            .next()
            .map(|ch| {
                get_session()
                    .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()).consume_t9_char(ch))
                    .unwrap_or(false)
            })
            .unwrap_or(false);
        if ok { JNI_TRUE } else { JNI_FALSE }
    })
}


/// Java: DecoderNative.getT9Forced(): String
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_getT9Forced(
    env: JNIEnv,
    _class: JClass,
) -> jstring {
    ffi_guard!(std::ptr::null_mut(), {

        let f = get_session()
            .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()).get_t9_forced().join("|"))
            .unwrap_or_default();
        env.new_string(&f)
            .map(|x| x.into_raw())
            .unwrap_or(std::ptr::null_mut())
    })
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
    ffi_guard!(std::ptr::null_mut(), {

        let d = get_session()
            .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()).get_t9_digits())
            .unwrap_or_default();
        env.new_string(&d)
            .map(|x| x.into_raw())
            .unwrap_or(std::ptr::null_mut())
    })
}


/// Java: DecoderNative.pinyinInputRemaining(word: String): String
///
/// 全拼/双拼"选分词保留剩余续打"：在最近一次全拼解码结果上，判断所选词 `word`
/// 消费到哪个音节，返回未被消费的尾部拼音（如 "meihao" 选"美" → "hao"，
/// 选整词"美好" → 空）。空串 = 已全部消费，调用方按整段上屏处理。
/// 供 Kotlin 侧在全拼/双拼选中单字或分词后继续保留剩余音节候选，而非整段清空。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_pinyinInputRemaining(
    mut env: JNIEnv,
    _class: JClass,
    word: JString,
) -> jstring {
    ffi_guard!(std::ptr::null_mut(), {

        let w = jstr(&mut env, &word);
        let remaining = get_session()
            .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()).pinyin_input_remaining(&w))
            .unwrap_or_default();
        env.new_string(&remaining)
            .map(|x| x.into_raw())
            .unwrap_or(std::ptr::null_mut())
    })
}


/// Java: DecoderNative.getT9LockedWord(): String
///
/// 锁定段（forced 前缀）对应的 top 词：如锁定 shi|ji 且数字前缀 74454 → "实际"。
/// 供安卓端选剩余候选词上屏时拼出完整词（实际 + 凹凸 = 实际凹凸）。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_getT9LockedWord(
    env: JNIEnv,
    _class: JClass,
) -> jstring {
    ffi_guard!(std::ptr::null_mut(), {

        let w = get_session()
            .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()).get_t9_locked_word())
            .unwrap_or_default();
        env.new_string(&w)
            .map(|x| x.into_raw())
            .unwrap_or(std::ptr::null_mut())
    })
}


/// Java: DecoderNative.consumeT9Word(word: String): Boolean
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_consumeT9Word(
    mut env: JNIEnv,
    _class: JClass,
    word: JString,
) -> jboolean {
    ffi_guard!(0, {

        let w = jstr(&mut env, &word);
        match get_session() {
            Some(g) => {
                if g.lock().unwrap_or_else(|e| e.into_inner()).consume_t9_word(&w) {
                    JNI_TRUE
                } else {
                    JNI_FALSE
                }
            }
            None => JNI_FALSE,
        }
    })
}


/// Java: DecoderNative.getT9Words(): String[]
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_getT9Words(
    mut env: JNIEnv,
    _class: JClass,
) -> jarray {
    ffi_guard!(std::ptr::null_mut(), {

        let words = get_session()
            .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()).get_t9_words())
            .unwrap_or_default();
        // 【哒哒输入法】整词候选【全部返回】：同单字，候选必须完整，不做数量截断。
        log::info!("[DecoderJNI] getT9Words n={}", words.len());
        to_jstring_array(&mut env, &words)
    })
}


/// Java: DecoderNative.reset(): void
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_reset(
    _env: JNIEnv,
    _class: JClass,
) {
    ffi_guard!((), {

        if let Some(g) = get_session() {
            g.lock().unwrap_or_else(|e| e.into_inner()).reset();
        }
    })
}


/// Java: DecoderNative.associate(text: String, limit: Int): String[]
///
/// 上屏后联想：给定已上屏文本，返回"接下来可能要打的内容"。
/// 两条互补召回（见 `DecoderSession::associate`）：
///   ① 词库前缀扩展（短词匹配长句，主力）② 字间关联度兜底。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_associate(
    mut env: JNIEnv,
    _class: JClass,
    text: JString,
    limit: jint,
) -> jarray {
    ffi_guard!(std::ptr::null_mut(), {

        let t = jstr(&mut env, &text);
        let limit = (limit as usize).clamp(1, 200);
        let items = get_session()
            .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()).associate(&t, limit))
            .unwrap_or_default();
        to_jstring_array(&mut env, &items)
    })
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
    ffi_guard!((), {

        let p = jstr(&mut env, &path);
        if let Some(g) = get_session() {
            let mut g = g.lock().unwrap_or_else(|e| e.into_inner());
            g.load_user_dict(&p);
            let t9n = g.user_dict.t9.len();
            let pn = g.user_dict.pinyin.len();
            log::info!("[DecoderJNI] initUserDict path={} t9keys={} pinyin={}", p, t9n, pn);
            // 【无人深空】诊断：打印该键在 user_dict.t9 的全部词条与计数
            if let Some(entries) = g.user_dict.t9.get("9873674365664") {
                let mut es: Vec<(&String, &u64)> = entries.iter().collect();
                es.sort_by(|a, b| b.1.cmp(a.1));
                log::info!("[DecoderJNI] t9[9873674365664] {:?}", es);
            } else {
                log::info!("[DecoderJNI] t9[9873674365664] MISSING");
            }
        } else {
            log::error!("[DecoderJNI] initUserDict NO SESSION (get_session None)");
        }
    })
}


/// 访问解码会话（共享：供 lib.rs 的词库同步轮询读取/合并，跨模块不持有所有权）。
pub(crate) fn access_session<R>(f: impl FnOnce(&DecoderSession) -> R) -> Option<R> {
    let g = SESSION.get()?;
    let s = g.lock().unwrap_or_else(|e| e.into_inner());
    Some(f(&s))
}

/// 可变访问解码会话（词库合并/重载需要 &mut）。
pub(crate) fn access_session_mut<R>(f: impl FnOnce(&mut DecoderSession) -> R) -> Option<R> {
    let g = SESSION.get()?;
    let mut s = g.lock().unwrap_or_else(|e| e.into_inner());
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
    ffi_guard!(std::ptr::null_mut(), {

        let json = access_session(|s| {
            let entries = s.user_dict_snapshot();
            serde_json::to_string(&entries).unwrap_or_else(|_| "[]".to_string())
        })
        .unwrap_or_else(|| "[]".to_string());
        env.new_string(&json)
            .map(|x| x.into_raw())
            .unwrap_or(std::ptr::null_mut())
    })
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
    ffi_guard!(0, {

        let text = jstr(&mut env, &json);
        let entries: Vec<UserDictEntry> = match serde_json::from_str(&text) {
            Ok(v) => v,
            Err(_) => return 0,
        };
        access_session_mut(|s| s.merge_user_dict_entries(&entries) as jint).unwrap_or(0)
    })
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
    ffi_guard!((), {

        let k = jstr(&mut env, &key);
        let w = jstr(&mut env, &word);
        let py = jstr(&mut env, &pinyin);
        if let Some(g) = get_session() {
            g.lock().unwrap_or_else(|e| e.into_inner()).record_user_choice(mode as u8, &k, &w, &py);
            log::info!("[DecoderJNI] record mode={} key={} word={}", mode, k, w);
        } else {
            log::error!("[DecoderJNI] record NO SESSION mode={} key={} word={}", mode, k, w);
        }
    })
}


/// Java: DecoderNative.recordUserChoiceWithSignal(mode, key, word, pinyin, signal)
/// signal: 0=默认接受 1=显式改选 2=拼接整词（对应 Rust LearningSignal 权重 1/3/2）。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_recordUserChoiceWithSignal(
    mut env: JNIEnv,
    _class: JClass,
    mode: i32,
    key: JString,
    word: JString,
    pinyin: JString,
    signal: i32,
) {
    ffi_guard!((), {
        let k = jstr(&mut env, &key);
        let w = jstr(&mut env, &word);
        let py = jstr(&mut env, &pinyin);
        let sig = match signal {
            1 => ime_core::decoder::user_dict::LearningSignal::Explicit,
            2 => ime_core::decoder::user_dict::LearningSignal::SentenceCombo,
            _ => ime_core::decoder::user_dict::LearningSignal::DefaultAccept,
        };
        if let Some(g) = get_session() {
            g.lock().unwrap_or_else(|e| e.into_inner())
                .record_user_choice_with_signal(mode as u8, &k, &w, &py, sig);
            log::info!("[DecoderJNI] record mode={} key={} word={} signal={}", mode, k, w, sig.code());
        }
    })
}


/// Java: DecoderNative.saveUserDict(): void
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_saveUserDict(
    _env: JNIEnv,
    _class: JClass,
) {
    ffi_guard!((), {

        // 【哒哒输入法-卡顿修复】锁内仅序列化（构造 300KB 文本），锁外 fs::write：
        // 主线程打字 record 只会被短暂锁竞争，不会被整文件写盘长时间阻塞。
        if let Some(g) = get_session() {
            let data = g.lock().unwrap_or_else(|e| e.into_inner()).serialize_user_dict();
            if let Some((path, out)) = data {
                let _ = std::fs::create_dir_all(std::path::Path::new(&path).parent().unwrap_or(std::path::Path::new("")));
                let _ = std::fs::write(path, out);
            }
        }
    })
}


/// Java: DecoderNative.resetUserDict(): void
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_resetUserDict(
    _env: JNIEnv,
    _class: JClass,
) {
    ffi_guard!((), {

        if let Some(g) = get_session() {
            g.lock().unwrap_or_else(|e| e.into_inner()).reset_user_dict();
        }
    })
}


/// Java: `DecoderNative.dictFileCounts(dir: String): String`
///
/// 统计词库目录下各词库文件的**条目数**，供设置页「词库管理」的词库列表展示
/// （对应 PC 端 `config.rs::dict_counts`）。返回 JSON 数组：`[{id,name,count}]`。
///
/// 直接用**数有效行**的方式估算（跳过注释/`---`/空行/`DADADICT` 魔数头），
/// 而不是把库加载起来统计 —— 生僻库 45.7 万行，加载一次要 3.4s，
/// 而设置页只想显示个数字。数行 ~50ms，且**不需要引擎就绪**。
///
/// 词库顺序与 PC 端一致：常用 → 生僻 → 可选（成语/地名/人名/网络/诗词/专业）。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_dictFileCounts(
    mut env: JNIEnv,
    _class: JClass,
    dir: JString,
) -> jstring {
    ffi_guard!(std::ptr::null_mut(), {

        let d = jstr(&mut env, &dir);
        let out = dict_file_counts_json(&d);
        env.new_string(&out)
            .map(|x| x.into_raw())
            .unwrap_or(std::ptr::null_mut())
    })
}


/// 词库清单：`(文件主干名, 展示名, 是否生僻层)`。顺序即展示顺序。
const DICT_FILES: &[(&str, &str, bool)] = &[
    ("core", "常用词库", false),
    ("core_rare", "生僻字词库", true),
    ("idiom", "成语俗语", false),
    ("place", "地名", false),
    ("name", "人名", false),
    ("net", "网络用语", false),
    ("slang", "黑话词库", false),
    ("poem", "诗词名句", false),
    ("tech", "专业术语", false),
];

fn dict_file_counts_json(dir: &str) -> String {
    let base = std::path::Path::new(dir);
    let mut items: Vec<String> = Vec::new();
    for (stem, name, rare) in DICT_FILES {
        // 优先自有紧凑格式 `{stem}.dict`，回退 `{stem}.dict.yaml`
        let mut path = base.join(format!("{stem}.dict"));
        if !path.exists() {
            path = base.join(format!("{stem}.dict.yaml"));
        }
        let count = match std::fs::read_to_string(&path) {
            Ok(txt) => txt
                .lines()
                .filter(|l| {
                    let l = l.trim();
                    !l.is_empty()
                        && !l.starts_with('#')
                        && !l.starts_with("---")
                        && !l.starts_with("DADADICT")
                })
                .count(),
            Err(_) => 0,
        };
        items.push(format!(
            "{{\"id\":\"{stem}\",\"name\":\"{name}\",\"count\":{count},\"rare\":{rare},\"present\":{}}}",
            path.exists()
        ));
    }
    format!("[{}]", items.join(","))
}

/// Java: `DecoderNative.removeUserDictEntry(mode: Int, key: String, word: String): Boolean`
///
/// 删除一条个人词条并让工作词典立即反映（词库管理页逐条纠错）。
/// `mode`：0=全拼 1=九键 2=字间关联 3=英文。返回是否真的删掉了。
///
/// 注意这是**低频人工操作**，内部会重建工作词典（约 0.7s），不要在打字路径上调。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_removeUserDictEntry(
    mut env: JNIEnv,
    _class: JClass,
    mode: jint,
    key: JString,
    word: JString,
) -> jboolean {
    ffi_guard!(0, {

        let k = jstr(&mut env, &key);
        let w = jstr(&mut env, &word);
        let m = mode.clamp(0, 3) as u8;
        match get_session() {
            Some(g) => {
                if g.lock().unwrap_or_else(|e| e.into_inner()).remove_user_dict_entry(m, &k, &w) {
                    JNI_TRUE
                } else {
                    JNI_FALSE
                }
            }
            None => JNI_FALSE,
        }
    })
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
    ffi_guard!(0, {

        let p = jstr(&mut env, &path);
        get_session()
            .map(|g| g.lock().unwrap_or_else(|e| e.into_inner()).import_rime_dict(&p) as i32)
            .unwrap_or(-1)
    })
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
    ffi_guard!((), {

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
            g.lock().unwrap_or_else(|e| e.into_inner()).set_fuzzy_config(cfg);
        }
    })
}


// ============ 【许可替换】pinyin4j（GPL-2.0）的自研等效替代 ============
//
// 原实现 `dadaime-sdk/.../libs/pinyin4j/` 是 **GPL-2.0**（`ResourceHelper.java` 带
// GNU GPL v2 头），却随 APK 分发且被 `EditPhrasesView`（常用语简拼）与
// `HWEngine`（手写候选注音）实际调用 —— GPL-2 要求整体开源，与"闭源商用"直接冲突。
//
// 这两个 JNI 用 `ime_core::decoder::pinyin_text` 等效复刻其行为，数据来自
// `tone_pinyin.rs`（pypinyin，**MIT**），因此：
//   ① 无第三方运行库（原 pinyin4j 9 个 .java 全删）；
//   ② 无需 assets 数据（原 `assets/pinyindb/*.txt` 604KB 全删）；
//   ③ 常量表编进 `.so`，零额外体积、零文件 IO。
//
// ⚠️ 与解码会话**无关**：常用语编辑页在设置进程里跑，不保证 `SESSION` 已初始化，
// 故这里刻意不碰 `SESSION`，纯静态表计算，任何时刻调用都能正确返回。

/// Java: DecoderNative.pinyinHead(text: String, max: Int): String
///
/// 汉字串 → 拼音首字母简拼（替代 `PinyinHelper.getPinYinHeadChar`）。
/// 有读音的汉字取读音首字母；无读音但是字母的字符原样保留；其余丢弃；截断到 `max`。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_pinyinHead(
    mut env: JNIEnv,
    _class: JClass,
    text: JString,
    max: jint,
) -> jstring {
    ffi_guard!(std::ptr::null_mut(), {

        let s = jstr(&mut env, &text);
        let out = ime_core::decoder::pinyin_text::head_chars(&s, max.max(0) as usize);
        env.new_string(&out)
            .map(|x| x.into_raw())
            .unwrap_or(std::ptr::null_mut())
    })
}


/// Java: DecoderNative.pinyinToned(text: String): String
///
/// 汉字串 → 带声调拼音，`'` 分隔（替代 `PinyinHelper.toHanYuPinyin(fmt, "'")`，
/// fmt = LOWERCASE + WITH_TONE_MARK + WITH_U_UNICODE）。无法注音返回空串。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_pinyinToned(
    mut env: JNIEnv,
    _class: JClass,
    text: JString,
) -> jstring {
    ffi_guard!(std::ptr::null_mut(), {

        let s = jstr(&mut env, &text);
        let out = ime_core::decoder::pinyin_text::toned(&s, "'");
        env.new_string(&out)
            .map(|x| x.into_raw())
            .unwrap_or(std::ptr::null_mut())
    })
}


/// Java: DecoderNative.translateLocal(text: String, lang: String): String?
///
/// 本地快捷翻译词典（中文词 → 目标语言）。没有本地译词时返回 null/空串。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_translateLocal(
    mut env: JNIEnv,
    _class: JClass,
    text: JString,
    lang: JString,
) -> jstring {
    ffi_guard!(std::ptr::null_mut(), {
        let s = jstr(&mut env, &text);
        let l = jstr(&mut env, &lang);
        let out = ime_core::decoder::translate::translate_local(&s, &l).unwrap_or_default();
        env.new_string(&out)
            .map(|x| x.into_raw())
            .unwrap_or(std::ptr::null_mut())
    })
}


// ============ 【许可替换】自研手写识别（替代搜狗手写 SDK） ============
//
// 见 `ime-core/src/decoder/handwriting.rs` 顶部说明。这里只做编组：
//   Kotlin：系统字体渲染常用字 -> grid×grid 灰度位图 -> hwLoadTemplates()
//   Kotlin：笔迹 [x,y,...,-1,0,...]                        -> hwRecognize()
// Rust 侧持有模板（进程内单例），识别走形状特征余弦相似度。
//
// 与搜索狗方案的接口对照：原来 `HandWriting` 是 8 个方法的原生对象
// （init/setProperties/selectInputMode/inputHWPoints/getCandidatesPyComposition/reset/release），
// 现在由 Kotlin `HandWriting` 用这 3 个 JNI 重新实现，**对外签名不变** ⇒
// `HWEngine` / `HandwritingKeyboard` 不需要改。

/// 全局字形模板（进程内单例）。`None` = 尚未载入（识别返回空候选）。
static HW_TEMPLATES: OnceLock<Mutex<Option<HwTemplates>>> = OnceLock::new();

fn hw_slot() -> &'static Mutex<Option<HwTemplates>> {
    HW_TEMPLATES.get_or_init(|| Mutex::new(None))
}

/// 手写神经网络（MobileNetV2 int8）单例。**载入后识别优先走它** ——
/// 合成评测同口径下它比字形模板匹配高约 20~35 个点（潦草档 62.9% → 93%+），
/// 未命中/生僻字仍回退 `HW_TEMPLATES`。
static HW_NN: OnceLock<Mutex<Option<HwNet>>> = OnceLock::new();

fn hw_nn_slot() -> &'static Mutex<Option<HwNet>> {
    HW_NN.get_or_init(|| Mutex::new(None))
}

/// Java: `DecoderNative.hwLoadModel(modelJson: String, bin: ByteArray, charsetJson: String): Boolean`
///
/// 三个参数都由 Kotlin 侧从 `assets/decoder/hw/` 读入（模型 4.1MB）。
/// 载入耗时只在读文件 + 解析 JSON（权重保持 int8 不展开），毫秒级；
/// **比渲染 3500 个字形模板（1~3s）快一个量级**，因此优先走这条路。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_hwLoadModel(
    mut env: JNIEnv,
    _class: JClass,
    model_json: JString,
    bin: JByteArray,
    charset_json: JString,
) -> jboolean {
    ffi_guard!(0, {

        let mj = jstr(&mut env, &model_json);
        let bytes = env.convert_byte_array(&bin).unwrap_or_default();
        let cj = jstr(&mut env, &charset_json);
        match HwNet::new(&mj, bytes, &cj) {
            Some(net) => {
                log::info!("[HwNN] 模型载入成功: {} 类", net.num_classes());
                if let Ok(mut slot) = hw_nn_slot().lock() {
                    *slot = Some(net);
                }
                JNI_TRUE
            }
            None => {
                log::warn!("[HwNN] 模型载入失败（JSON/bin 不匹配或越界），回退字形模板");
                JNI_FALSE
            }
        }
    })
}


/// 读 Java `IntArray` → `Vec<i32>`（失败返回空表，调用方按"无输入"处理）。
fn jint_vec(env: &mut JNIEnv, arr: &JIntArray) -> Vec<i32> {
    let n = env.get_array_length(arr).unwrap_or(0);
    if n <= 0 {
        return Vec::new();
    }
    let mut v = vec![0i32; n as usize];
    if env.get_int_array_region(arr, 0, &mut v).is_err() {
        return Vec::new();
    }
    v
}

/// Java: DecoderNative.hwLoadTemplates(chars: String, bitmaps: ByteArray, grid: Int, freqRank: IntArray): Boolean
///
/// `chars` 与 `bitmaps`（每字 `grid*grid` 字节灰度，行优先）必须一一对应；
/// `freqRank` 为 0..=255 的字频档（同分重排用），长度不足按 0 处理。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_hwLoadTemplates(
    mut env: JNIEnv,
    _class: JClass,
    chars: JString,
    bitmaps: JByteArray,
    grid: jint,
    freq_rank: JIntArray,
) -> jboolean {
    ffi_guard!(0, {

        let cs = jstr(&mut env, &chars);
        let bm = env.convert_byte_array(&bitmaps).unwrap_or_default();
        let fq = jint_vec(&mut env, &freq_rank);
        let g = if grid > 0 { grid as usize } else { ime_core::decoder::handwriting::GRID };
        // 模板侧增强：每个字取 TEMPLATE_AUG 多张仿射变体取均值 ⇒ 容忍手写整体歪/方圆不一。
        // 特征提取变 7×，但增强后的特征只算一次就被 Kotlin 端缓存（见 hwExportFeatures / hwLoadFeatures）。
        let augs: Vec<&[f32; 6]> = TEMPLATE_AUG.iter().collect();
        match HwTemplates::new_augmented(&cs, &bm, g, &fq, &augs) {
            Some(t) => {
                log::info!(
                    "[HwJNI] augmented templates loaded: chars={} grid={} bytes={}",
                    t.len(),
                    g,
                    bm.len()
                );
                if let Ok(mut slot) = hw_slot().lock() {
                    *slot = Some(t);
                }
                JNI_TRUE
            }
            None => {
                log::warn!(
                    "[HwJNI] hwLoadTemplates 载荷非法: chars={} bytes={} grid={} (期望 bytes = chars*grid*grid)",
                    cs.chars().count(),
                    bm.len(),
                    g
                );
                JNI_FALSE
            }
        }
    })
}


/// Java: DecoderNative.hwLoadFeatures(chars: String, feats: ByteArray, grid: Int, freqRank: IntArray): Boolean
///
/// 由**已算好的增强特征**（[`HwTemplates::export_features`] 的输出）直接热启动，
/// 跳过 NLM + 骨架化 + HOG 提取，避免每次冷启动重跑 7× 特征提取（见 `hwLoadTemplates`）。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_hwLoadFeatures(
    mut env: JNIEnv,
    _class: JClass,
    chars: JString,
    feats: JByteArray,
    grid: jint,
    freq_rank: JIntArray,
) -> jboolean {
    ffi_guard!(0, {

        let cs = jstr(&mut env, &chars);
        let fb = env.convert_byte_array(&feats).unwrap_or_default();
        let fq = jint_vec(&mut env, &freq_rank);
        let g = if grid > 0 { grid as usize } else { ime_core::decoder::handwriting::GRID };
        match HwTemplates::from_features(&cs, &fb, g, &fq) {
            Some(t) => {
                log::info!("[HwJNI] features hot-loaded: chars={} grid={}", t.len(), g);
                if let Ok(mut slot) = hw_slot().lock() {
                    *slot = Some(t);
                }
                JNI_TRUE
            }
            None => {
                log::warn!(
                    "[HwJNI] hwLoadFeatures 载荷非法: chars={} bytes={} grid={} (期望 bytes = chars*FEAT_DIM)",
                    cs.chars().count(),
                    fb.len(),
                    g
                );
                JNI_FALSE
            }
        }
    })
}


/// Java: DecoderNative.hwExportFeatures(): byte[]
///
/// 返回当前模板的扁平特征字节（`chars × FEAT_DIM`），供 Kotlin 端缓存到磁盘。
/// 仅在模板已构建（[`hwLoadTemplates`]）后调用有效，否则返回空数组。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_hwExportFeatures(
    mut env: JNIEnv,
    _class: JClass,
) -> jarray {
    ffi_guard!(std::ptr::null_mut(), {

        let bytes = match hw_slot().lock() {
            Ok(slot) => slot.as_ref().map(|t| t.export_features()).unwrap_or_default(),
            Err(_) => Vec::new(),
        };
        // jni 0.21：`byte_array_from_slice` 返回 `JByteArray`；极端失败时退化为空数组（Java 侧按长度 0 判空）
        env.byte_array_from_slice(&bytes)
            .map(|a| a.into_raw())
            .unwrap_or_else(|_| {
                env.new_byte_array(0)
                    .map(|a| a.into_raw())
                    .unwrap_or(std::ptr::null_mut())
            })
    })
}


/// Java: DecoderNative.hwRecognize(points: IntArray, topK: Int): String[]
///
/// `points` = 扁平 `[x0,y0,x1,y1,...,-1,0]`，`-1` 为笔画分隔（抬手标记）。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_hwRecognize(
    mut env: JNIEnv,
    _class: JClass,
    points: JIntArray,
    top_k: jint,
) -> jarray {
    ffi_guard!(std::ptr::null_mut(), {

        let pts = jint_vec(&mut env, &points);
        let k = if top_k > 0 { top_k as usize } else { 20 };
        let strokes = ime_core::decoder::handwriting::split_strokes(&pts);
        // 优先神经网络（准确率远高于模板匹配）；未载入/推理异常时回退模板。
        // 数字/字母侧通道：NN 只认汉字，当模板槽里载的是 ASCII 模板时把高置信字符前置合并。
        let nn: Option<Vec<char>> = match hw_nn_slot().lock() {
            Ok(g) => g.as_ref().map(|net| net.recognize(&strokes, k)),
            Err(_) => None,
        };
        let mut out_chars: Vec<char> = Vec::new();
        let mut ascii_hits: Vec<char> = Vec::new();
        match hw_slot().lock() {
            Ok(slot) => match slot.as_ref() {
                Some(t) if t.is_ascii_only() && nn.is_some() => {
                    ascii_hits = t
                        .recognize_scored(&strokes, 6)
                        .into_iter()
                        .filter(|(_, score)| *score >= 620)
                        .map(|(c, _)| c)
                        .collect();
                }
                Some(t) if nn.is_none() => {
                    out_chars = t.recognize(&strokes, k);
                }
                _ => {}
            },
            Err(_) => {}
        }
        if let Some(v) = nn {
            out_chars = v;
        }
        if !ascii_hits.is_empty() {
            let mut merged = ascii_hits;
            for c in out_chars {
                if !merged.contains(&c) {
                    merged.push(c);
                }
            }
            merged.truncate(k);
            out_chars = merged;
        }
        let out: Vec<String> = out_chars.into_iter().map(|c| c.to_string()).collect();
        log::debug!("[HwJNI] hwRecognize strokes={} -> {}", strokes.len(), out.len());
        to_jstring_array(&mut env, &out)
    })
}


/// Java: DecoderNative.hwReady(): Boolean
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_hwReady(
    _env: JNIEnv,
    _class: JClass,
) -> jboolean {
    ffi_guard!(0, {

        // 神经网络（主路径）或字形模板（兜底）任一就绪即视为手写可用 ——
        // 只载入 NN 时不会再建模板，若这里只看 `hw_slot` 会误判为"未就绪"。
        if let Ok(g) = hw_nn_slot().lock() {
            if g.is_some() {
                return JNI_TRUE;
            }
        }
        match hw_slot().lock() {
            Ok(slot) if slot.is_some() => JNI_TRUE,
            _ => JNI_FALSE,
        }
    })
}


/// Java: DecoderNative.hwCharSet(topN: Int): String
///
/// 按字频降序返回前 `topN` 个单字，供 Kotlin 侧渲染字形模板（`hwLoadTemplates` 的 `chars`）。
/// 取自语库单字词频 ⇒ 模板集合与引擎可上屏的字完全一致，不会"识别得出却打不出"。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_hwCharSet(
    mut env: JNIEnv,
    _class: JClass,
    top_n: jint,
) -> jstring {
    ffi_guard!(std::ptr::null_mut(), {

        let n = if top_n > 0 { top_n as usize } else { 3500 };
        let out = match get_session() {
            Some(g) => g.lock().unwrap_or_else(|e| e.into_inner()).hw_char_set(n),
            None => String::new(),
        };
        log::info!("[HwJNI] hwCharSet top_n={} -> {} chars", n, out.chars().count());
        env.new_string(&out)
            .map(|x| x.into_raw())
            .unwrap_or(std::ptr::null_mut())
    })
}



// ============ P1 句子模型重排（Android 启用，20261227） ============
//
// 与 Windows 端 `tsf_proto::apply_lm_rerank` 同一份 `ime_core::lm_rerank`（模型 4.5MB safetensors）：
//   Kotlin 把 APK 内置模型拷到 filesDir 后调 `lmSetModelPath(path)` 载入（仅一次，进程级单例）；
//   每次候选变化时把前缀上下文 + 前 N 个整词候选传入 `lmRerank`，
//   由模型给每个候选打分，若首位之外的候选更高分则返回该下标（>0），Kotlin 侧提到首位。

thread_local! {
    static LM_RERANKER: std::cell::RefCell<Option<chinese_ime_lm::Reranker>> =
        std::cell::RefCell::new(None);
}

/// Java: DecoderNative.lmSetModelPath(path: String): Boolean
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_lmSetModelPath(
    mut env: JNIEnv,
    _class: JClass,
    path: JString,
) -> jboolean {
    ffi_guard!(JNI_FALSE, {
        let p = jstr(&mut env, &path);
        if p.is_empty() || !Path::new(&p).exists() {
            log::warn!("[LMJNI] model path missing: {}", p);
            return JNI_FALSE;
        }
        std::env::set_var("DADA_LM_MODEL", &p);
        let t0 = std::time::Instant::now();
        let ok = ime_core::lm_rerank::new_reranker().is_some();
        log::info!("[LMJNI] lmSetModelPath path={} ready={} elapsed={:?}", p, ok, t0.elapsed());
        if ok { JNI_TRUE } else { JNI_FALSE }
    })
}

/// Java: DecoderNative.lmRerank(context: String, candidates: String[], answersKey: BooleanArray, trusted: BooleanArray): Int
/// 返回 0 = 无需调整/不达标；返回 i>0 = 把 candidates[i] 提到首位；-1 = 模型未就绪或失败。
#[no_mangle]
pub extern "system" fn Java_com_dadashurufa_ime_DecoderNative_lmRerank(
    mut env: JNIEnv,
    _class: JClass,
    context: JString,
    candidates: jni::objects::JObjectArray,
    answers_key: jni::objects::JBooleanArray,
    trusted: jni::objects::JBooleanArray,
) -> jint {
    ffi_guard!(0, {
        let ctx = jstr(&mut env, &context);
        let len = match env.get_array_length(&candidates) {
            Ok(n) => n as usize,
            Err(_) => return 0,
        };
        if len < 2 {
            return 0;
        }
        let mut texts: Vec<String> = Vec::with_capacity(len);
        for i in 0..len {
            let obj = match env.get_object_array_element(&candidates, i as i32) {
                Ok(o) => o,
                Err(_) => return 0,
            };
            let js = JString::from(obj);
            texts.push(jstr(&mut env, &js));
        }
        // Kotlin BooleanArray 对应 JNI boolean[]：必须用 GetBooleanArrayRegion，
        // 之前误用 convert_byte_array（GetByteArrayRegion）会被 ART 类型检查直接 abort 整个进程。
        let mut ans: Vec<jboolean> = vec![0; len];
        let mut tr: Vec<jboolean> = vec![0; len];
        if env.get_boolean_array_region(&answers_key, 0, &mut ans).is_err() {
            return 0;
        }
        if env.get_boolean_array_region(&trusted, 0, &mut tr).is_err() {
            return 0;
        }
        let ans_b: Vec<bool> = ans.iter().map(|&v| v != 0).collect();
        let tr_b: Vec<bool> = tr.iter().map(|&v| v != 0).collect();
        let refs: Vec<&str> = texts.iter().map(|s| s.as_str()).collect();
        let out = LM_RERANKER.with(|cell| {
            let mut slot = cell.borrow_mut();
            if slot.is_none() {
                *slot = ime_core::lm_rerank::new_reranker();
            }
            match slot.as_mut() {
                Some(rr) => match ime_core::lm_rerank::promote_best(rr, &ctx, &refs, &ans_b, &tr_b) {
                    Some(p) if p > 0 => p as jint,
                    _ => 0,
                },
                None => 0,
            }
        });
        out
    })
}
