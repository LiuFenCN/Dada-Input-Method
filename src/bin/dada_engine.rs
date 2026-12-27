//! DadaEngine：哒哒输入法桌面引擎 daemon
//!
//! 持有自研解码器（DecoderSession + 54 万词词库，单进程加载），监听 127.0.0.1，
//! 为所有进程的 dada_tsf.dll 提供按键解码服务（避免每进程加载词库）。
//!
//! 协议：ime_core::tsf_proto（长度前缀二进制帧）。
//! 端口：5557（固定，避免与 WeaselServer 配对服务冲突）。

// 后台服务进程：GUI 子系统，无控制台窗口（此前弹黑终端，用户关掉=杀引擎→打不了中文）
#![windows_subsystem = "windows"]

use ime_core::decoder::dict::Dict;
use ime_core::decoder::double_pinyin_data::DoublePinyinScheme;
use ime_core::decoder::session::DecoderSession;
use ime_core::stats::StatsStore;
use ime_core::tsf_proto::*;
use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

// 【v385】原固定 TCP 地址 127.0.0.1:5557 已废弃，IPC 改走按登录会话命名的命名管道，
// 名字由 ime_core::pipe_io::engine_pipe_name() 统一生成（DLL / 引擎 / 设置程序共用）。

/// 输入统计的只读 HTTP 接口（设置页 / BongoCat 挂件共用）。
///
/// 为什么不复用设置端的 15987：那是 ime-core 的设置/同步服务，**不跟着打字**；
/// 统计只存在于引擎进程里，要实时只能从引擎自己开口。端口固定 5558，
/// 紧挨 5557 但互不干扰（一个说二进制帧，一个说 HTTP）。
const STATS_ADDR: &str = "127.0.0.1:5558";

/// 引擎版本标识（启动时进日志，便于实机排查"跑的是哪份构建"；
/// 与 dada-tsf 的 DLL_VERSION 同一用途）。
/// 【v211】修复候选内直翻（快捷翻译）"失效"——注入端落地：
/// 首选候选的译文插到候选第 2 位（译注释），选中直接上屏。
pub const ENGINE_VERSION: &str = "v250 2026-11-01 association";

/// 安装目录 = 本 exe 所在目录（打包安装到任意路径都能找到词库/日志）。
fn install_dir() -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| std::path::PathBuf::from("."))
}

fn data_dir() -> std::path::PathBuf {
    install_dir().join("data")
}

fn dict_dir() -> std::path::PathBuf {
    data_dir().join("decoder")
}

fn user_dict_path() -> std::path::PathBuf {
    data_dir().join("user_dict.yaml")
}

/// 读 HKCU\Software\Dadashurufa\DadaIME DWORD
fn reg_dword(name: &str, default: u32) -> u32 {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let root: Vec<u16> = "Software\\Dadashurufa\\DadaIME"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let wide_name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut val: u32 = 0;
    let mut len = core::mem::size_of::<u32>() as u32;
    let ret = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(root.as_ptr()),
            PCWSTR(wide_name.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut val as *mut u32 as *mut _),
            Some(&mut len),
        )
    };
    if ret.is_ok() {
        val
    } else {
        default
    }
}

/// 【v400】写 HKCU\Software\Dadashurufa\DadaIME DWORD（让语言栏右键切的方案与设置页共享同一状态）
fn reg_write_dword(name: &str, value: u32) {
    use windows::core::{w, PCWSTR};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE,
        REG_DWORD, REG_OPTION_NON_VOLATILE,
    };
    let wide_name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let mut key = HKEY::default();
        let ret = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Dadashurufa\\DadaIME"),
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut key,
            None,
        );
        if ret.is_ok() {
            let data = std::slice::from_raw_parts(
                &value as *const u32 as *const u8,
                std::mem::size_of::<u32>(),
            );
            let _ = RegSetValueExW(key, PCWSTR(wide_name.as_ptr()), 0, REG_DWORD, Some(data));
            let _ = RegCloseKey(key);
        }
    }
}

/// 设置 FuzzyConfig bitmask → FuzzyConfig（与 DadaSettings FuzzyBitFromIndex 一致：
/// bit0/1/2/4/5/6/7/8/9/12/14 = z/zh c/ch s/sh h/f n/l r/l an/ang en/eng in/ing ian/iang uan/uang）
fn fuzzy_from_bits(bits: u32) -> ime_core::decoder::engine::FuzzyConfig {
    use ime_core::decoder::engine::FuzzyConfig;
    FuzzyConfig {
        z_zh: bits & 1 != 0,
        c_ch: bits & 2 != 0,
        s_sh: bits & 4 != 0,
        h_f: bits & 16 != 0,
        n_l: bits & 32 != 0,
        r_l: bits & 64 != 0,
        an_ang: bits & 128 != 0,
        en_eng: bits & 256 != 0,
        in_ing: bits & 512 != 0,
        ian_iang: bits & 4096 != 0,
        uan_uang: bits & 16384 != 0,
        ..FuzzyConfig::empty()
    }
}

/// 把注册表设置应用到会话（模糊音 / 每页 / 回车选词 / 繁体初值）
fn reg_str(name: &str) -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let root: Vec<u16> = "Software\\Dadashurufa\\DadaIME"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let wide_name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut buf = [0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    let ret = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(root.as_ptr()),
            PCWSTR(wide_name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut len),
        )
    };
    if ret.is_ok() {
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let s = String::from_utf16_lossy(&buf[..end]).trim().to_string();
        if s.is_empty() { None } else { Some(s) }
    } else {
        None
    }
}

/// 应用注册表配置到会话；返回本次生效的模糊音位图。
///
/// 【v237】`last_bits` = 引擎当前已生效的位图，传 `Some(x)` 时**位图相同就跳过
/// `set_fuzzy_config`**（那是唯一昂贵的一步：重建整个词库的模糊音/拼音/t9/联想索引，
/// 实测 110~260ms，偶发 1.2s）。
///
/// 【为什么必须做这一步】`dada-tsf` 每次 `ActivateEx` 都会发一条 `ReloadConfig`
/// （设计如此：让设置页改的配置热生效），而这条请求在引擎里是**同步持全局锁**处理的。
/// 实测日志 `set_fuzzy_config` 出现 **3546 次**、每次 110~260ms ⇒ 用户切一次窗口
/// 就卡一次。更糟的是 DLL 侧 `request` 超时只有 200ms：一旦重建超过 200ms，那条
/// KeyDown 会被 DLL 判定超时并放行给应用（字母直接进正文），而引擎**照样**把它写进
/// 自己的拼音缓冲 —— 两边状态分叉，用户看到的就是「打一串字，中间冒出重复拼音」。
fn apply_registry_config(s: &mut DesktopSession, last_bits: Option<u32>) -> u32 {
    // 【启动耗时诊断】这段实测占 6.9~8.0s，极不正常 —— 读注册表本身是毫秒级。
    // 头号嫌疑是 `set_fuzzy_config`（要按模糊音配置**重建整个词库的模糊索引**），
    // 这里把它与其余注册表读取分开计时以确认。
    let t_read = std::time::Instant::now();
    let bits = reg_dword("FuzzyConfig", 0x53F7);
    let ps = reg_dword("PageSize", 5) as usize;
    // 【v247 废弃】EnterSelectsCandidate 只保留读取与下发（协议字段），
    // `0x0D` 分支已不再看它：回车固定原样输出拼音（用户 2026-11-01 定案）。
    let enter = reg_dword("EnterSelectsCandidate", 0) != 0;
    let trad = reg_dword("TradMode", 0) != 0;
    let quick = reg_dword("QuickTranslate", 1) != 0;
    let en_completion = reg_dword("EnglishCandidate", 1) != 0;
    let preedit_in_candidate = reg_dword("PinyinInCandidate", 0) != 0;
    let sent = reg_dword("SentenceLearn", 1) != 0;
    // 【v387】中英之间自动补空格，默认关（用户报「中文后打英文凭空多空格」）
    let cn_en_space = reg_dword("CnEnSpace", 0) != 0;
    let lang = reg_str("TranslateTargetLang");
    // 输入方案：Schema 0=全拼 1=双拼；DoublePinyinScheme 0-7 选哪套双拼键位
    let schema = reg_dword("Schema", 0);
    let dp = reg_dword("DoublePinyinScheme", 0);
    // 输入语言：zh=拼音；ja/ko/ru/ug/bo=多语言转写；其余直输
    let input_lang = reg_str("InputLang");
    log::info!("[Startup]   注册表读取 = {:?}", t_read.elapsed());

    if Some(bits) != last_bits {
        let t_fuzzy = std::time::Instant::now();
        s.d().set_fuzzy_config(fuzzy_from_bits(bits));
        log::info!(
            "[Startup]   set_fuzzy_config = {:?} (bits={:#x})",
            t_fuzzy.elapsed(),
            bits
        );
    }

    s.page_size = ps.clamp(3, 9);
    s.enter_selects = enter;
    s.trad_mode = trad;
    s.quick_translate = quick;
    s.en_completion = en_completion;
    s.preedit_in_candidate = preedit_in_candidate;
    s.sentence_enabled = sent;
    s.cn_en_space = cn_en_space;
    if let Some(l) = lang {
        s.translate_lang = l;
    }
    // 输入方案 + 多语言（ime-core 侧早已实现，此处补上注册表→会话的接线）
    // 【v382】0 全拼 / 1 双拼 / 2 五笔（PC 端恢复）；3 及未知值回落全拼
    s.schema = match schema {
        1 => 1,
        2 => 2,
        _ => 0,
    };
    s.dp_scheme = (dp as i32).clamp(0, 7);
    s.d().set_scheme(DoublePinyinScheme::from_i32(s.dp_scheme));
    if let Some(l) = input_lang {
        // 白名单校验：非法值回落 zh（与设置程序 INPUT_LANG_CODES 一致）
        if matches!(l.as_str(), "zh" | "en" | "ja" | "ko" | "ru" | "ug" | "bo" | "fr" | "de" | "es") {
            s.input_lang = l;
        }
    }
    log::info!(
        "[Config] schema={} dp_scheme={} input_lang={}",
        s.schema, s.dp_scheme, s.input_lang
    );
    bits
}

/// 词库启用列表（须在 Dict::load 之前调用）
fn apply_dict_enables() {
    use ime_core::decoder::dict::{set_enabled_custom_dicts, set_enabled_optional_dicts};
    if let Some(ids) = reg_str("EnabledDicts") {
        set_enabled_optional_dicts(&ids);
    }
    if let Some(ids) = reg_str("CustomDicts") {
        set_enabled_custom_dicts(&ids);
    }
}

/// KeyvizEnabled=1 时拉起自研按键显示（dada_keyviz.exe）
fn start_keyviz_if_enabled() {
    if reg_dword("KeyvizEnabled", 0) == 0 {
        return;
    }
    let exe = install_dir().join("dada_keyviz.exe");
    if !exe.exists() {
        return;
    }
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new(exe)
        .creation_flags(0x08000000)
        .spawn();
}

struct Engine {
    sessions: HashMap<u64, DesktopSession>,
    next_sid: u64,
    /// 最近一次按键/请求时间，新连接是否复位会话用
    last_req_ms: u64,
    /// 是否产出联想候选（注册表 `Association`，**v249 起默认开**）。
    ///
    /// v230 曾经默认关掉，理由是当时联想算法给的是「上屏词 + X」机械拼接的垃圾
    /// （`农场` → `农场口 / 农场地 / 农场东站`）。v249 重做了召回：
    /// · 返回的是**续接后缀**而不是整词（「我」→ 知道 / 知道 / 觉得）；
    /// · 三个来源：用户搭配历史（`UserDict::seq`）> 种子表 > 词库后缀扩展，
    ///   后缀还必须**独立成词**、单字后缀要过白名单，垃圾基本出不来；
    /// · 回车 / Esc / 退格在联想态一律**放行**，不再吞键；
    /// · 只有数字键和空格会选联想词（与主流输入法一致）。
    ///
    /// 想关就设 `Association=0`（设置页「上屏后联想」）。游戏通道（sid=0）恒关。
    assoc_enabled: bool,
    /// 【v237】当前已生效的模糊音位图（`FuzzyConfig`）。
    /// 用它判断 `ReloadConfig` 是否**真的**需要重建索引 —— 见
    /// `apply_registry_config` 的注释（每次 `ActivateEx` 都重建 = 切窗口卡顿 +
    /// 超时放行造成重复拼音）。
    fuzzy_bits: u32,
    /// 【v277】上一次真正落盘的个人词库指纹（字节数 + 内容哈希）。
    ///
    /// 为什么需要：**32 个会话共享同一份 `UserDict`（和同一个文件），脏标记却是
    /// 每会话一份**。于是同一份 448KB 词库被轮流序列化写盘 —— 实测 p50 **3 秒
    /// 一次、522MB/小时**，而其中 69% 的写入内容和上一次**完全一样**（用户根本
    /// 没打字）。这既是纯浪费，也让按键查询词频时不断和写盘抢锁。
    ///
    /// 有了指纹：内容未变直接跳过写文件（序列化本身在锁外，成本可忽略）。
    user_dict_stamp: (usize, u64),
    /// 输入统计（字数/词频/速度）。独立成一把锁：
    /// 按键路径只做一次计数自增，HTTP 读快照不跟 32 个会话抢 Engine 大锁。
    stats: Arc<Mutex<StatsStore>>,
    /// 【v355】上一次真正应用 `ReloadConfig` 的时间（ms）。
    ///
    /// 背景（2026-12-05 日志）：宿主（豆包 Chromium）在一次输入里会反复发
    /// `OnSetFocus doc changed`，每次 `ActivateEx` 都带一条 `ReloadConfig`。
    /// 单日实测 809 次，每次都要在**引擎全局锁内**读 9 项注册表 —— 其中一次
    /// 实测耗时 **999ms**，期间所有按键请求在锁外排队，DLL 侧 350ms 判超时后
    /// 吞键重放，用户看到的就是「连打一串字，中间几个字母消失、候选不刷新」。
    /// 配置（模糊音位图/页大小/方案）不会在 1 秒内变两次，节流后语义不变。
    last_reload_ms: u64,
    /// 【v365】纠错词表对应的 `correction.jsonl` 修改时间（秒）。变了才重建。
    corr_stamp: u64,
}

/// 【v365】文件修改时间（秒），拿不到就是 0。
fn corr_mtime(p: &std::path::Path) -> u64 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 内容指纹：448KB 约 0.5ms，比一次磁盘写便宜两个数量级。
fn fast_hash(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

impl Engine {
    fn new(dict: Dict) -> Self {
        // 【启动耗时诊断】把 Engine::new 内部拆开计时。此前只知"词库加载 2.33s"而
        // 整体启动要数十秒，差距必须定位清楚，不能靠推算。
        let t_new = std::time::Instant::now();
        let mut dec = DecoderSession::new(dict);
        // 记录基础词库目录：`remove_user_dict_entry` / `reset_user_dict` 靠它**重建工作
        // 词典**（叠加进 Dict 的权重撤销不了）。安卓与 Linux 都设了，Windows 之前漏了
        // ⇒ 删除只去掉了 user_dict 记录，候选里那个词照旧在。
        dec.set_dict_dir(&dict_dir().to_string_lossy());
        log::info!("[Startup] DecoderSession::new = {:?}", t_new.elapsed());
        // 【v53】无条件 load：load_user_dict 同时记录 user_dict_path，
        // 文件不存在时 from_file 返回空词典但路径已设 → 首次选词 save 才能落盘。
        // 旧版 if exists 判断导致文件从未生成（桌面自学习全部丢失）。
        let t_ud = std::time::Instant::now();
        let user_dict = user_dict_path();
        dec.load_user_dict(&user_dict.to_string_lossy());
        log::info!(
            "[Startup] load_user_dict({}) = {:?}",
            user_dict.display(),
            t_ud.elapsed()
        );
        let mut e = Self {
            sessions: HashMap::new(),
            next_sid: 1,
            last_req_ms: 0,
            assoc_enabled: reg_dword("Association", 1) != 0,
            fuzzy_bits: 0,
            user_dict_stamp: (0, 0),
            stats: Arc::new(Mutex::new(StatsStore::load_from_dir(data_dir()))),
            last_reload_ms: 0,
            corr_stamp: 0,
        };
        // 【v365】纠错词表（`correction.jsonl` → 排序提示）。启动加载一次，
        // 之后靠 `ReloadConfig` 按 mtime 增量重建。
        {
            let p = data_dir().join("correction.jsonl");
            let n = ime_core::tsf_proto::correction_lex_load(&p);
            log::info!("[v365] correction lex loaded {} keys from {}", n, p.display());
            e.corr_stamp = corr_mtime(&p);
        }
        let t_sess = std::time::Instant::now();
        let mut sess = DesktopSession::new(dec);
        log::info!("[Startup] DesktopSession::new = {:?}", t_sess.elapsed());
        let t_reg = std::time::Instant::now();
        e.fuzzy_bits = apply_registry_config(&mut sess, None);
        log::info!("[Startup] apply_registry_config = {:?}", t_reg.elapsed());
        // 【v229】sid=0 **只属于游戏通道**（桌面 TSF 一律用 (pid<<32|tid)）。
        // 【v230】联想开关统一由注册表 `Association` 决定（默认关，理由见
        // `Engine::assoc_enabled` 的注释）；游戏通道无论如何都不要联想。
        sess.association_enabled = false;
        e.sessions.insert(0, sess);
        log::info!("[Startup] Engine::new 合计 = {:?}", t_new.elapsed());
        e
    }

    fn create_session(&mut self) -> u64 {
        let sid = self.next_sid;
        self.next_sid += 1;
        self.ensure_session(sid);
        sid
    }

    /// 按需创建 sid 对应的会话。
    ///
    /// 会话**只独占输入缓冲**（拼音串/候选/翻页/模式标志），解码器（词库、
    /// 自学习）通过 `Arc` 共享 —— 后者 `Dict` 有 55 万词条，每会话克隆一份会
    /// 直接吃掉几百 MB。
    ///
    /// 必须做隔离的原因：原先所有窗口/进程共用 `sid=0`，两个来源同时打字时
    /// 字符会插进彼此的组字串（实测 `nikeyi`+`zzzzzz` → `nzizkzezyziz`）。
    fn ensure_session(&mut self, sid: u64) {
        const MAX_SESSIONS: usize = 32;
        if self.sessions.contains_key(&sid) {
            return;
        }
        let Some((shared, ui)) = self.sessions.get(&0).map(|s| (s.dec.clone(), s.ui_snapshot())) else {
            return;
        };
        if self.sessions.len() >= MAX_SESSIONS {
            // 淘汰一个非 0 的旧会话，防长时间使用堆积
            if let Some(victim) = self
                .sessions
                .keys()
                .copied()
                .filter(|k| *k != 0 && *k != sid)
                .min()
            {
                self.sessions.remove(&victim);
                log::info!("[Session] evicted sid={victim} (limit {MAX_SESSIONS})");
            }
        }
        let mut sess = DesktopSession::new_shared(shared);
        // 只继承纯字段配置（每页候选数/标点/方案/中英…）。
        // 不能调 apply_registry_config：它会重建**共享**词库的模糊音索引
        // （~180ms）和用户词库索引（~140ms），多会话下每个新会话都重建一次
        // ⇒ 每次切窗口首键卡 300ms+。
        sess.apply_ui_snapshot(&ui);
        // 【v230】联想开关（注册表 Association，默认关）对所有新会话一致生效
        sess.association_enabled = self.assoc_enabled;
        log::info!("[Session] created sid={sid} total={}", self.sessions.len() + 1);
        self.sessions.insert(sid, sess);
    }

    /// 把「全局模式」变更应用到**所有**会话。
    ///
    /// 单会话时代这些开关天然全局（就一个会话）。改成按线程分会话以后，
    /// 若只改当前 sid，用户切到别的窗口会发现中/英、标点、方案又退回旧状态
    /// —— 表现为"时好时坏"。所以这些语义必须广播。
    fn broadcast<F: Fn(&mut DesktopSession)>(&mut self, f: F) -> TsfResponse {
        let mut last = TsfResponse::default();
        for s in self.sessions.values_mut() {
            f(s);
            last = s.build_response();
        }
        last
    }

    /// 统计包一层：按键/点选/上屏都在这里记账，业务分支不必各自埋点。
    ///
    /// 只认 `commit_text` 非空这一条判据 —— 它是所有上屏路径（选词、常用语、
    /// 回车直通、游戏通道 SendInput）唯一的汇合点，埋在这里不会漏。
    fn handle(&mut self, req: TsfRequest) -> TsfResponse {
        let is_key = matches!(req, TsfRequest::KeyDown { .. });
        let is_sel = matches!(req, TsfRequest::SelectCandidate { .. });
        // 【v355】慢请求取证：2026-12-05 的「连打时字母消失」只能看到 DLL 侧
        // `req FAILED read (350ms)`，看不出是引擎哪一步慢。这里在**持有引擎锁**
        // 的路径上计时，>30ms 立刻记下请求名与耗时，下一次故障可直接归因。
        let slow_name = req_name(&req);
        let t_handle = std::time::Instant::now();
        let resp = self.handle_inner(req);
        let el = t_handle.elapsed().as_millis();
        if el >= 30 {
            dlog_engine(&format!("[SLOW] req={} {}ms", slow_name, el));
        }
        if let Ok(mut st) = self.stats.lock() {
            if is_key {
                st.on_key();
            }
            if is_sel {
                st.on_selection();
            }
            if !resp.commit_text.is_empty() {
                st.on_commit(&resp.commit_text);
            }
        }
        resp
    }

    fn handle_inner(&mut self, req: TsfRequest) -> TsfResponse {
        // 【多会话】任何带 sid 的请求到达前，先确保该会话存在。
        // sid=0 是引擎自建的主会话（游戏通道/默认），也在 sessions 里。
        if let Some(sid) = req.sid() {
            self.ensure_session(sid);
        }
        self.last_req_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        match req {
            TsfRequest::Ping => {
                let mut r = TsfResponse::default();
                r.handled = true;
                r
            }
            TsfRequest::CreateSession => {
                let mut r = TsfResponse::default();
                r.handled = true;
                r
            }
            TsfRequest::DestroySession { .. } => TsfResponse::default(),
            TsfRequest::KeyDown { sid, vkey, ch, ctrl, shift, alt } => {
                let s = self.sessions.get_mut(&sid);
                match s {
                    Some(s) => s.handle_key(vkey, ch, ctrl, shift, alt),
                    None => TsfResponse::default(),
                }
            }
            TsfRequest::KeyUp { sid, .. } => {
                let s = self.sessions.get_mut(&sid);
                match s {
                    // 【修复】KeyUp 返回会话真实状态而非空默认：
                    // 空默认(handled=false+composing=false)会让 TSF 误判"组词已结束"
                    // 而清掉 composition 引用（孤儿组词 → 组词文本漏进正文，如 w 后漏出 w+我）
                    Some(s) => s.build_response(),
                    None => TsfResponse::default(),
                }
            }
            TsfRequest::SelectCandidate {
                sid,
                index,
                cand_gen,
                expect,
            } => {
                let s = self.sessions.get_mut(&sid);
                match s {
                    Some(s) => {
                        let idx = s.page_offset + index as usize;
                        // 【v364】按「前端看到的那一项文字」定位，而不是死信下标：
                        //   · 那一项还在原位 → 正常选；
                        //   · 被挤到别处（翻页/联想插入）→ 按文字找到它再选，选中的
                        //     仍然是用户看到的词；
                        //   · 全文都找不到（引擎已经重新解码成别的串）→ stale，什么都不选。
                        // 这样迟到的响应、多算一次的联想都不会把正常选词拒掉，
                        // 而"按 3 上屏别的位置的词"依旧被挡住。
                        let pick = if expect.is_empty() {
                            if cand_gen != 0 && cand_gen != s.cand_gen {
                                log::info!(
                                    "[v364] stale select (no expect): gen={cand_gen} cur={} idx={idx}",
                                    s.cand_gen
                                );
                                None
                            } else {
                                Some(idx)
                            }
                        } else {
                            match s.candidates.get(idx) {
                                Some((w, _)) if w == &expect => Some(idx),
                                _ => {
                                    match s.candidates.iter().position(|(w, _)| w == &expect) {
                                        Some(p) => {
                                            log::info!(
                                                "[v364] select by text relocated: {:?} {} -> {}",
                                                expect, idx, p
                                            );
                                            Some(p)
                                        }
                                        None => {
                                            log::info!(
                                                "[v364] stale select (text gone): {:?} idx={} cur_gen={} n={}",
                                                expect, idx, s.cand_gen, s.candidates.len()
                                            );
                                            None
                                        }
                                    }
                                }
                            }
                        };
                        match pick {
                            Some(p) => {
                                // index = 显示下标（与 self.candidates 一致，译文已在列表内）
                                s.select_candidate(p);
                                s.build_response()
                            }
                            None => {
                                let mut r = TsfResponse::default();
                                r.stale = true;
                                r.cand_gen = s.cand_gen;
                                r.preedit = s.preedit_cache.clone();
                                r.composing = !s.pinyin.is_empty();
                                r.ascii_mode = s.ascii_mode;
                                r
                            }
                        }
                    }
                    None => TsfResponse::default(),
                }
            }
            // 【v385】候选右键「固定到首位」
            TsfRequest::PinCandidate { sid, word } => {
                let s = self.sessions.get_mut(&sid);
                match s {
                    Some(s) => {
                        let key = s.pinyin.clone();
                        if key.is_empty() || word.is_empty() {
                            let mut r = TsfResponse::default();
                            r.ok = false;
                            return r;
                        }
                        {
                            let dec_arc = s.dec.clone();
                            let mut g = dec_arc.lock().unwrap_or_else(|e| e.into_inner());
                            g.user_dict.pin(&key, &word);
                            s.user_dict_dirty = true;
                            g.save_user_dict();
                        }
                        log::info!("[v385] pin candidate key={key:?} word={word:?}");
                        let mut r = s.build_response();
                        r.ok = true;
                        r
                    }
                    None => TsfResponse::default(),
                }
            }
            // 【v385】候选右键「删除该候选」
            TsfRequest::BlockCandidate { sid, word } => {
                let s = self.sessions.get_mut(&sid);
                match s {
                    Some(s) => {
                        let key = s.pinyin.clone();
                        if key.is_empty() || word.is_empty() {
                            let mut r = TsfResponse::default();
                            r.ok = false;
                            return r;
                        }
                        {
                            let dec_arc = s.dec.clone();
                            let mut g = dec_arc.lock().unwrap_or_else(|e| e.into_inner());
                            g.user_dict.block(&key, &word);
                            s.user_dict_dirty = true;
                            g.save_user_dict();
                        }
                        log::info!("[v385] block candidate key={key:?} word={word:?}");
                        let mut r = s.build_response();
                        r.ok = true;
                        r
                    }
                    None => TsfResponse::default(),
                }
            }
            TsfRequest::PageUp { sid } => {
                let s = self.sessions.get_mut(&sid);
                match s {
                    Some(s) => {
                        let ps = s.page_size.max(1) * 5;
                        s.page_offset = s.page_offset.saturating_sub(ps);
                        s.last_handled = true;
                        s.build_response()
                    }
                    None => TsfResponse::default(),
                }
            }
            TsfRequest::PageDown { sid } => {
                let s = self.sessions.get_mut(&sid);
                match s {
                    Some(s) => {
                        let ps = s.page_size.max(1) * 5;
                        if s.page_offset + ps < s.candidates.len() {
                            s.page_offset += ps;
                        }
                        s.last_handled = true;
                        s.build_response()
                    }
                    None => TsfResponse::default(),
                }
            }
            TsfRequest::Reset { sid } => {
                let s = self.sessions.get_mut(&sid);
                match s {
                    Some(s) => {
                        // 【句级学习】Reset = 句子边界：先结算输入框片段链
                        // （学到了会置脏，下面紧接着落盘，不丢）
                        s.sentence_flush_own();
                        s.pinyin.clear();
                        s.en_input.clear();
                        s.d().reset();
                        s.candidates.clear();
                        s.page_offset = 0;
                        s.pending_commit = None;
                        s.association_active = false;
                        // 【v385】失焦复位：引号开合与尾部上下文一并清空（换窗口后
                        // 光标前是什么字符已不可知，不能沿用上一个窗口的尾部）
                        s.cn_quote_open = false;
                        s.cn_quote_single_open = false;
                        s.raw_tail.clear();
                        s.raw_tail_ms = 0;
                        // 【v53】失焦复位前落盘自学习（限频 3s 内未写的脏数据不丢）
                        s.flush_user_dict();
                        s.last_handled = true;
                        s.build_response()
                    }
                    None => TsfResponse::default(),
                }
            }
            TsfRequest::Commit { sid } => {
                let s = self.sessions.get_mut(&sid);
                match s {
                    Some(s) => {
                        // 英文补全态下尚未选词的字母串存在 en_input；Ctrl+Space 切回中文时
                        // 必须把它原样上屏，不能随 SetAsciiMode 一起清掉（曾经导致已打英文消失）。
                        let text = if s.ascii_mode && !s.en_input.is_empty() {
                            let raw = std::mem::take(&mut s.en_input);
                            s.candidates.clear();
                            s.page_offset = 0;
                            s.highlight = 0;
                            raw
                        } else {
                            std::mem::take(&mut s.pinyin)
                        };
                        s.d().reset();
                        // 【句级学习】上屏的是拼音原文（字母串）→ 纯断句符
                        // （内部学到东西会自己置脏）
                        let _ = s.sentence_push_own(&text, "", false);
                        s.pending_commit = Some(text);
                        s.last_handled = true;
                        s.build_response()
                    }
                    None => TsfResponse::default(),
                }
            }
            TsfRequest::SetAsciiMode { ascii, .. } => self.broadcast(|s| {
                s.ascii_mode = ascii;
                s.en_input.clear();
                s.candidates.clear();
                s.page_offset = 0;
                s.highlight = 0;
                s.last_handled = true;
            }),
            TsfRequest::ToggleFullShape { sid } => {
                let v = !self.sessions.get(&sid).map(|s| s.full_shape).unwrap_or(false);
                self.broadcast(|s| {
                    s.full_shape = v;
                    s.last_handled = true;
                })
            }
            TsfRequest::TogglePunctMode { sid } => {
                let v = !self.sessions.get(&sid).map(|s| s.punct_mode).unwrap_or(true);
                self.broadcast(|s| {
                    s.punct_mode = v;
                    s.last_handled = true;
                })
            }
            TsfRequest::ToggleTradMode { sid } => {
                let v = !self.sessions.get(&sid).map(|s| s.trad_mode).unwrap_or(false);
                self.broadcast(|s| {
                    s.trad_mode = v;
                    s.last_handled = true;
                })
            }
            TsfRequest::CycleSchema => {
                // 【v382】方案环：全拼 → 双拼 → 五笔 → 全拼
                // （笔画仍退役；五笔 2026-12-09 在 PC 端恢复）
                let base = self
                    .sessions
                    .get(&0)
                    .map(|s| match s.schema {
                        0 => 1,
                        1 => 2,
                        _ => 0,
                    })
                    .unwrap_or(1);
                // 【v400】持久化到注册表，避免下一次 ReloadConfig 按旧注册表把方案改回去
                reg_write_dword("Schema", base as u32);
                self.broadcast(|s| {
                    s.schema = base;
                    // 解码器必须同步：set_scheme 决定键码→拼音的展开方式，
                    // 只翻 s.schema 不改 dec 会导致界面显示双拼、实际仍按全拼解码
                    s.d().set_scheme(DoublePinyinScheme::from_i32(s.dp_scheme));
                    s.pinyin.clear();
                    s.d().reset();
                    s.candidates.clear();
                    s.page_offset = 0;
                    s.last_handled = true;
                })
            }
            TsfRequest::SetSchema { schema, .. } => {
                // 只认 0（全拼）/1（双拼）/2（五笔）；3 及未知值一律全拼（笔画仍退役）
                let target = match schema {
                    1 => 1,
                    2 => 2,
                    _ => 0,
                };
                // 【v400】与语言栏右键菜单 / 设置页共用注册表状态：任何入口切方案都持久化
                reg_write_dword("Schema", target as u32);
                self.broadcast(|s| {
                    s.schema = target;
                    // 同步解码器方案（dp_scheme 由注册表/设置页决定，不随此请求变）
                    s.d().set_scheme(DoublePinyinScheme::from_i32(s.dp_scheme));
                    s.pinyin.clear();
                    s.d().reset();
                    s.candidates.clear();
                    s.page_offset = 0;
                    s.last_handled = true;
                })
            }
            TsfRequest::ReloadConfig => {
                // 【v355】节流：1 秒内重复的 ReloadConfig 直接吃掉。
                //
                // 每次 `ActivateEx` 都会发这条（设计如此，让设置页热生效），但宿主
                // 在一次输入里可能连着发十几条（豆包 Chromium 的 `OnSetFocus doc
                // changed` 风暴，单日 1168 次）。读 9 项注册表在引擎全局锁内执行，
                // 实测有一次 **999ms**，期间所有按键排队超时 → 字母被吞。
                // 配置不会在 1s 内变两次；设置页保存后最多晚 1s 生效。
                let now_reload = now_ms();
                if self.last_reload_ms != 0
                    && now_reload.saturating_sub(self.last_reload_ms) < 1000
                {
                    let mut r = TsfResponse::default();
                    r.handled = true;
                    return r;
                }
                self.last_reload_ms = now_reload;
                // 【v365】纠错词表：`correction.jsonl` 变了才重建（mtime 判断，
                // 文件可能几百 KB，不跟着每次激活读）。设置页/纠错样本更新后
                // 最多 1 秒生效。
                {
                    let p = data_dir().join("correction.jsonl");
                    let mt = corr_mtime(&p);
                    if mt != self.corr_stamp {
                        let n = ime_core::tsf_proto::correction_lex_load(&p);
                        self.corr_stamp = mt;
                        log::info!("[v365] correction lex reloaded {} keys", n);
                    }
                }
                // 完整重载（含重建模糊音/用户词索引）只在主会话做一次 ——
                // 那些索引在共享解码器上，重建一次就够，重复做纯属白烧 300ms。
                //
                // 【v237】但"每次 ActivateEx 都重建"是不行的：DLL 每次激活都会发
                // 这条请求，实测 1744 次 / 累计 260s 持锁。`apply_registry_config`
                // 现在按 `fuzzy_bits` 幂等，位图没变就只做毫秒级的字段同步。
                let last_bits = self.fuzzy_bits;
                let mut new_bits = last_bits;
                if let Some(base) = self.sessions.get_mut(&0) {
                    new_bits = apply_registry_config(base, Some(last_bits));
                }
                self.fuzzy_bits = new_bits;
                // 【v230】设置页改完 Association 后热生效（不用重启引擎）
                self.assoc_enabled = reg_dword("Association", 1) != 0;
                for (sid, s) in self.sessions.iter_mut() {
                    // sid=0 是游戏通道，永远不要联想
                    s.association_enabled = *sid != 0 && self.assoc_enabled;
                }
                let ui = self.sessions.get(&0).map(|s| s.ui_snapshot());
                if let Some(ui) = ui {
                    for (sid, s) in self.sessions.iter_mut() {
                        if *sid != 0 {
                            s.apply_ui_snapshot(&ui);
                        }
                    }
                }
                let mut r = TsfResponse::default();
                r.handled = true;
                r
            }
            TsfRequest::DeleteUserEntry { mode, key, word } => {
                let mut r = TsfResponse::default();
                if let Some(s) = self.sessions.get_mut(&0) {
                    r.ok = s.d().remove_user_dict_entry(mode, &key, &word);
                    // 该方法内部已同步 save_user_dict：清掉脏标，别让后台线程再写一遍
                    s.user_dict_dirty = false;
                    if r.ok {
                        drop_composition(s);
                    }
                }
                dlog_engine(&format!(
                    "DeleteUserEntry mode={} key={} word={} -> ok={}",
                    mode, key, word, r.ok
                ));
                r
            }
            TsfRequest::ClearUserDict => {
                if let Some(s) = self.sessions.get_mut(&0) {
                    s.d().reset_user_dict();
                    s.user_dict_dirty = false;
                    drop_composition(s);
                }
                dlog_engine("ClearUserDict -> user_dict emptied");
                let mut r = TsfResponse::default();
                r.handled = true;
                r.ok = true;
                r
            }
            TsfRequest::CompactUserDict {} => {
                let mut r = TsfResponse::default();
                r.handled = true;
                if let Some(s) = self.sessions.get_mut(&0) {
                    let (before, after) = s.d().compact_user_dict();
                    s.user_dict_dirty = false;
                    drop_composition(s);
                    r.ok = true;
                    dlog_engine(&format!(
                        "CompactUserDict -> P entries {} -> {}",
                        before, after
                    ));
                }
                r
            }
            // 【v388】跨端词库同步：在引擎内存态合并并落盘（带 journal 完整性），再回传完整快照。
            // 不能让 dada_sync 直接改文件：引擎内存态会在下次落盘时把外部合并结果覆盖掉。
            TsfRequest::MergeUserDict { entries } => {
                let mut r = TsfResponse::default();
                r.handled = true;
                if let Some(s) = self.sessions.get_mut(&0) {
                    let changed = s.d().merge_user_dict_entries(&entries);
                    if changed > 0 {
                        log::info!("[SYNC] 引擎合并对端词库: {} 条目变更", changed);
                    }
                    s.user_dict_dirty = false;
                    r.ok = true;
                    r.user_dict_snapshot = s.d().user_dict_snapshot();
                }
                r
            }
            TsfRequest::GetState { sid } => {
                let s = self.sessions.get_mut(&sid);
                match s {
                    Some(s) => s.build_response(),
                    None => TsfResponse::default(),
                }
            }
            // 【v349】退格回溯：前端撤回已上屏的字之后，把那次提交前的拼音放回来重选
            TsfRequest::SetPreedit { sid, pinyin } => {
                let s = self.sessions.get_mut(&sid);
                match s {
                    Some(s) => s.set_preedit(&pinyin),
                    None => TsfResponse::default(),
                }
            }
        }
    }
}

/// 丢掉当前组词状态。词典被**整体换掉**后（删除/清空自学习词条会重建工作词典），
/// 会话里那批按旧词典算出来的候选、翻页位置、待上屏文本一律作废 —— 继续用就是把
/// 用户眼前那几个字挂在一段已经不存在的输入上。
fn drop_composition(s: &mut DesktopSession) {
    s.pinyin.clear();
    s.d().reset();
    s.candidates.clear();
    s.page_offset = 0;
    s.pending_commit = None;
}

/// 取引擎全局锁 —— **毒化也必须继续服务**。
///
/// 实机事故：删除自学习词条会让工作词典整体换掉（`from_rime_dict_dir`），过程中
/// 任何一次 panic 都会毒化这把锁；原先 `handle_client` 两处都是 `lock().unwrap()`，
/// 于是之后**每条新连接**一进来就在这行炸掉线程 → socket 被立刻关闭（客户端只看到
/// ConnectionReset）。进程还活着、端口还在 Listen，但输入法彻底失能，除非重启进程
/// ——而引擎由 LocalSystem 的 guard 看着，普通程序根本重启不了它。
/// 按键服务不能因为一次内部 panic 就永久变砖，所以这里显式接受 `into_inner()`。
fn engine_lock(engine: &Arc<Mutex<Engine>>) -> std::sync::MutexGuard<'_, Engine> {
    engine.lock().unwrap_or_else(|p| p.into_inner())
}

/// 【v239】日志写入器：**保持文件句柄**，超 8MB 自动轮转。
///
/// 旧实现每条日志 `OpenOptions::open()` + `write` + 隐式 close：
///   · 每次都是一次完整的 create/open 系统调用 + 元数据操作，Windows Defender 还会
///     对**每次打开**做一遍扫描 ⇒ 单条日志 0.1~5ms，偶发 100ms+；
///   · `dada_req.log` 在每个请求的**响应之后、下一次读之前**写一条（同一连接线程），
///     于是"上一个键的日志"直接串进"下一个键的延迟"——这就是用户看到的
///     「打字偶尔卡 200ms、按键被吞」。
/// 现在句柄常开，写入退化为一次 write()；超过 8MB 轮转成 `*.old.log`。
mod logfile {
    use std::fs::{File, OpenOptions};
    use std::io::Write;
    use std::path::PathBuf;
    use std::sync::Mutex;

    const MAX_BYTES: u64 = 8 * 1024 * 1024;
    /// 队列上限：超了丢最老的（日志而已，绝不因为写不出去把内存吃光）
    const QUEUE_CAP: usize = 8192;

    struct Entry {
        key: String,
        file: Option<File>,
        written: u64,
    }

    static TABLE: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
    /// 【v356】待写队列 —— 按键路径只做一次 push（微秒级），绝不碰文件系统。
    ///
    /// 2026-12-06 02:16 实证：`[SLOW] req=Reset 38ms`（Reset 分支只有几次
    /// `String::clear`，不可能算 38ms）、`req=KeyDown 158ms`。同一条线程里的
    /// 唯一重活是 `logfile::append` 的同步 `write_all` —— 全局一把 TABLE 锁，
    /// 任意一个有日志要写的线程被杀软/磁盘拖住 30ms，其它线程（包括正在持
    /// **引擎大锁**处理按键的那条）就一起排 30ms。用户看到的是连打 14 个键、
    /// 14 个都 350ms 超时被吞（`letter eaten` ×14）。
    /// 改成"入队 + 后台 100ms 批量写"后，按键路径与磁盘彻底解耦。
    static QUEUE: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

    /// 入队（非阻塞）。`dir` 保留是为了调用点不用改。
    pub fn append(_dir: &std::path::Path, name: &str, text: &str) {
        let mut q = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
        if q.len() >= QUEUE_CAP {
            q.remove(0);
        }
        q.push((name.to_string(), text.to_string()));
    }

    /// 后台刷盘线程：100ms 一次，把队列按文件分组一次性写出去。
    ///
    /// 只在主进程启动时拉起一条；不持引擎锁、不持会话锁。
    pub fn start_flusher(dir: PathBuf) {
        std::thread::spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let batch = {
                let mut q = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
                std::mem::take(&mut *q)
            };
            if batch.is_empty() {
                continue;
            }
            drain(&dir, batch);
        });
    }

    /// 退出前把队列写干净（进程要走了，最多等这一次）。
    pub fn flush_now(dir: &std::path::Path) {
        let batch = {
            let mut q = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *q)
        };
        if !batch.is_empty() {
            drain(dir, batch);
        }
    }

    fn drain(dir: &std::path::Path, batch: Vec<(String, String)>) {
        let mut table = TABLE.lock().unwrap_or_else(|e| e.into_inner());
        for (name, text) in batch {
            let idx = match table.iter().position(|e| e.key == name) {
                Some(i) => i,
                None => {
                    table.push(Entry {
                        key: name.clone(),
                        file: None,
                        written: 0,
                    });
                    table.len() - 1
                }
            };
            let entry = &mut table[idx];
            if entry.file.is_none() {
                let path = dir.join(&name);
                let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                if size > MAX_BYTES {
                    // 轮转：保留上一代，避免无限增长拖慢一切（旧日志曾涨到 78MB）
                    let old = dir.join(format!("{name}.old"));
                    let _ = std::fs::remove_file(&old);
                    let _ = std::fs::rename(&path, &old);
                    entry.written = 0;
                } else {
                    entry.written = size;
                }
                entry.file = OpenOptions::new().create(true).append(true).open(&path).ok();
            }
            if let Some(f) = entry.file.as_mut() {
                if f.write_all(text.as_bytes()).is_ok() {
                    entry.written = entry.written.saturating_add(text.len() as u64);
                } else {
                    entry.file = None; // 句柄坏了（被删/盘满）：下次重开
                }
            }
            if entry.written > MAX_BYTES {
                entry.file = None; // 触顶：下次写入时轮转
            }
        }
    }
}

fn dlog_engine(msg: &str) {
    logfile::append(
        &data_dir(),
        "dada_engine.log",
        &format!("[{}] {}\n", chrono_lite(), msg),
    );
}

fn handle_client<S: Read + Write>(mut stream: S, engine: Arc<Mutex<Engine>>) {
    // 新连接：仅在「空闲 >5s」时复位共享会话。
    // 旧逻辑每次连接都复位 → 其它进程（explorer/steam/searchhost）连上来
    // 会把正在输入的候选清掉（约几秒后候选窗自己消失）。
    {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let mut eng = engine_lock(&engine);
        let idle = now.saturating_sub(eng.last_req_ms);
        if eng.last_req_ms == 0 || idle > 5000 {
            if let Some(s) = eng.sessions.get_mut(&0u64) {
                // 【句级学习】新连接空闲复位也是句子边界：先结算再清
                s.sentence_flush_own();
                // 【v237】这里**不能**调 `flush_user_dict()`：
                // 它会在引擎全局锁内序列化整个个人词库（实测 439KB YAML，50~150ms）。
                // 而这条路径的触发频率极高（每次空闲 >5s 后的第一条新连接 = 用户
                // 切一次程序就来一次），持锁期间所有 KeyDown 排队，而 DLL 侧超时
                // 只有 200ms ⇒ 直接被判超时放行，用户看到"切到别的软件后打不出中文，
                // 等一会儿才恢复"。改成只把落盘时间戳清零，交给后台 saver 线程
                // 在锁外序列化 —— 语义不变（照旧会落盘），时长不落在按键路径上。
                if s.user_dict_dirty {
                    s.last_save_ms = 0;
                }
                s.pinyin.clear();
                s.d().reset();
                s.candidates.clear();
                s.page_offset = 0;
                s.pending_commit = None;
            }
            dlog_engine(&format!("new conn idle={}ms -> reset session", idle));
        }
    }
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                // 处理缓冲中所有完整帧
                loop {
                    match decode_request(&buf) {
                        Some((req, consumed)) => {
                            buf.drain(..consumed);
                            let resp = {
                                let t_w = std::time::Instant::now();
                                let mut eng = engine_lock(&engine);
                                // 【v389 诊断】锁外排队时间：若这里慢而 [SLOW] req 不慢，
                                // 说明是别的线程（tick/落盘/...）长时间占着引擎大锁。
                                let wait = t_w.elapsed().as_millis();
                                if wait >= 30 {
                                    dlog_engine(&format!("[SLOW-LOCK] req={} wait={}ms", req_name(&req), wait));
                                }
                                eng.handle(req.clone())
                            };
                            let frame = encode_response(&resp);
                            if stream.write_all(&frame).is_err() {
                                return;
                            }
                            // 【v47 性能】请求日志移到响应写回之后——原先它在 write_all 前
                            // 做文件 open/append/close，直接串进"收到键→发出回复"的延迟里。
                            // 回复先走，日志后补，按键路径少一次同步文件 I/O。
                            // 【v239】句柄常开（见 logfile 模块）：旧实现每请求 open/close 一次，
                            // 13MB 日志 + Defender 扫描 ⇒ 偶发 100~200ms，正好卡在
                            // "上一条日志 → 读下一个请求"之间，表现为按键被吞。
                            {
                                let commit_show: String = resp.commit_text.chars().take(24).collect();
                                // 【v238】事件日志里必须带上**是哪个键**。旧格式只有
                                // `req=KeyDown`，回车（0x0D）/ 空格（0x20）/ 退格（0x08）
                                // 全长得一样 —— 用户三次报「回车/AI/空格」类问题时
                                // 都只能靠时间戳猜是哪个键，白白多绕几轮。
                                let key_desc = match &req {
                                    ime_core::tsf_proto::TsfRequest::KeyDown { vkey, ch, .. } => {
                                        if *vkey == 0x0D { " vk=CR".to_string() }
                                        else if *vkey == 0x20 { " vk=SPACE".to_string() }
                                        else if *vkey == 0x08 { " vk=BKSP".to_string() }
                                        else { format!(" vk=0x{vkey:02X} ch={ch:?}") }
                                    }
                                    ime_core::tsf_proto::TsfRequest::SelectCandidate { index, .. } => format!(" idx={index}"),
                                    _ => String::new(),
                                };
                                let line = format!("{} req={} handled={} composing={} preedit={:?} candidates={} commit={:?}{}\n", chrono_lite(), req_name(&req), resp.handled, resp.composing, resp.preedit, resp.candidates.len(), commit_show, key_desc);
                                logfile::append(&data_dir(), "dada_req.log", &line);
                            }
                        }
                        None => break,
                    }
                }
            }
            Err(_) => break,
        }
    }
}

/// 【启动优化】偏僻库后台加载。
///
/// 背景：`core.dict` 已按词频拆成「常用库」10.99 万条（覆盖 96.5% 使用量）+
/// `core_rare.dict` 偏僻库 45.69 万条。引擎启动只**同步**加载常用库，
/// 实测启动从 2.8s 降到 **1.4s**（解析 1.16s -> 0.21s）；偏僻库在本线程后台
/// 分块解析并追加进**同一份**词库，追加完即与拆分前的完整词库等价。
///
/// 三个关键设计：
///   · **单字全部留在常用库** → 音节的单字集合从启动起就完整，
///     任何拼音都能识别，被推迟的只是多音节「词」的候选。
///   · **分块 + 块间释放锁**：每块 2 万行，解析完立即放开 Engine 互斥锁，
///     让按键请求穿插进来。每块约 40ms → 最坏只给某一次按键加约 40ms，
///     而不是让整个 ~0.95s 的加载堵在按键前面。
///   · **反查表只建一次**：`word_pool_index()` 建 21 万条表约 50ms，跨块复用；
///     若每块重建，23 块白多花 1s 以上。
/// 词库分层部署自检。
///
/// 分层后 core.dict（常用，约 2.4MB）+ core_rare.dict（偏僻，约 11MB）必须成对存在。
/// 若打包漏拷 core_rare.dict，设备上表现为「常用词正常、生僻词全部打不出」，
/// 且毫无报错 —— 极难排查。这里用文件尺寸区分两种 core.dict：
///   分层版 约 2.4MB   完整版 约 13.5MB（阈值取 3MB）
/// 一旦「偏小却无 rare」，说明装包漏文件，直接报 error。
fn check_dict_layering() {
    let dir = dict_dir();
    let core = dir.join("core.dict");
    let rare = dir.join("core_rare.dict");
    let sz = |p: &std::path::Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    let core_sz = sz(&core);
    if rare.exists() {
        log::info!(
            "[Startup] 词库分层正常: core.dict {} B + core_rare.dict {} B",
            core_sz,
            sz(&rare)
        );
        return;
    }
    if core_sz == 0 {
        log::error!("[Startup] core.dict 缺失或不可读: {}", core.display());
        return;
    }
    if core_sz < 3_000_000 {
        log::error!(
            "[Startup] !! 部署错误 !! core.dict 只有 {} B（分层版），却找不到 core_rare.dict",
            core_sz
        );
        log::error!(
            "[Startup] !! 偏僻词将全部缺失 —— 安装包漏拷 core_rare.dict，请检查打包 staging 是否整目录拷贝"
        );
    } else {
        log::info!(
            "[Startup] core.dict 为完整版（{} B），无需 core_rare.dict",
            core_sz
        );
    }
}

fn spawn_rare_loader(engine: std::sync::Arc<std::sync::Mutex<Engine>>) {
    // 【可开关】偏僻库是可选词库：注册表 LoadRareDict=0 时不加载 → 完全不占内存。
    // 实测偏僻库 456,851 条；其数据形状（长拼音 + 键几乎不重复）使得
    // 「按需分片加载」不划算（见本文件上方 spawn_rare_loader 前的说明），
    // 因此改为整体可开关 —— 这也是最直接、零风险的省内存手段。
    let enabled = reg_dword("LoadRareDict", 1) != 0;
    if !enabled {
        log::info!("[Startup] LoadRareDict=0：偏僻库不加载（省内存模式，生僻词不可用）");
        return;
    }
    std::thread::spawn(move || {
        let path = dict_dir().join("core_rare.dict");
        let content = match std::fs::read_to_string(&path) {
            Ok(c) => c,
            Err(_) => {
                log::info!("[Startup] 未发现 core_rare.dict，偏僻库后台加载跳过");
                return;
            }
        };
        let t0 = std::time::Instant::now();
        let mut idx = {
            let eng = match engine.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            match eng.sessions.get(&0) {
                Some(s) => s.d().dict.word_pool_index(),
                None => return,
            }
        };
        let lines: Vec<&str> = content.lines().collect();
        const CHUNK_LINES: usize = 20_000;
        let mut done = 0usize;
        for chunk in lines.chunks(CHUNK_LINES) {
            let mut block = String::with_capacity(chunk.iter().map(|l| l.len() + 1).sum());
            for l in chunk {
                block.push_str(l);
                block.push('\n');
            }
            {
                let mut eng = match engine.lock() {
                    Ok(g) => g,
                    Err(_) => return,
                };
                if let Some(s) = eng.sessions.get_mut(&0) {
                    ime_core::decoder::dict::parse_dict_lines(&mut s.d().dict, &mut idx, &block);
                }
            } // 立即释放锁，按键请求可穿插
            done += chunk.len();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        {
            let mut eng = match engine.lock() {
                Ok(g) => g,
                Err(_) => return,
            };
            if let Some(s) = eng.sessions.get_mut(&0) {
                s.d().dict.reap_after_append();
            }
        }
        log::info!("[Startup] 偏僻库后台加载完成: {} 行, 耗时 {:?}", done, t0.elapsed());
    });
}

/// 个人词库落盘的合并窗口（ms）。
///
/// 【v234】3s → 15s。实测用户词库已长到 **433KB**，而旧代码每 3 秒就序列化一次，
/// 且序列化在**引擎全局锁内**执行 ⇒ 按键请求被挡在锁外；DLL 侧 200ms 超时后断连，
/// 重连的新请求与旧连接上尚未处理完的请求抢同一会话，落库顺序由抢锁决定
/// （日志实测 `z,h,e,z,h,o,n,g` 变成 `z h e h z o n g`，两键间隔仅 15ms）。
/// 合并窗口只是减频，真正的护栏是下面的 IDLE 门槛。
/// 【v384】15s → 60s。词库已长到 900KB，15 秒一落盘意味着只要用户停手 1.5 秒就
/// 全量重写一遍（实测一天约 1900 次、每次几百 ms 的 TSV 拼接）。退出/换文档仍走
/// 立即落盘，最坏只丢最近 60 秒的自学习。
const USER_DICT_SAVE_MERGE_MS: u64 = 60_000;

/// 距最后一次按键/请求不足这个时长就**不落盘**：序列化大词库会占用引擎锁，
/// 绝不能发生在用户正在打字的时候。用户停手 1.5s 后才会真正写盘，
/// 而失焦/换文档/退出走的仍是 `flush_user_dict()` 的立即落盘路径，不会丢词。
const USER_DICT_SAVE_IDLE_MS: u64 = 5_000;

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// 取一份到期该落盘的个人词库：判脏 + 序列化 + 清脏都在引擎锁内（构造文本约几毫秒），
/// **写文件由调用方在锁外做**。返回 (会话 id, 路径, 内容)；没有到期项返回 None。
fn take_pending_user_dict(engine: &Arc<Mutex<Engine>>) -> Option<(u64, String, String, u64)> {
    // ① 快路径：全局锁内只做判断 + 克隆一份 dec 的 Arc 指针（微秒级）。
    //    【v234】旧实现在这一步就把 433KB 词库序列化完（持全局锁），
    //    直接阻塞所有会话的按键请求；现在把序列化挪到锁外。
    //
    //    【v277】**所有**到期脏会话一次性对齐清掉，不是只处理第一个。
    //    它们共享同一个 `UserDict` 和同一个文件，让每个会话各自排队写一遍，
    //    就是把同一份内容重复写 32 次（实测 p50 3 秒一次）。这里统一把
    //    `last_save_ms` 推到 now，之后它们要再脏 + 再过 15 秒才会重新到期。
    let (sid, dec) = {
        let mut eng = engine.lock().ok()?;
        let now = now_ms();
        // 正在打字：一句都不写，等用户停手。这是 v234 的核心护栏。
        if now.saturating_sub(eng.last_req_ms) < USER_DICT_SAVE_IDLE_MS {
            return None;
        }
        let mut first = None;
        for (sid, s) in eng.sessions.iter_mut() {
            if !s.user_dict_dirty || now.saturating_sub(s.last_save_ms) < USER_DICT_SAVE_MERGE_MS {
                continue;
            }
            s.user_dict_dirty = false;
            s.last_save_ms = now;
            if first.is_none() {
                first = Some((*sid, s.dec.clone()));
            }
        }
        first?
    };
    // ② 【v404】锁内不再 clone 整份 UserDict（26k 词条 clone 在内存紧张时实测
    //    11.6 秒，期间按键全部超时）；改为只顺读序列化出 ~1.5MB 文本，写盘仍在
    //    锁外。返回值多带一个 journal 字节长度：全量落盘成功后只截掉这段前缀。
    let t_c = std::time::Instant::now();
    let (path, out, jlen) = {
        let mut d = dec.lock().unwrap_or_else(|e| e.into_inner());
        let waited = t_c.elapsed().as_millis();
        if waited >= 20 {
            log::info!("[SLOW-SNAP] dec lock wait={}ms", waited);
        }
        let r = d.serialize_user_dict_for_save()?;
        let ser_ms = t_c.elapsed().as_millis().saturating_sub(waited);
        if ser_ms >= 20 {
            log::info!("[SLOW-SNAP] snapshot serialize={}ms", ser_ms);
        }
        r
    };
    // ③ 【v277】内容与上次落盘完全一致 ⇒ 不写。
    //    实测 69% 的写入都属于这一类（用户没打字，只是脏标记被反复置起）。
    let stamp = (out.len(), fast_hash(&out));
    {
        let mut eng = engine.lock().ok()?;
        if eng.user_dict_stamp == stamp {
            dlog_engine(&format!(
                "user_dict unchanged ({}B) -> skip write",
                out.len()
            ));
            return None;
        }
        eng.user_dict_stamp = stamp;
    }
    Some((sid, path, out, jlen))
}

/// 同步冲刷所有会话的未落盘自学习（进程退出前的最后机会，量小、不在按键路径上）。
fn flush_all_user_dict(engine: &Arc<Mutex<Engine>>) {
    let mut dirty = 0usize;
    if let Ok(mut eng) = engine.lock() {
        for s in eng.sessions.values_mut() {
            // 【句级学习】退出前最后结算一次（换件/注销时句子可能还没断）
            s.sentence_flush_own();
            if s.user_dict_dirty {
                dirty += 1;
            }
            s.flush_user_dict();
        }
        // 统计也趁这次收尾：退出最多丢 20 秒（定时器还没轮到的那一段）
        if let Ok(mut st) = eng.stats.lock() {
            st.save();
        }
    }
    // 换件退出走的就是这条；留一行取证，否则"升级有没有吃掉尾部词条"无从判断
    dlog_engine(&format!("user_dict flush before exit (dirty_sessions={})", dirty));
}

/// 【自学习不丢尾部】个人词库的写盘统一由这条线程负责，按键路径只标脏。
///
/// 为什么非得单独有一条线程：打完最后一个词时，`dada-tsf` 明确**不发 Reset**
/// （`after_select` 的「绝不 Reset：超时会把剩余分词冲掉」），于是这条学习只置了
/// `user_dict_dirty`，要等到下一次失焦/换文档/新连接空闲 >5s 才落盘。期间引擎被
/// 升级替换、进程被回收或注销，尾部词条就永远丢了（Linux 用同一口径的后台线程
/// 解决，见 ime-linux 的 `schedule_user_dict_save`）。
/// 【v386 / #41】单例 UI 进程看护：拉起同目录 dada_ui.exe（全局热键 Ctrl+Alt+H +
/// 手写悬浮窗）。UI 进程自己用命名互斥体保证按登录会话单例；这里负责
/// 「引擎在 → UI 就在」：UI 退出或被结束后 800ms 重拉。
/// 找不到 dada_ui.exe（老安装 / 只跑了引擎的开发目录）就安静循环等待。
#[cfg(windows)]
fn spawn_ui_watchdog() {
    let _ = std::thread::Builder::new()
        .name("dada-ui-watchdog".into())
        .spawn(|| {
            let exe = match std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.join("dada_ui.exe")))
            {
                Some(p) => p,
                None => return,
            };
            loop {
                if exe.is_file() {
                    match std::process::Command::new(&exe).spawn() {
                        Ok(mut child) => {
                            let _ = child.wait();
                        }
                        Err(e) => {
                            log::warn!("[UI] spawn dada_ui failed: {e}");
                        }
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(800));
            }
        });
}

fn spawn_user_dict_saver(engine: Arc<Mutex<Engine>>) {
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(1000));
        // 句级学习空闲结算：用户打完点鼠标发送/切窗，没有 Enter/Reset 也能
        // 在空闲 10s 后学到（1s tick，最坏 11s 延迟）
        {
            let t_tick = std::time::Instant::now();
            tick_sentence_learners(&engine);
            let el = t_tick.elapsed().as_millis();
            if el >= 30 {
                dlog_engine(&format!("[SLOW-TICK] tick_sentence_learners={}ms", el));
            }
        }
        let Some((sid, path, out, jlen)) = take_pending_user_dict(&engine) else {
            continue;
        };
        match std::fs::write(&path, out.as_bytes()) {
            Ok(_) => {
                // 【v385】全量落盘已覆盖快照前缀 ⇒ 截掉这段 journal，保留其后新学到的
                let jp = ime_core::decoder::user_dict::journal_path(std::path::Path::new(&path));
                ime_core::decoder::user_dict::trim_journal_prefix(&jp, jlen);
                dlog_engine(&format!("user_dict saved: {} ({}B)", path, out.len()))
            }
            Err(e) => {
                // 落盘失败要把脏标记还回去，否则这批学到下次 Reset 才会再写
                if let Ok(mut eng) = engine.lock() {
                    if let Some(s) = eng.sessions.get_mut(&sid) {
                        s.user_dict_dirty = true;
                    }
                }
                dlog_engine(&format!("user_dict save FAILED: {} ({})", path, e));
            }
        }
    });
}

/// 输入统计的两条后台线：定时落盘 + 本地只读 HTTP。
///
/// 落盘：20 秒一次，且只在脏时序列化。按键路径只做内存自增，
/// 这里锁住也只做 serde + 一次 write，不触碰解码器/会话锁。
/// HTTP：GET /stats 全量、GET /stats/live 轻量（挂件每秒拉）、
/// POST /stats/enabled、POST /stats/clear。只绑 127.0.0.1，不出网卡。
fn spawn_stats_service(stats: Arc<Mutex<StatsStore>>) {
    {
        let st = stats.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_millis(20_000));
            if let Ok(mut s) = st.lock() {
                s.save();
            }
        });
    }
    std::thread::spawn(move || {
        let listener = match TcpListener::bind(STATS_ADDR) {
            Ok(l) => l,
            Err(e) => {
                // 端口被占不该影响打字：统计只是附属功能
                dlog_engine(&format!("[Stats] bind {} failed: {}", STATS_ADDR, e));
                return;
            }
        };
        for stream in listener.incoming().flatten() {
            let st = stats.clone();
            // 一连接一线程：调用方只有设置页和挂件，量很小；单线程串行会被慢连接拖住
            std::thread::spawn(move || {
                let _ = serve_stats_conn(stream, &st);
            });
        }
    });
}

fn serve_stats_conn(
    mut stream: TcpStream,
    stats: &Arc<Mutex<StatsStore>>,
) -> std::io::Result<()> {
    use std::time::Duration;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(1000)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(1000)));
    let mut buf = vec![0u8; 4096];
    let n = stream.read(&mut buf)?;
    if n == 0 {
        return Ok(());
    }
    let req = String::from_utf8_lossy(&buf[..n]).into_owned();
    let mut first = req.lines().next().unwrap_or("").split_whitespace();
    let method = first.next().unwrap_or("");
    let path = first.next().unwrap_or("/");
    let path = path.split('?').next().unwrap_or(path);
    let body = req.split("\r\n\r\n").nth(1).unwrap_or("").trim();

    let (code, payload) = match (method, path) {
        ("GET", "/health") => (
            "200 OK",
            r#"{"ok":true,"app":"dada-stats","port":5558}"#.to_string(),
        ),
        ("GET", "/stats") => match stats.lock() {
            Ok(mut s) => ("200 OK", s.snapshot_json().to_string()),
            Err(_) => ("500 Internal Server Error", r#"{"ok":false}"#.to_string()),
        },
        ("GET", "/stats/live") => match stats.lock() {
            Ok(s) => (
                "200 OK",
                s.live_json(ime_core::stats::now_ms()).to_string(),
            ),
            Err(_) => ("500 Internal Server Error", r#"{"ok":false}"#.to_string()),
        },
        ("POST", "/stats/enabled") => {
            let enabled = serde_json::from_str::<serde_json::Value>(body)
                .ok()
                .and_then(|v| v.get("enabled").and_then(|b| b.as_bool()))
                .unwrap_or(true);
            if let Ok(mut s) = stats.lock() {
                s.set_enabled(enabled);
                s.save();
            }
            ("200 OK", format!(r#"{{"ok":true,"enabled":{enabled}}}"#))
        }
        ("POST", "/stats/clear") => {
            if let Ok(mut s) = stats.lock() {
                s.clear();
            }
            ("200 OK", r#"{"ok":true,"cleared":true}"#.to_string())
        }
        _ => ("404 Not Found", r#"{"ok":false,"error":"not found"}"#.to_string()),
    };

    // 不给 `Access-Control-Allow-Origin`：设置页与本机挂件都是同源/原生调用，
    // 浏览器里的任意网页不该能读到「这个人一天打多少字」。
    let resp = format!(
        "HTTP/1.1 {code}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        payload.as_bytes().len(),
        payload
    );
    stream.write_all(resp.as_bytes())?;
    let _ = stream.flush();
    Ok(())
}

/// 句级学习空闲 tick（saver 线程每秒调一次）。
///
/// 【v398】每次最多结算 2 个会话：引擎会话池最多 32 个，多窗口长时间使用后可能
/// 同时到期；一次全结算（每会话最多 16 片段 + 8 组合）会让引擎全局锁停顿数百
/// 毫秒，按键请求超时。限制批量后单次锁占用控制在几十毫秒内，其余会话后续
/// tick 逐步消化（已结算的会话不再到期，不会被反复选中）。
fn tick_sentence_learners(engine: &Arc<Mutex<Engine>>) {
    let Ok(mut eng) = engine.lock() else {
        return;
    };
    let now = now_ms();
    // 【v404】用户正在打字时绝不插入句级学习：哪怕一条新组合词的记忆层折叠
    // 只要几十到几百毫秒，撞上按键就会表现为卡顿/吞字母。停手 2 秒后再在
    // 空闲 tick 里逐条消化（见 SentenceLearner::maybe_flush 的增量结算）。
    if now.saturating_sub(eng.last_req_ms) < 2_000 {
        return;
    }
    let mut processed = 0usize;
    for s in eng.sessions.values_mut() {
        if processed >= 1 {
            break;
        }
        if s.sentence_due(now) {
            s.sentence_tick_own(now);
            processed += 1;
        }
    }
}

fn main() {
    // 【v191】启动前置守卫：已有实例在监听则立即退出。
    //
    // 【为何需要】dada-tsf 在连不上时会把 dada_engine.exe 拉起来，而那个"只拉一次"
    // 的标记是**每个进程各自一份**（`SPAWNED` 静态）→ N 个 App 就能各拉一次。
    // 多余的实例此前会**白加载一遍 64 万词的静态词库**（数秒 CPU/IO），
    // 直到后面 `bind` 失败才 exit(0)。加这道守卫可直接省掉这些无用功。
    //
    // 【为何放最前】要在 `Dict::from_rime_dict_dir` 之前判断，否则省不掉加载。
    // 【v385】单实例守卫：本登录会话的命名管道已有实例在监听 = 已有引擎在跑。
    // 为什么不能再用 TCP 5557 探测：IPC 已迁到按会话命名的命名管道，不再监听端口。
    // 【v386 修复】自更新交接：旧引擎 watchdog 拉起新 exe 后旧进程还在做退出收尾，
    // 它的管道句柄可能还活着几百毫秒；此时新 exe 若做单实例 probe 会误判
    // 「已有实例在跑」而立刻退出，结果新旧都退场、引擎彻底消失。
    // watchdog 拉起新 exe 时带 `--handoff` / `DADA_ENGINE_HANDOFF=1`，交接进程跳过探测。
    let handoff = std::env::var_os("DADA_ENGINE_HANDOFF").is_some()
        || std::env::args().any(|a| a == "--handoff");
    if !handoff && ime_core::pipe_io::PipeStream::probe() {
        eprintln!("[DadaEngine] another instance already listening on pipe, exit early");
        return;
    }

    // 简易日志到文件
    let log_path = data_dir().join("dada_engine.log");
    if let Ok(f) = std::fs::OpenOptions::new().create(true).append(true).open(log_path) {
        let _ = f;
    }
    // 【v356】异步日志刷盘线程：按键路径只入队，写盘全在后台，见 `logfile` 的注释。
    logfile::start_flusher(data_dir());
    env_logger_maybe_init();
    log::info!("[Startup] === dada_engine {} ===", ENGINE_VERSION);
    // panic 默认只写 stderr，而守护拉起的进程 stderr 等于丢掉 ⇒ 实机那次"输入法整体
    // 失能但日志一片干净"根本无从下手。把 panic 落到同一个日志文件里。
    std::panic::set_hook(Box::new(|info| {
        dlog_engine(&format!("PANIC: {info}"));
    }));

    // 词库分层部署自检：缺 core_rare.dict 时显式报错，避免生僻词全丢的静默故障
    check_dict_layering();
    // 【v385】安装资源清单校验（md5）+ 安装版本标记进日志
    verify_asset_manifest();
    // 词库启用列表（注册表 EnabledDicts/CustomDicts）须在 load 之前
    apply_dict_enables();
    start_keyviz_if_enabled();
    // 加载词库（单进程一次性）
    let dict_dir = dict_dir();
    println!("[DadaEngine] loading dict from {}", dict_dir.display());
    let t = std::time::Instant::now();
    let dict = Dict::from_rime_dict_dir(&dict_dir);
    println!("[DadaEngine] dict loaded in {:?}", t.elapsed());

    let engine = Arc::new(Mutex::new(Engine::new(dict)));
    // Windows 光标跟随输入指示器（中/英小胶囊）：无全局快捷键依赖，每 100ms 跟随文本光标
    {
        let eng_ind = engine.clone();
        ime_core::indicator_win::spawn(move || {
            let g = eng_ind.lock().unwrap_or_else(|e| e.into_inner());
            g.sessions.get(&0u64).map(|s| s.ascii_mode).unwrap_or(false)
        });
    }
    // 输入统计服务（落盘 + 127.0.0.1:5558）。放最前面：统计独立成锁，
    // 不依赖词库补齐/托盘等其它线程的进度。
    let stats_service = engine
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .stats
        .clone();
    spawn_stats_service(stats_service);
    // 【v243】任务栏明暗看守：把「任务栏是深色还是浅色」算出来写进 data/theme.state，
    // 供各宿进程里的 DLL 挑中/英图标用（它们自己读注册表可能被沙箱挡掉）。
    // 注意**不依赖托盘模块**：托盘已停用（见下方 `// tray::spawn` 注释），
    // 但语言栏图标还在用这个结论，所以看守线程必须独立起。
    spawn_theme_watch(data_dir());
    // 自更新 watchdog：检测同目录 dada_engine.new.exe（更新器放置的新版本）→
    // 重命名旧 exe → 新 exe 就位 → 启动新进程 → 退出。TSF 断线后自动拉起，免重启。
    // 放在 engine 创建之后：换件退出前要把未落盘的自学习冲刷掉（旧位置做不到）。
    if let Ok(exe) = std::env::current_exe() {
        self_update_watchdog(exe, engine.clone());
    }
    #[cfg(windows)]
    // 托盘图标不再需要
    // tray::spawn(engine.clone());
    // 【v385】IPC 换成本登录会话的命名管道（`\\.\pipe\dada_ime_engine_s<sid>`）：
    // 不再占固定 TCP 5557，多登录会话互不抢端口，也只有同会话/同用户能连。
    #[cfg(windows)]
    let pipe_name = ime_core::pipe_io::engine_pipe_name();
    #[cfg(windows)]
    let mut pending: Option<ime_core::pipe_io::PipeStream> = match ime_core::pipe_io::PipeStream::create_instance(&pipe_name) {
        Ok(p) => Some(p),
        Err(e) => {
            eprintln!("[DadaEngine] create pipe {} failed: {}", pipe_name, e);
            return;
        }
    };
    #[cfg(windows)]
    {
        println!("[DadaEngine] listening on {}", pipe_name);
        log::info!("[Startup] IPC pipe {pipe_name}");
    }
    // 【启动优化】常用库已就绪、开始对外服务；偏僻库在后台分块追加（不阻塞按键）
    spawn_rare_loader(engine.clone());
    // 自学习词库的写盘全部交给这条线程（按键路径只标脏），见其文档注释
    spawn_user_dict_saver(engine.clone());
    // 【v386 / #41】单例 UI 进程（Ctrl+Alt+H 热键 + 手写窗）
    #[cfg(windows)]
    spawn_ui_watchdog();

    // 【v218】游戏兼容输入通道：游戏不走 TSF（注入不进去），只能由引擎自己装
    // WH_KEYBOARD_LL 钩子 + 自带候选窗 + SendInput 上屏。GameMode=0 时不装钩子，
    // 每 1.5s 复查一次注册表，设置页开关即时生效。
    // 🔴 只在 Windows 下存在（模块本身 `#[cfg(windows)]`），非 Windows 编译剔除。
    #[cfg(windows)]
    {
        let eng = engine.clone();
        ime_core::game_ime::spawn(move |req: TsfRequest| {
            let mut e = engine_lock(&eng);
            e.handle(req)
        });
    }

    // 【v385】命名管道接入循环：
    //   · 始终预留一个空闲监听实例（`pending`）：accept 到客户端后先建好下一个实例，
    //     再交接给工作线程，把客户端拿到 PIPE_BUSY 的窗口压到最小；
    //   · accept 失败（坏实例）就丢弃重建，不让一个坏实例卡死整个接受循环。
    #[cfg(windows)]
    loop {
        let cur = match pending.take() {
            Some(p) => p,
            None => match ime_core::pipe_io::PipeStream::create_instance(&pipe_name) {
                Ok(p) => p,
                Err(e) => {
                    log::warn!("[Pipe] create instance failed: {e}");
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    continue;
                }
            },
        };
        if let Err(e) = cur.accept() {
            log::warn!("[Pipe] accept failed: {e}");
            std::thread::sleep(std::time::Duration::from_millis(10));
            continue;
        }
        match ime_core::pipe_io::PipeStream::create_instance(&pipe_name) {
            Ok(next) => pending = Some(next),
            Err(e) => log::warn!("[Pipe] pre-create next instance failed: {e}"),
        }
        let eng = engine.clone();
        std::thread::spawn(move || handle_client(cur, eng));
    }
}

/// 【v385】安装资源清单校验 + 安装版本标记。
///
/// 安装包在 `data/manifest.txt` 里登记了词库/模型的 md5，`data/install_version.txt`
/// 记录打包时间戳。启动时验一遍并写日志：
///   · 全部通过 → 一行 info（含安装版本）；
///   · 有缺失/损坏 → warn 里带上具体文件，方便排查「候选变少/手写失灵」；
///   · 清单不存在（开发目录/旧包）→ 只记一行，不报错。
fn verify_asset_manifest() {
    use ime_core::asset_manifest;
    let root = install_dir();
    if let Some(ver) = asset_manifest::read_install_version(&root) {
        log::info!("[Asset] install_version={ver}");
    }
    match asset_manifest::verify_dir(&root, asset_manifest::MANIFEST_NAME) {
        Some(rep) if rep.is_clean() => {
            log::info!("[Asset] {}", rep.summary());
        }
        Some(rep) => {
            log::warn!(
                "[Asset] {} missing={:?} mismatch={:?}",
                rep.summary(),
                rep.missing,
                rep.mismatch
            );
        }
        None => {
            log::info!("[Asset] manifest 缺失（开发目录/旧安装包），跳过校验");
        }
    }
}

fn env_logger_maybe_init() {
    // 无 env_logger 依赖时静默（ime-core 用 log，可忽略）
    let _ = log::set_logger(&SimpleLogger);
    log::set_max_level(log::LevelFilter::Info);
}

struct SimpleLogger;
impl log::Log for SimpleLogger {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, record: &log::Record) {
        let msg = format!("[{}] {}\n", record.level(), record.args());
        // 【v239】句柄常开（旧实现每条记录 open/close 一次，见 logfile 模块注释）
        logfile::append(&data_dir(), "dada_engine.log", &msg);
    }
    fn flush(&self) {}
}

/// 自更新 watchdog：每 2s 检查同目录 `dada_engine.new.exe`。
/// 更新流程（更新器自动执行，用户无感）：
///   1. 把新版本复制为 `dada_engine.new.exe`
///   2. 本线程检测到后：rename 自身 exe -> `dada_engine.old.exe`（Windows 允许重命名运行中 exe），
///      rename `new.exe` -> `dada_engine.exe`（正式名）
///   3. 启动新 exe，然后退出本进程
/// TSF 的 dada_tsf.dll 在连接失败时会自动拉起 `dada_engine.exe`，因此打字进程无需重启。
fn self_update_watchdog(exe: std::path::PathBuf, engine: Arc<Mutex<Engine>>) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(2));
            let new_exe = exe.with_extension("new.exe");
            if !new_exe.exists() {
                continue;
            }
            // 等更新器写完（大小稳定）
            let sz = std::fs::metadata(&new_exe).map(|m| m.len()).unwrap_or(0);
            let mut stable = 0;
            while stable < 3 {
                std::thread::sleep(std::time::Duration::from_millis(400));
                let s2 = std::fs::metadata(&new_exe).map(|m| m.len()).unwrap_or(0);
                if s2 == sz { stable += 1; } else { stable = 0; }
            }
            // 换件即退出：合并窗（≤4s）内的自学习还只在内存里，先同步冲刷再走
            flush_all_user_dict(&engine);
            let old = exe.with_extension("old.exe");
            let _ = std::fs::rename(&exe, &old);
            if std::fs::rename(&new_exe, &exe).is_ok() {
                let _ = std::process::Command::new(&exe)
                    .arg("--handoff")
                    .env("DADA_ENGINE_HANDOFF", "1")
                    .creation_flags(0x08000000)
                    .spawn();
            } else {
                // 新文件移入失败：尝试恢复旧 exe
                let _ = std::fs::rename(&old, &exe);
            }
            std::process::exit(0);
        }
    });
}

// ============ 任务栏明暗状态（跨进程事实来源）============
//
// 【为什么在引擎里做（v243）】「中/英」语言栏图标有 `_light`（深字）/`_dark`（白字）
// 两套，必须按任务栏实际底色挑；而语言栏按钮是 **msctf 编组到「焦点进程」里的 TIP
// 实例**画的 —— **每个宿进程各算一遍判据**。宿进程可能是 AppContainer 沙箱、低权限
// 进程，既读不到 `HKCU\...\Personalize\SystemUsesLightTheme`（被重定向），也可能
// `GetPixel` 不到桌面 ⇒ 只能猜，猜错就是用户看到的「点这个应用黑、点那个变白」。
//
// 引擎跑在用户自己的 session（计划任务 AtLogOn + RunLevel=Highest），它读到的就是
// 真实值。所以让它当**唯一写入者**：每 3 秒检测 → 写 `data/theme.state`；所有宿进程
// 里的 DLL 只读这个文件（`dada-tsf/src/config.rs::taskbar_theme` 的 `engine` 一级）。
//
// 🔴 单写者铁律：DLL **绝不写**此文件，否则又是「双翻转抵消」那种时好时坏。
/// 任务栏是否浅色（引擎视角的权威结论，托盘图标与 `theme.state` 共用）。
static TASK_LIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// 任务栏明暗看守线程：**全系统唯一的写入者**（写 `data/theme.state`）。
fn spawn_theme_watch(dir: std::path::PathBuf) {
    use std::sync::atomic::Ordering as O;
    std::thread::spawn(move || {
        let mut last: Option<bool> = None;
        let mut last_pub = std::time::Instant::now();
        // 启动立刻算一次并落盘：别让先启动的那批宿进程等 3 秒。
        if let Some((light, src)) = ime_core::theme_state::detect() {
            TASK_LIGHT.store(light, O::SeqCst);
            ime_core::theme_state::publish(&dir, light, src);
            log::info!("[Theme] init light={light} src={src}");
            last = Some(light);
        }
        loop {
            // 3 秒一轮：主题切换最多 3 秒生效（用户察觉不到），成本可忽略
            // （一次 RegGetValueW；读不到才退化到 9 次 GetPixel）。
            std::thread::sleep(std::time::Duration::from_secs(3));
            let Some((light, src)) = ime_core::theme_state::detect() else {
                continue; // 两条判据都拿不到：保持上次结论，不动文件
            };
            let changed = last != Some(light);
            if changed {
                TASK_LIGHT.store(light, O::SeqCst);
                log::info!("[Theme] change light={light} src={src}");
            }
            // 值没变也每 60 秒刷一次 mtime：DLL 靠 mtime 判新鲜度
            // （`theme_state::MAX_AGE_SECS`=300s），不心跳的话 5 分钟后它就不信这个文件。
            if changed || last_pub.elapsed().as_secs() >= 60 {
                ime_core::theme_state::publish(&dir, light, src);
                last = Some(light);
                last_pub = std::time::Instant::now();
                if changed {
                    // 托盘图标同样画在任务栏上，深色任务栏配深字＝看不见。
                    tray::refresh_icon();
                }
            }
        }
    });
}

// ============ 系统托盘「中/英」切换按钮（纯 Win32 Shell_NotifyIcon）============
// 【v97】不依赖 ctfmon/TSF 语言栏（Win11 新指示器对第三方 TIP 切回不渲染，
// weasel 官方同病 issue #1682 未修）。搜狗/百度在 Win11 都走系统托盘图标。
// 左键：翻转 daemon 全局 ascii_mode（sid=0 单会话，即时决定按键是否消费）；
// 右键：菜单（切换中/英、设置哒哒输入法、退出）。图标从安装目录 .ico 加载。
#[cfg(windows)]
mod tray {
    use super::Engine;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        BeginPaint, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW, CreatePen,
        CreateRoundRectRgn, CreateSolidBrush, DeleteDC, DeleteObject, EndPaint, FillRect,
        GetMonitorInfoW, GetTextExtentPoint32W, InvalidateRect, MonitorFromPoint, SelectObject, SetBkMode,
        SetTextColor, SetWindowRgn, TextOutW, UpdateWindow, HDC, HGDIOBJ, HFONT, MONITORINFO,
        MONITOR_DEFAULTTONEAREST, PAINTSTRUCT, PS_SOLID, SRCCOPY, TRANSPARENT,
    };
    use windows::Win32::UI::HiDpi::GetDpiForSystem;
    use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
    use windows::Win32::UI::Shell::{
        Shell_NotifyIconW, NOTIFYICONDATAW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
        NIM_MODIFY,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyWindow, DispatchMessageW, GetClientRect,
        GetCursorPos, GetMessageW, GetSystemMetrics, IsWindow, LoadCursorW,
        LoadImageW, PostQuitMessage, RegisterClassExW, SetForegroundWindow, SetLayeredWindowAttributes,
        SetTimer, ShowWindow, TranslateMessage, CS_DROPSHADOW,
        CS_HREDRAW, CS_VREDRAW, HICON, IDC_ARROW, IMAGE_ICON, LR_LOADFROMFILE, LWA_ALPHA,
        SW_SHOW, WM_ACTIVATE, WM_DESTROY, WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT,
        WM_RBUTTONUP, WM_TIMER, WM_USER, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_TOOLWINDOW,
        WS_EX_TOPMOST, WS_OVERLAPPED, WS_POPUP,
    };

    const WM_TRAYICON: u32 = WM_USER + 1;
    const TRAY_ID: u32 = 1;
    const TIMER_REFRESH: usize = 1;
    const WM_MOUSELEAVE_MSG: u32 = 0x02A3;

    // ---- Apple 风托盘菜单（自绘无边框圆角浮层） ----
    const MENU_CLASS: &str = "DadaTrayMenuWnd";
    const MENU_W: i32 = 220; // 逻辑像素
    const MENU_PAD: i32 = 7;
    const MENU_ITEM_H: i32 = 34;
    const MENU_SEP_H: i32 = 9;
    const MENU_RADIUS: i32 = 12;
    const MENU_H: i32 = MENU_PAD * 2 + MENU_ITEM_H * 3 + MENU_SEP_H;
    const MENU_NONE: usize = usize::MAX;
    static MENU_HWND: AtomicUsize = AtomicUsize::new(0);
    static MENU_HOVER: AtomicUsize = AtomicUsize::new(MENU_NONE);
    static MENU_DARK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    static ENGINE: Mutex<Option<Arc<Mutex<Engine>>>> = Mutex::new(None);
    static TRAY_HWND: AtomicUsize = AtomicUsize::new(0);
    /// 托盘图标 4 槽：`idx = ascii | (dark << 1)`。
    ///
    /// 【v243 为什么从 2 槽变 4 槽】原来不管任务栏明暗只加载 `dada_zh.ico` /
    /// `dada_en.ico`（内容＝深字），夜间任务栏变深后这两枚直接看不见 —— 与语言栏
    /// 那边同一个病根。安装目录里 `_light`（深字）/`_dark`（白字）两套一直是齐的。
    static ICON: [AtomicUsize; 4] = [
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
        AtomicUsize::new(0),
    ];
    static LAST_ASCII: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// 按当前明暗重新贴托盘图标（主题看守线程在明暗变化时调）。
    pub(crate) fn refresh_icon() {
        unsafe { apply_icon(cur_ascii()) }
    }

    fn tlog(msg: &str) {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(crate::data_dir().join("dada_tray.log"))
        {
            let _ = writeln!(f, "{}", msg);
        }
    }

    fn cur_ascii() -> bool {
        let g = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(arc) = g.as_ref() {
            let eng = arc.lock().unwrap_or_else(|e| e.into_inner());
            return eng.sessions.get(&0u64).map(|s| s.ascii_mode).unwrap_or(false);
        }
        false
    }

    fn set_ascii(ascii: bool) {
        let g = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(arc) = g.as_ref() {
            let mut eng = arc.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(s) = eng.sessions.get_mut(&0u64) {
                s.ascii_mode = ascii;
            }
        }
        LAST_ASCII.store(ascii, Ordering::SeqCst);
    }

    /// 从安装目录加载「中/英 × 浅/深」四枚 .ico，句柄常驻不销毁。
    ///
    /// 【v243】补齐 `_light` / `_dark` 两套并按任务栏明暗挑（与语言栏图标同一套
    /// 文件语义：`_light`=深字给浅色任务栏，`_dark`=白字给深色任务栏）。主题版
    /// 缺失时退回无后缀版（老安装包没带这两套也能显示，只是对比度差一点）。
    unsafe fn load_icons() {
        let exe = std::env::current_exe().unwrap_or_default();
        let dir = exe.parent().unwrap_or(std::path::Path::new("."));
        for ascii in [false, true] {
            let base = if ascii { "dada_en" } else { "dada_zh" };
            for (dark, suffix) in [(false, "_light.ico"), (true, "_dark.ico")] {
                let mut got = 0usize;
                for name in [format!("{base}{suffix}"), format!("{base}.ico")] {
                    let path = dir.join(name);
                    let w = wide(&path.to_string_lossy());
                    match LoadImageW(None, PCWSTR(w.as_ptr()), IMAGE_ICON, 0, 0, LR_LOADFROMFILE) {
                        Ok(h) => {
                            got = h.0 as usize;
                            break;
                        }
                        Err(e) => tlog(&format!("tray load_icon FAIL {path:?} {e:?}")),
                    }
                }
                let idx = (ascii as usize) | ((dark as usize) << 1);
                ICON[idx].store(got, Ordering::SeqCst);
            }
        }
    }

    /// 按「当前中/英 × 当前任务栏明暗」取图标并刷新托盘（线程安全，可跨线程调用）。
    unsafe fn apply_icon(ascii: bool) {
        let dark = !super::TASK_LIGHT.load(Ordering::SeqCst);
        let idx = (ascii as usize) | ((dark as usize) << 1);
        let raw = ICON[idx].load(Ordering::SeqCst);
        if raw == 0 {
            return;
        }
        let hwnd = HWND(TRAY_HWND.load(Ordering::SeqCst) as *mut _);
        let mut nid = NOTIFYICONDATAW::default();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = TRAY_ID;
        nid.uFlags = NIF_ICON | NIF_TIP;
        nid.hIcon = HICON(raw as *mut _);
        let tip = if ascii { "哒哒输入法：英文" } else { "哒哒输入法：中文" };
        let tw = wide(tip);
        for (i, c) in tw.iter().enumerate().take(127) {
            nid.szTip[i] = *c;
        }
        Shell_NotifyIconW(NIM_MODIFY, &nid);
    }

    unsafe fn round_rect_fill(
        hdc: HDC,
        l: i32,
        t: i32,
        r: i32,
        b: i32,
        radius: i32,
        fill: COLORREF,
        border: COLORREF,
        pen_w: i32,
    ) {
        let br = CreateSolidBrush(fill);
        let pen = CreatePen(PS_SOLID, pen_w.max(1), border);
        let ob = SelectObject(hdc, HGDIOBJ(br.0));
        let op = SelectObject(hdc, HGDIOBJ(pen.0));
        let _ = windows::Win32::Graphics::Gdi::RoundRect(hdc, l, t, r, b, radius * 2, radius * 2);
        let _ = SelectObject(hdc, op);
        let _ = SelectObject(hdc, ob);
        let _ = DeleteObject(HGDIOBJ(pen.0));
        let _ = DeleteObject(HGDIOBJ(br.0));
    }

    fn menu_scale() -> f32 {
        let dpi = unsafe { GetDpiForSystem() };
        if dpi >= 96 { dpi as f32 / 96.0 } else { 1.0 }
    }

    fn menu_sc(v: i32, s: f32) -> i32 {
        (v as f32 * s).round() as i32
    }

    /// 菜单项纵坐标区间（0=切换中英，1=设置，2=退出；分隔线在 0 和 1 之间）
    fn menu_item_rect(idx: usize, s: f32) -> (i32, i32) {
        let top0 = menu_sc(MENU_PAD, s);
        let h = menu_sc(MENU_ITEM_H, s);
        let sep = menu_sc(MENU_SEP_H, s);
        let top = match idx {
            0 => top0,
            1 => top0 + h + sep,
            _ => top0 + h + sep + h,
        };
        (top, top + h)
    }

    fn menu_hit(x: i32, y: i32, w: i32, h: i32, s: f32) -> usize {
        let pad_x = menu_sc(6, s);
        if x < pad_x || x >= w - pad_x {
            return MENU_NONE;
        }
        for idx in 0..3 {
            let (t, b) = menu_item_rect(idx, s);
            if y >= t && y < b {
                return idx;
            }
        }
        let _ = h;
        MENU_NONE
    }

    unsafe fn paint_menu(hwnd: HWND) {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let w = rc.right.max(1);
        let h = rc.bottom.max(1);
        let s = menu_scale();
        let dark = MENU_DARK.load(Ordering::SeqCst);
        // COLORREF = 0x00BBGGRR
        let (bg, border, fg, hover_bg, hover_fg, sep) = if dark {
            (
                COLORREF(0x002E2C2C), // #2C2C2E
                COLORREF(0x00585454),
                COLORREF(0x00F7F5F5),
                COLORREF(0x00FF840A), // #0A84FF
                COLORREF(0x00FFFFFF),
                COLORREF(0x00484444),
            )
        } else {
            (
                COLORREF(0x00FBF9F9), // #F9F9FB
                COLORREF(0x00D6D1D1),
                COLORREF(0x001E1C1C), // #1C1C1E
                COLORREF(0x00E37100), // #0071E3
                COLORREF(0x00FFFFFF),
                COLORREF(0x00EAE5E5),
            )
        };

        let mem = CreateCompatibleDC(hdc);
        let bmp = CreateCompatibleBitmap(hdc, w, h);
        let old_bmp = SelectObject(mem, HGDIOBJ(bmp.0));
        let full = RECT { left: 0, top: 0, right: w, bottom: h };
        let bg_br = CreateSolidBrush(bg);
        FillRect(mem, &full, bg_br);
        let _ = DeleteObject(HGDIOBJ(bg_br.0));
        // 圆角描边（窗口区域本身已被 SetWindowRgn 裁圆）
        let rad = menu_sc(MENU_RADIUS, s);
        round_rect_fill(mem, 0, 0, w, h, rad, bg, border, 1);

        let hover = MENU_HOVER.load(Ordering::SeqCst);
        let pad_x = menu_sc(6, s);
        if hover < 3 {
            let (t, b) = menu_item_rect(hover, s);
            round_rect_fill(
                mem,
                pad_x,
                t,
                w - pad_x,
                b,
                menu_sc(7, s),
                hover_bg,
                hover_bg,
                1,
            );
        }

        // 分隔线
        {
            let sep_y = {
                let (_, b0) = menu_item_rect(0, s);
                let (t1, _) = menu_item_rect(1, s);
                (b0 + t1) / 2
            };
            let sep_br = CreateSolidBrush(sep);
            let line = RECT {
                left: menu_sc(14, s),
                top: sep_y,
                right: w - menu_sc(14, s),
                bottom: sep_y + 1,
            };
            FillRect(mem, &line, sep_br);
            let _ = DeleteObject(HGDIOBJ(sep_br.0));
        }

        // 文字（Segoe UI Variable / 微软雅黑回退，中英文都清晰）
        let face: Vec<u16> = "Segoe UI Variable Text\0".encode_utf16().collect();
        let font: HFONT = CreateFontW(
            -menu_sc(13, s),
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            134u32,
            0u32,
            0u32,
            5u32,
            0,
            PCWSTR(face.as_ptr()),
        );
        let old_font = if !font.is_invalid() {
            SelectObject(mem, HGDIOBJ(font.0))
        } else {
            HGDIOBJ::default()
        };
        let _ = SetBkMode(mem, TRANSPARENT);
        let ascii = cur_ascii();
        let labels = [
            if ascii { "切换为中文" } else { "切换为英文" },
            "设置哒哒输入法…",
            "退出哒哒输入法",
        ];
        let text_x = menu_sc(20, s);
        for idx in 0..3 {
            let (t, b) = menu_item_rect(idx, s);
            let color = if hover == idx { hover_fg } else { fg };
            let _ = SetTextColor(mem, color);
            let tw: Vec<u16> = labels[idx].encode_utf16().collect();
            let mut sz = windows::Win32::Foundation::SIZE::default();
            let th = if GetTextExtentPoint32W(mem, &tw, &mut sz).as_bool() {
                sz.cy
            } else {
                menu_sc(16, s)
            };
            let ty = t + ((b - t) - th) / 2;
            let _ = TextOutW(mem, text_x, ty, &tw);
        }
        if !old_font.is_invalid() && !font.is_invalid() {
            let _ = SelectObject(mem, old_font);
        }
        if !font.is_invalid() {
            let _ = DeleteObject(HGDIOBJ(font.0));
        }

        let _ = BitBlt(hdc, 0, 0, w, h, mem, 0, 0, SRCCOPY);
        let _ = SelectObject(mem, old_bmp);
        let _ = DeleteObject(HGDIOBJ(bmp.0));
        let _ = DeleteDC(mem);
        let _ = EndPaint(hwnd, &ps);
    }

    unsafe fn menu_pick(idx: usize) {
        match idx {
            0 => {
                set_ascii(!cur_ascii());
                apply_icon(cur_ascii());
            }
            1 => launch_settings(),
            2 => {
                tlog("tray exit requested");
                PostQuitMessage(0);
            }
            _ => {}
        }
    }

    unsafe extern "system" fn menu_wndproc(
        hwnd: HWND,
        msg: u32,
        w: WPARAM,
        l: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_PAINT => {
                paint_menu(hwnd);
                LRESULT(0)
            }
            WM_MOUSEMOVE => {
                let x = (l.0 & 0xffff) as i16 as i32;
                let y = ((l.0 >> 16) & 0xffff) as i16 as i32;
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let s = menu_scale();
                let hit = menu_hit(x, y, rc.right, rc.bottom, s);
                if MENU_HOVER.load(Ordering::SeqCst) != hit {
                    MENU_HOVER.store(hit, Ordering::SeqCst);
                    let _ = InvalidateRect(hwnd, None, false);
                }
                // 鼠标移出窗口时清掉悬停态
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
                LRESULT(0)
            }
            WM_MOUSELEAVE_MSG => {
                if MENU_HOVER.load(Ordering::SeqCst) != MENU_NONE {
                    MENU_HOVER.store(MENU_NONE, Ordering::SeqCst);
                    let _ = InvalidateRect(hwnd, None, false);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let x = (l.0 & 0xffff) as i16 as i32;
                let y = ((l.0 >> 16) & 0xffff) as i16 as i32;
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let idx = menu_hit(x, y, rc.right, rc.bottom, menu_scale());
                let _ = DestroyWindow(hwnd);
                if idx != MENU_NONE {
                    menu_pick(idx);
                }
                LRESULT(0)
            }
            WM_RBUTTONUP => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_KEYDOWN => {
                if w.0 == 0x1B {
                    // Esc 关闭
                    let _ = DestroyWindow(hwnd);
                }
                LRESULT(0)
            }
            WM_ACTIVATE => {
                // 点击菜单外部 / 切走焦点 → 自动收起
                if (w.0 & 0xffff) == 0 {
                    let _ = DestroyWindow(hwnd);
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                if MENU_HWND.load(Ordering::SeqCst) == hwnd.0 as usize {
                    MENU_HWND.store(0, Ordering::SeqCst);
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }

    unsafe fn show_menu() {
        let owner = HWND(TRAY_HWND.load(Ordering::SeqCst) as *mut _);
        // 已有菜单开着时先关掉，避免叠窗
        let old = HWND(MENU_HWND.load(Ordering::SeqCst) as *mut _);
        if !old.0.is_null() && IsWindow(old).as_bool() {
            let _ = DestroyWindow(old);
        }
        let dark = !super::TASK_LIGHT.load(Ordering::SeqCst);
        MENU_DARK.store(dark, Ordering::SeqCst);
        MENU_HOVER.store(MENU_NONE, Ordering::SeqCst);

        let hinst = match GetModuleHandleW(None) {
            Ok(h) => HINSTANCE(h.0),
            Err(_) => return,
        };
        let cls = wide(MENU_CLASS);
        let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DROPSHADOW,
            lpfnWndProc: Some(menu_wndproc),
            hInstance: hinst,
            hCursor: cursor,
            lpszClassName: PCWSTR(cls.as_ptr()),
            ..Default::default()
        };
        // 类可能已注册过，重复注册失败忽略
        let _ = RegisterClassExW(&wc);

        let s = menu_scale();
        let w = menu_sc(MENU_W, s);
        let h = menu_sc(MENU_H, s);
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // 以光标为锚：菜单出现在光标左上方（托盘右键常见位置），并夹在工作区内
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let (mut left, mut top, mut right, mut bottom) = (0, 0, 0, 0);
        if !mon.0.is_null() && GetMonitorInfoW(mon, &mut mi).as_bool() {
            left = mi.rcWork.left;
            top = mi.rcWork.top;
            right = mi.rcWork.right;
            bottom = mi.rcWork.bottom;
        } else {
            right = GetSystemMetrics(windows::Win32::UI::WindowsAndMessaging::SM_CXSCREEN);
            bottom = GetSystemMetrics(windows::Win32::UI::WindowsAndMessaging::SM_CYSCREEN);
        }
        let margin = menu_sc(8, s);
        let mut x = pt.x - w + menu_sc(10, s);
        let mut y = pt.y - h - menu_sc(8, s);
        if x + w > right - margin {
            x = right - margin - w;
        }
        if x < left + margin {
            x = left + margin;
        }
        if y + h > bottom - margin {
            y = bottom - margin - h;
        }
        if y < top + margin {
            y = top + margin;
        }

        let title = wide("哒哒输入法菜单");
        let hwnd = match CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
            PCWSTR(cls.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            x,
            y,
            w,
            h,
            owner,
            None,
            hinst,
            None,
        ) {
            Ok(h) => h,
            Err(e) => {
                tlog(&format!("tray menu CreateWindowExW FAIL {e:?}"));
                return;
            }
        };
        MENU_HWND.store(hwnd.0 as usize, Ordering::SeqCst);

        // 圆角裁剪 + 轻微通透（Apple 菜单质感）
        let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, menu_sc(MENU_RADIUS, s) * 2, menu_sc(MENU_RADIUS, s) * 2);
        if !rgn.is_invalid() {
            let _ = SetWindowRgn(hwnd, rgn, true);
        }
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 250, LWA_ALPHA);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = UpdateWindow(hwnd);
    }


    fn launch_settings() {
        use std::os::windows::process::CommandExt;
        let exe = std::env::current_exe().unwrap_or_default();
        let dir = exe.parent().unwrap_or(std::path::Path::new("."));
        let settings = dir.join("ime_settings.exe");
        let _ = std::process::Command::new(&settings)
            .current_dir(dir)
            .creation_flags(0x00000008) // DETACHED_PROCESS
            .spawn();
    }

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if msg == WM_TRAYICON {
            let ev = (l.0 & 0xffff) as u32;
            if ev == WM_LBUTTONUP {
                set_ascii(!cur_ascii());
                apply_icon(cur_ascii());
            } else if ev == WM_RBUTTONUP {
                show_menu();
            }
            return LRESULT(0);
        } else if msg == WM_TIMER {
            // 500ms 轮询：TSF 语言栏/其它进程改了 ascii_mode 时同步托盘图标
            let a = cur_ascii();
            if a != LAST_ASCII.load(Ordering::SeqCst) {
                LAST_ASCII.store(a, Ordering::SeqCst);
                apply_icon(a);
            }
            return LRESULT(0);
        } else if msg == WM_DESTROY {
            let mut nid = NOTIFYICONDATAW::default();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = TRAY_ID;
            Shell_NotifyIconW(NIM_DELETE, &nid);
            PostQuitMessage(0);
            return LRESULT(0);
        }
        DefWindowProcW(hwnd, msg, w, l)
    }

    pub fn spawn(engine: Arc<Mutex<Engine>>) {
        ENGINE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replace(engine);
        std::thread::spawn(|| unsafe {
            let hinst = match GetModuleHandleW(None) {
                Ok(h) => HINSTANCE(h.0),
                Err(_) => return,
            };
            let cls_name = wide("DadaTrayWnd");
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(wndproc),
                hInstance: hinst,
                lpszClassName: PCWSTR(cls_name.as_ptr()),
                ..Default::default()
            };
            if RegisterClassExW(&wc) == 0 {
                tlog("tray RegisterClassExW FAIL");
                return;
            }
            let title = wide("DadaIME Tray");
            let hwnd = match CreateWindowExW(
                Default::default(),
                PCWSTR(cls_name.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                hinst,
                None,
            ) {
                Ok(h) => h,
                Err(e) => {
                    tlog(&format!("tray CreateWindowExW FAIL {e:?}"));
                    return;
                }
            };
            TRAY_HWND.store(hwnd.0 as usize, Ordering::SeqCst);
            load_icons();
            // 【v243】先**同步**算一次明暗再建托盘图标：线程调度不确定，异步的话
            // 夜间启动会先贴一枚深字图标闪一下（NIM_ADD 之后就再没人纠正它）。
            if let Some((light, src)) = ime_core::theme_state::detect() {
                super::TASK_LIGHT.store(light, Ordering::SeqCst);
                ime_core::theme_state::publish(&crate::data_dir(), light, src);
                tlog(&format!("theme init(ui) light={light} src={src}"));
            }

            let mut nid = NOTIFYICONDATAW::default();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = TRAY_ID;
            nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            nid.uCallbackMessage = WM_TRAYICON;
            let dark = !super::TASK_LIGHT.load(Ordering::SeqCst);
            let zh = ICON[(dark as usize) << 1].load(Ordering::SeqCst);
            nid.hIcon = HICON(zh as *mut _);
            let tw = wide("哒哒输入法");
            for (i, c) in tw.iter().enumerate().take(127) {
                nid.szTip[i] = *c;
            }
            if Shell_NotifyIconW(NIM_ADD, &nid).as_bool() {
                tlog("tray NIM_ADD ok");
            } else {
                tlog("tray NIM_ADD FAIL");
            }
            LAST_ASCII.store(cur_ascii(), Ordering::SeqCst);
            SetTimer(hwnd, TIMER_REFRESH, 500, None);

            let mut msg = windows::Win32::UI::WindowsAndMessaging::MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if zh != 0 {
                let _ = DestroyIcon(HICON(zh as *mut _));
            }
        });
    }
}

fn req_name(req: &TsfRequest) -> &'static str {
    match req {
        TsfRequest::Ping => "Ping",
        TsfRequest::CreateSession => "CreateSession",
        TsfRequest::DestroySession { .. } => "DestroySession",
        TsfRequest::KeyDown { .. } => "KeyDown",
        TsfRequest::KeyUp { .. } => "KeyUp",
        TsfRequest::SelectCandidate { .. } => "Select",
        TsfRequest::PageUp { .. } => "PageUp",
        TsfRequest::PageDown { .. } => "PageDown",
        TsfRequest::Reset { .. } => "Reset",
        TsfRequest::Commit { .. } => "Commit",
        TsfRequest::SetAsciiMode { .. } => "SetAscii",
        TsfRequest::ToggleFullShape { .. } => "ToggleFullShape",
        TsfRequest::TogglePunctMode { .. } => "TogglePunct",
        TsfRequest::ToggleTradMode { .. } => "ToggleTrad",
        TsfRequest::CycleSchema => "CycleSchema",
        TsfRequest::SetSchema { .. } => "SetSchema",
        TsfRequest::ReloadConfig => "ReloadConfig",
        TsfRequest::DeleteUserEntry { .. } => "DeleteUserEntry",
        TsfRequest::ClearUserDict => "ClearUserDict",
        TsfRequest::GetState { .. } => "GetState",
        TsfRequest::SetPreedit { .. } => "SetPreedit",
        TsfRequest::PinCandidate { .. } => "PinCandidate",
        TsfRequest::BlockCandidate { .. } => "BlockCandidate",
        TsfRequest::MergeUserDict { .. } => "MergeUserDict",
        TsfRequest::CompactUserDict { .. } => "CompactUserDict",
    }
}
fn chrono_lite() -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    format!("{:.3}", t.as_secs_f64())
}

#[cfg(test)]
mod user_dict_save_tests {
    use super::*;
    use ime_core::decoder::dict::pool_word;

    /// 只够「打 nihao 出候选」的最小词库（同 tests/user_dict_test.rs 的形状）
    fn mini_dict() -> Dict {
        let mut d = Dict::default();
        d.char_by_syll.insert("ni".to_string(), vec![("你".to_string(), 10u64)]);
        d.char_by_syll.insert("hao".to_string(), vec![("好".to_string(), 10u64)]);
        let (nh_idx, ni_hao_idx) = (
            pool_word(&mut d.word_pool, "你号"),
            pool_word(&mut d.word_pool, "你好"),
        );
        d.word_by_pinyin
            .insert("nihao".to_string(), vec![(nh_idx, 50u64), (ni_hao_idx, 30u64)]);
        d.word_to_pinyin
            .insert("你好".to_string(), ("ni hao".to_string(), 30u64));
        d.word_to_pinyin
            .insert("你号".to_string(), ("ni hao".to_string(), 50u64));
        d
    }

    fn temp_ud_path() -> std::path::PathBuf {
        // 用例并发跑在同一个测试进程里，只带毫秒的时间戳会撞名（撞了就互相删目录、
        // 断言假红），所以再叠一个进程内自增序号。
        static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "dada_udtail_{}_{}_{}",
            std::process::id(),
            now_ms(),
            SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("user_dict.yaml")
    }

    /// 打完最后一个词就停手（TSF 此时明确不发 Reset）也必须落盘 —— 尾部学习不丢。
    #[test]
    fn tail_choice_lands_without_reset() {
        let ud = temp_ud_path();
        let engine = Arc::new(Mutex::new(Engine::new(mini_dict())));
        // 会话的 dec 是 Arc<Mutex<DecoderSession>>（词库由多会话共享），
        // 先 clone Arc 拿锁，再在锁内加载用户词库。
        {
            let mut e = engine.lock().unwrap_or_else(|e| e.into_inner());
            let dec = e.sessions.get_mut(&0).unwrap().dec.clone();
            let mut d = dec.lock().unwrap_or_else(|e| e.into_inner());
            d.load_user_dict(&ud.to_string_lossy());
        }

        let picked = {
            let mut e = engine.lock().unwrap_or_else(|e| e.into_inner());
            let mut last = TsfResponse::default();
            for ch in "nihao".chars() {
                last = e.handle(TsfRequest::KeyDown {
                    sid: 0,
                    vkey: ch.to_ascii_uppercase() as u32,
                    ch,
                    ctrl: false,
                    shift: false,
                    alt: false,
                });
            }
            assert!(
                !last.candidates.is_empty(),
                "mini 词库没能出候选，用例前提不成立"
            );
            let word = e.sessions[&0].candidates[0].0.clone();
            e.handle(TsfRequest::SelectCandidate { sid: 0, index: 0, cand_gen: 0, expect: String::new() });
            assert!(
                e.sessions[&0].user_dict_dirty,
                "选词应把会话标脏（写盘交给后台线程）"
            );
            word
        };
        assert!(!ud.exists(), "标脏阶段按键路径不得写盘");

        // 这就是 spawn_user_dict_saver 每 tick 做的那一次（不 sleep：全新引擎即时到期）
        let (sid, path, out, _jlen) = take_pending_user_dict(&engine).expect("到期脏数据必须能取出");
        assert_eq!(sid, 0);
        assert!(out.contains(&picked), "序列化内容应含 {picked}，实际={out}");
        std::fs::write(&path, out.as_bytes()).unwrap();
        assert!(ud.exists() && !engine.lock().unwrap_or_else(|e| e.into_inner()).sessions[&0].user_dict_dirty);
        assert!(
            take_pending_user_dict(&engine).is_none(),
            "取过一次就该干净，不该反复写"
        );

        // Reset 的立即 flush 语义保持不变（失焦/换文档仍当场落盘）
        engine.lock().unwrap_or_else(|e| e.into_inner()).sessions.get_mut(&0).unwrap().user_dict_dirty = true;
        engine.lock().unwrap_or_else(|e| e.into_inner()).handle(TsfRequest::Reset { sid: 0 });
        assert!(!engine.lock().unwrap_or_else(|e| e.into_inner()).sessions[&0].user_dict_dirty);

        // 换件/退出前的同步冲刷（self_update_watchdog 走的就是这条）
        engine.lock().unwrap_or_else(|e| e.into_inner()).sessions.get_mut(&0).unwrap().user_dict_dirty = true;
        flush_all_user_dict(&engine);
        assert!(!engine.lock().unwrap_or_else(|e| e.into_inner()).sessions[&0].user_dict_dirty);
        assert!(std::fs::read_to_string(&ud).unwrap().contains(&picked));

        let _ = std::fs::remove_file(&ud);
        let _ = std::fs::remove_dir(ud.parent().unwrap());
    }

    /// 走真线程（不手工调取件函数）：打完最后一个词就停手，合并窗内文件必须出现。
    #[test]
    fn saver_thread_actually_writes() {
        let ud = temp_ud_path();
        let engine = Arc::new(Mutex::new(Engine::new(mini_dict())));
        // 会话的 dec 是 Arc<Mutex<DecoderSession>>（词库由多会话共享），
        // 先 clone Arc 拿锁，再在锁内加载用户词库。
        {
            let mut e = engine.lock().unwrap_or_else(|e| e.into_inner());
            let dec = e.sessions.get_mut(&0).unwrap().dec.clone();
            let mut d = dec.lock().unwrap_or_else(|e| e.into_inner());
            d.load_user_dict(&ud.to_string_lossy());
        }

        let picked = {
            let mut e = engine.lock().unwrap_or_else(|e| e.into_inner());
            for ch in "nihao".chars() {
                e.handle(TsfRequest::KeyDown {
                    sid: 0,
                    vkey: ch.to_ascii_uppercase() as u32,
                    ch,
                    ctrl: false,
                    shift: false,
                    alt: false,
                });
            }
            let word = e.sessions[&0].candidates[0].0.clone();
            e.handle(TsfRequest::SelectCandidate { sid: 0, index: 0, cand_gen: 0, expect: String::new() });
            word
        };

        spawn_user_dict_saver(engine);
        let t0 = std::time::Instant::now();
        while t0.elapsed() < std::time::Duration::from_secs(8) {
            if ud.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let body = std::fs::read_to_string(&ud).unwrap_or_default();
        assert!(
            body.contains(&picked),
            "后台线程未落盘（{picked}），耗时 {:?}",
            t0.elapsed()
        );
        // 到点写一次就够，不该反复重写
        let before = std::fs::metadata(&ud).unwrap().len();
        std::thread::sleep(std::time::Duration::from_millis(2500));
        assert_eq!(before, std::fs::metadata(&ud).unwrap().len(), "无变更时不得重复写盘");

        let _ = std::fs::remove_file(&ud);
        let _ = std::fs::remove_dir(ud.parent().unwrap());
    }

    /// 【#30】设置窗「删除自学习词条 / 清空词库」走引擎 RPC：内存与磁盘必须一次到位。
    ///
    /// 这条 RPC 存在的理由就是引擎**杀不掉**（LocalSystem 的 guard 看着），所以
    /// "改文件前先停引擎"的老口径在真实安装上会「删了等于没删」。用例盯的是
    /// 删除后**文件里确实没有**且**没留脏标**（留脏标就等于交给后台线程再写一遍）。
    #[test]
    fn delete_and_clear_user_dict_rpc_take_effect_immediately() {
        let ud = temp_ud_path();
        let engine = Arc::new(Mutex::new(Engine::new(mini_dict())));
        {
            let mut e = engine.lock().unwrap_or_else(|e| e.into_inner());
            let s = e.sessions.get_mut(&0).unwrap();
            // 指向临时空目录：重建工作词典时读到空词库，用例才不会去加载真实 64 万词
            s.d().set_dict_dir(ud.parent().unwrap().to_str().unwrap());
            s.d().load_user_dict(&ud.to_string_lossy());
        }

        // 先学一个词，并按后台线程的口径写盘
        let picked = {
            let mut e = engine.lock().unwrap_or_else(|e| e.into_inner());
            for ch in "nihao".chars() {
                e.handle(TsfRequest::KeyDown {
                    sid: 0,
                    vkey: ch.to_ascii_uppercase() as u32,
                    ch,
                    ctrl: false,
                    shift: false,
                    alt: false,
                });
            }
            let word = e.sessions[&0].candidates[0].0.clone();
            e.handle(TsfRequest::SelectCandidate { sid: 0, index: 0, cand_gen: 0, expect: String::new() });
            word
        };
        if let Some((_, path, out, _jlen)) = take_pending_user_dict(&engine) {
            std::fs::write(&path, out.as_bytes()).unwrap();
        }
        assert!(std::fs::read_to_string(&ud).unwrap().contains(&picked));

        let ok = engine
            .lock()
            .unwrap()
            .handle(TsfRequest::DeleteUserEntry {
                mode: 0,
                key: "nihao".into(),
                word: picked.clone(),
            })
            .ok;
        assert!(ok, "删除已存在的词条应回 ok=true");
        assert!(
            !engine.lock().unwrap_or_else(|e| e.into_inner()).sessions[&0].user_dict_dirty,
            "RPC 内部已同步落盘，不该留脏标让后台再写一遍"
        );
        assert!(
            !std::fs::read_to_string(&ud).unwrap().contains(&picked),
            "{picked} 删掉后文件里不该还有"
        );

        // 【实机事故回归】删除会把工作词典整体换掉，会话里按旧词典算出来的组词状态
        // （选词后那批联想候选、翻页位置）必须当场作废；并且删完继续按键不得 panic。
        // 实机就是这一步之后 panic 毒化了引擎全局锁 ⇒ 每条新连接都在 `lock().unwrap()`
        // 上炸掉线程 ⇒ 端口还在 Listen、进程还活着，但输入法彻底失能。
        assert!(
            engine.lock().unwrap_or_else(|e| e.into_inner()).sessions[&0].candidates.is_empty(),
            "词典已整体换掉，旧的组词状态必须作废"
        );
        let mut e = engine.lock().unwrap_or_else(|e| e.into_inner());
        for ch in "nihao".chars() {
            e.handle(TsfRequest::KeyDown {
                sid: 0,
                vkey: ch.to_ascii_uppercase() as u32,
                ch,
                ctrl: false,
                shift: false,
                alt: false,
            });
        }
        drop(e);

        // 删不存在的词：ok=false，且不碰文件
        let again = engine
            .lock()
            .unwrap()
            .handle(TsfRequest::DeleteUserEntry {
                mode: 0,
                key: "nihao".into(),
                word: "不存在".into(),
            })
            .ok;
        assert!(!again, "删不存在的词条必须回 ok=false");

        // 清空：整个个人词库归零
        let cleared = engine.lock().unwrap_or_else(|e| e.into_inner()).handle(TsfRequest::ClearUserDict).ok;
        assert!(cleared, "ClearUserDict 应回 ok=true");
        let body = std::fs::read_to_string(&ud).unwrap_or_default();
        assert!(
            !body.contains('\t'),
            "清空后不该还剩词条行:\n{body}"
        );

        let _ = std::fs::remove_file(&ud);
        let _ = std::fs::remove_dir(ud.parent().unwrap());
    }

    /// 【实机事故的兜底】引擎全局锁被毒化之后，按键服务必须照常应答。
    ///
    /// 原先 `handle_client` 两处 `lock().unwrap()`：一次 panic 毒化锁 ⇒ 之后每条
    /// 新连接一进来就炸掉线程 ⇒ socket 立刻关闭，而进程还活着、端口还在 Listen，
    /// 外部看一切正常，输入法却彻底失能（引擎由 LocalSystem 的 guard 看着，普通
    /// 程序连重启它都做不到）。这条用例钉住"绝不永久变砖"。
    #[test]
    fn poisoned_engine_lock_still_serves_requests() {
        let engine = Arc::new(Mutex::new(Engine::new(mini_dict())));
        let poison = engine.clone();
        let _ = std::panic::catch_unwind(move || {
            let _g = poison.lock().unwrap_or_else(|e| e.into_inner());
            panic!("模拟持锁期间 panic");
        });
        assert!(
            engine.lock().is_err(),
            "前提不成立：这把锁没被毒化，用例没测到东西"
        );

        let r = engine_lock(&engine).handle(TsfRequest::Ping);
        assert!(r.handled, "毒化后仍要能应答，不能让连接一进来就死");
        let s = engine_lock(&engine);
        assert!(s.sessions.contains_key(&0), "会话状态还得继续可用");
    }
}
