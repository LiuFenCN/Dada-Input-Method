//! 配置读写层（镜像 C++ ConfigStore：yaml + 注册表 + 常用语 + 词库 + 配对）。
//! React 壳设置程序与原生 ime_settings.exe 读写同一批 yaml/注册表/词库文件。

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use serde_yaml::{Mapping, Number, Value};

// ============ 常量（与原生一致） ============

/// 模糊拼音 11 项（bitmask 与 ime_core 一致）
pub const FUZZY_NAMES: [&str; 11] = [
    "z/zh 混淆",
    "c/ch 混淆",
    "s/sh 混淆",
    "h/f 混淆",
    "n/l 混淆",
    "r/l 混淆",
    "an/ang 混淆",
    "en/eng 混淆",
    "in/ing 混淆",
    "ian/iang 混淆",
    "uan/uang 混淆",
];

/// 可选分类词库（与引擎 OPTIONAL_DICTS 顺序一致）
pub const DICT_OPT_IDS: [&str; 7] = ["idiom", "place", "name", "net", "slang", "poem", "tech"];
pub const DICT_OPT_NAMES: [&str; 7] = [
    "成语俗语", "地名", "人名", "网络流行语", "黑话词库", "诗词名句", "专业术语",
];

/// AI 提示词模板（词库管理页展示 + 「复制」按钮共用）
pub const DICT_PROMPT_TEMPLATE: &str =
    "“请生成 Rime 词库：每行 词<TAB>拼音<TAB>词频，拼音全小写、音节间空格分隔。主题：成语俗语，共 500 条。”";

const REG_ROOT: &str = r"Software\Dadashurufa\DadaIME";

// ============ 数据结构 ============

/// 单条常用语：编码 → 文本
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Phrase {
    pub code: String,
    pub text: String,
}

/// 自学习词库词条（user_dict.txt）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserDictEntry {
    pub mode: String, // P 全拼 / T 九键 / A 字间关联 / E 英文
    pub key: String,  // 拼音或九键数字串（A 行为前字）
    pub word: String, // 词（A 行为后字）
    pub count: String,
    /// 第 5 列：带空格拼音（daemon 的 `pinyin_spaced`，仅 P 行可能有）。
    /// 【v191】此前结构体只有 4 个字段，写回时会**丢掉这一列**。
    /// 实测当前库里第 5 列恒为空，丢掉暂无损失；但 daemon 的解析器明确支持
    /// `f.len() >= 5 && !f[4].is_empty() -> pinyin_spaced`，一旦将来填充了，
    /// 任何「删除词条/清空」都会静默抹掉拼音数据。保留该列可根除这个隐患。
    #[serde(default)]
    pub pinyin: String,
}

/// 自定义词库（注册表 CustomDicts）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomDict {
    pub id: String,
    pub name: String,
    pub enabled: bool,
}

/// 词条浏览结果（自学习 / 自研词库 / 可选词库 / 自定义词库）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DictBrowse {
    pub entries: Vec<UserDictEntry>,
    pub readonly: bool,
    pub path: String,
    pub name: String,
}

/// 单套配色方案：id + 展示名 + 全部颜色字段（#RRGGBB）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ColorScheme {
    pub id: String,
    pub name: String,
    pub colors: std::collections::BTreeMap<String, String>,
}

/// 完整设置状态（GET /api/state）
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AppState {
    // 候选框
    pub page_size: i32,
    pub color_scheme: String,
    pub color_schemes: Vec<String>,
    pub color_scheme_names: Vec<String>,
    pub horizontal: bool,
    pub font_face: String,
    pub font_point: i32,
    pub enter_selects: bool,
    /// 【联想 v249】上屏后联想（注册表 Association，默认开）
    pub association: bool,
    pub fuzzy_bits: u32,
    pub fuzzy_names: Vec<String>,
    pub candidate_follow: i32,
    /// 候选窗背景样式 0 纯色 1 毛玻璃 2 流光 3 星点
    pub bg_style: i32,
    /// 【v293】毛玻璃浓度 120~255（与候选窗共用同一个注册表值 GlassAlpha）
    #[serde(default = "default_glass_alpha")]
    pub glass_alpha: i32,
    /// 双拼方案 0 小鹤 1 自然码 2 智能ABC 3 微软 4 搜狗 5 紫光 6 星空 7 首道
    pub double_pinyin_scheme: i32,
    /// 【v382】当前输入方案：0 全拼 / 1 双拼 / 2 五笔86
    #[serde(default)]
    pub schema: i32,
    // 拼音注释
    pub show_comments: bool,
    pub comment_on_top: bool,
    pub comment_position: i32,
    // 外观增强
    pub theme_mode: i32,
    // 日间/夜间自动切换（日出日落）
    pub theme_auto_switch: bool,
    pub day_scheme: String,
    pub night_scheme: String,
    pub location_lat: String,
    pub location_lng: String,
    pub trad_mode: bool,
    pub quick_translate: bool,
    /// 英文补全候选（默认开）
    #[serde(default)]
    pub english_candidate: bool,
    /// 中文拼音显示在候选窗（默认关＝显示在输入框）
    #[serde(default)]
    pub pinyin_in_candidate: bool,
    /// 【v387】中英之间自动补空格（默认关）
    #[serde(default)]
    pub cn_en_space: bool,
    // 翻译多语言（源自动检测 + 目标语言）
    pub translate_src_lang: String,
    pub translate_tgt_lang: String,
    // 输入语言（词库输入方案：zh/en/ja/ko/ru/ug/bo/fr/de/es，默认 zh）
    pub input_lang: String,
    // 候选窗自定义
    pub custom_background: String,
    pub corner_image: String,
    pub corner_position: i32,
    pub sound_enabled: bool,
    pub sound_wav: String,
    // 游戏模式（游戏画面按键直通，输入框正常输入）
    pub game_mode: bool,
    pub game_process_list: String,
    /// 【A2】敏感输入保护：密码/支付/验证码框直通英文，不弹候选、不学习、不统计（默认开）
    #[serde(default = "default_sensitive_protect")]
    pub sensitive_input_protect: bool,
    // 按键提示（Keyviz 风格）
    pub keyviz_enabled: bool,
    pub keyviz_position: i32,
    pub keyviz_duration_ms: i32,
    pub keyviz_opacity: i32,
    pub keyviz_font_size: i32,
    pub keyviz_bg: i32,
    pub keyviz_text: i32,
    pub keyviz_mouse_track: i32,
    pub keyviz_anim: i32,
    pub keyviz_filter: i32,
    pub keyviz_filter_mode: i32,
    pub keyviz_keycap: i32,
    pub keyviz_mouse_follow: i32,
    pub keyviz_indicator_size: i32,
    // 常用语
    pub phrases: Vec<Phrase>,
    // 快捷键
    pub shortcut_cn_en: bool,
    pub shortcut_full_half: bool,
    pub shortcut_punct: bool,
    pub shortcut_page: bool,
    /// 是否按窗口记住中英文状态。
    /// 默认开：每个窗口各自保留上次的中/英状态（TSF 侧 MODE_BY_HWND）。
    /// 关掉后：切窗口不改中英文，全局一个状态，跟微软拼音一样。
    pub remember_window_mode: bool,
    /// 退格回溯：已上屏的输入按退格退回候选重选。
    /// 默认关——v348~v351 这条功能是「退格冒出旧拼音」的反复来源。
    pub backspace_undo_commit: bool,
    // 剪贴板
    pub clipboard_enabled: bool,
    pub clipboard_port: i32,
    pub clipboard_receive_dir: String,
    // 词库
    pub user_dict: Vec<UserDictEntry>,
    pub user_dict_path: String,
    pub enabled_dicts: String,
    pub dict_opt_ids: Vec<String>,
    pub dict_opt_names: Vec<String>,
    pub custom_dicts: Vec<CustomDict>,
    pub dict_dir: String,
    /// 词条数，顺序与词库列表一致：
    /// [自学习, 常用(core.dict), 生僻(core_rare.dict), ...可选(6), ...自定义]
    pub dict_counts: Vec<i32>,
    /// 【v195】生僻字词库是否启用（注册表 LoadRareDict）。
    /// 关掉可省下 45.7 万条对应的内存，代价是生僻词打不出。
    pub rare_dict_enabled: bool,
    pub dict_prompt_template: String,
    // 路径
    pub data_dir: String,
}

// ============ 路径 ============

fn exe_dir() -> PathBuf {
    match std::env::current_exe() {
        Ok(p) => p
            .parent()
            .map(|d| d.to_path_buf())
            .unwrap_or_else(|| PathBuf::from(".")),
        Err(_) => PathBuf::from("."),
    }
}

/// 数据目录：优先 DADA_DATA_DIR 环境变量（测试用），否则 exe 同目录 data
pub fn data_dir() -> PathBuf {
    if let Ok(d) = std::env::var("DADA_DATA_DIR") {
        if !d.is_empty() {
            return PathBuf::from(d);
        }
    }
    exe_dir().join("data")
}

fn yaml_path(name: &str) -> PathBuf {
    data_dir().join(name)
}

/// 用户配置目录 = %APPDATA%\Rime（与后端/ime-core 一致；不可用时回退 data）。
/// 注意：后端 WeaselServer 通过 rime_api->config_open("weasel") 读取的是
/// %APPDATA%\Rime 下的 weasel.yaml / weasel.custom.yaml，设置程序必须写同一份，
/// 否则「预览配色」与「候选窗实际配色」会不一致。
fn user_custom_dir() -> PathBuf {
    if let Ok(a) = std::env::var("APPDATA") {
        if !a.is_empty() {
            let p = PathBuf::from(a).join("Rime");
            if p.exists() || std::fs::create_dir_all(&p).is_ok() {
                return p;
            }
        }
    }
    data_dir()
}

fn weasel_custom() -> PathBuf {
    user_custom_dir().join("weasel.custom.yaml")
}
fn rime_custom() -> PathBuf {
    user_custom_dir().join("rime_ice.custom.yaml")
}
fn default_custom() -> PathBuf {
    user_custom_dir().join("default.custom.yaml")
}
fn weasel_yaml() -> PathBuf {
    yaml_path("weasel.yaml")
}

/// 词典目录 = <安装目录>\data\decoder
pub fn dict_dir() -> PathBuf {
    data_dir().join("decoder")
}



/// 首次启动迁移：旧版设置程序把配色写在 <安装目录>\data\weasel.custom.yaml，
/// 后端实际读 %APPDATA%\Rime\weasel.custom.yaml。若 APPDATA 版不存在或缺失
/// style/color_scheme，则把 data 版的关键字段合并过去（保留 APPDATA 版已有的
/// preset_color_schemes 等完整内容）。
pub fn migrate_legacy_custom() {
    let legacy = yaml_path("weasel.custom.yaml");
    if !legacy.exists() {
        return;
    }
    let legacy_doc: Option<serde_yaml::Value> =
        std::fs::read_to_string(&legacy).ok().and_then(|s| serde_yaml::from_str(&s).ok());
    let Some(legacy_doc) = legacy_doc else { return };
    let Some(legacy_patch) = legacy_doc.get("patch") else { return };
    if !legacy_patch.is_mapping() { return; }

    let target = weasel_custom();
    let mut doc: serde_yaml::Value = std::fs::read_to_string(&target)
        .ok()
        .and_then(|s| serde_yaml::from_str(&s).ok())
        .unwrap_or_else(|| serde_yaml::from_str("patch: {}
").unwrap());

    let need_update = {
        let patch = doc.get("patch");
        match patch {
            Some(p) => p.get("style").map(|s| s.get("color_scheme").is_none()).unwrap_or(true)
                || p.get("style/color_scheme").is_none(),
            None => true,
        }
    };

    if need_update {
        if let serde_yaml::Value::Mapping(root) = &mut doc {
            let patch = root.entry(serde_yaml::Value::String("patch".into()))
                .or_insert(serde_yaml::Value::Mapping(Default::default()));
            if let serde_yaml::Value::Mapping(pm) = patch {
                // 复制 style 子键
                if let Some(style) = legacy_patch.get("style") {
                    pm.insert(serde_yaml::Value::String("style".into()), style.clone());
                }
                // 复制扁平 style/* 键
                if let serde_yaml::Value::Mapping(lp) = legacy_patch {
                    for (k, v) in lp {
                        if let serde_yaml::Value::String(ks) = k {
                            if ks.starts_with("style/") {
                                pm.insert(serde_yaml::Value::String(ks.clone()), v.clone());
                            }
                        }
                    }
                }
            }
        }
        if let Ok(s) = serde_yaml::to_string(&doc) {
            let _ = std::fs::write(&target, s);
        }
    }
}

fn custom_phrases_path() -> PathBuf {
    dict_dir().join("custom_phrases.dict.yaml")
}

/// 自学习词库文件路径。
///
/// 【v191 关键修复】必须与 **daemon(dada_engine) 实际写入的文件**一致。
///
/// daemon 侧写死在 `src/bin/dada_engine.rs`：
///   `const USER_DICT: &str = r"D:\Program Files\DadaIME\data\user_dict.yaml";`
/// 而本函数原先返回 `%APPDATA%\DadaIME\user_dict.txt` —— 那是**早期版本残留**，
/// 自 2026-09-27 起再无任何写入。后果：
///   1) 设置页「自学习词条数」永远是那个陈废文件的 18920，用户打字再多也不变；
///   2) 「浏览词条 / 删除词条 / 清空自学习词库」全部作用在错文件上，删了等于没删。
///
/// 现优先返回 daemon 的真实文件（`<安装目录>\data\user_dict.yaml`）。
/// 由于设置程序与 daemon 同目录部署，`data_dir()` 解析结果一致。
/// 仅在 daemon 文件尚不存在时，才回退到旧的 APPDATA 路径（兼容未升级的老安装）。
pub fn user_dict_path() -> PathBuf {
    let primary = data_dir().join("user_dict.yaml");
    if primary.exists() {
        return primary;
    }
    // 兜底：老安装可能还没有 yaml，只有 APPDATA 下的旧 txt
    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.is_empty() {
            let legacy = PathBuf::from(appdata).join("DadaIME").join("user_dict.txt");
            if legacy.exists() {
                return legacy;
            }
        }
    }
    primary
}

// ============ YAML 工具 ============

fn load_yaml(p: &Path) -> Value {
    match std::fs::read_to_string(p) {
        Ok(s) => serde_yaml::from_str(&s).unwrap_or(Value::Null),
        Err(_) => Value::Null,
    }
}

fn save_yaml(p: &Path, root: &Value) -> bool {
    match serde_yaml::to_string(root) {
        Ok(s) => {
            if let Some(parent) = p.parent() {
                if !parent.exists() && std::fs::create_dir_all(parent).is_err() {
                    return false;
                }
            }
            std::fs::write(p, s).is_ok()
        }
        Err(_) => false,
    }
}

/// 取 patch 子节点（不存在则创建为 Mapping）
fn patch_node(root: &mut Value) -> &mut Value {
    if !root.is_mapping() {
        *root = Value::Mapping(Mapping::new());
    }
    let m = root.as_mapping_mut().unwrap();
    m.entry(Value::String("patch".into()))
        .or_insert_with(|| Value::Mapping(Mapping::new()));
    m.get_mut(&Value::String("patch".into())).unwrap()
}

fn get_nested<'a>(map: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = map;
    for key in path.split('/') {
        let m = cur.as_mapping()?;
        cur = m.get(&Value::String(key.to_string()))?;
    }
    Some(cur)
}

fn get_str(map: &Value, path: &str, def: &str) -> String {
    match get_nested(map, path) {
        Some(Value::String(s)) => s.clone(),
        _ => def.to_string(),
    }
}

fn get_int(map: &Value, path: &str, def: i32) -> i32 {
    match get_nested(map, path) {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(def as i64) as i32,
        _ => def,
    }
}

fn get_bool(map: &Value, path: &str, def: bool) -> bool {
    match get_nested(map, path) {
        Some(Value::Bool(b)) => *b,
        _ => def,
    }
}

fn set_nested(map: &mut Value, path: &str, value: Value) {
    let mut cur = map;
    let keys: Vec<&str> = path.split('/').collect();
    for (i, key) in keys.iter().enumerate() {
        let last = i == keys.len() - 1;
        let k = Value::String(key.to_string());
        if last {
            if !cur.is_mapping() {
                *cur = Value::Mapping(Mapping::new());
            }
            cur.as_mapping_mut().unwrap().insert(k, value);
            break;
        }
        if !cur.is_mapping() {
            *cur = Value::Mapping(Mapping::new());
        }
        let m = cur.as_mapping_mut().unwrap();
        if !m.get(&k).map_or(false, |v| v.is_mapping()) {
            m.insert(k.clone(), Value::Mapping(Mapping::new()));
        }
        let next = m.get_mut(&k).unwrap();
        cur = next;
    }
}

fn remove_nested(map: &mut Value, path: &str) {
    let keys: Vec<&str> = path.split('/').collect();
    if keys.is_empty() {
        return;
    }
    let mut cur = map;
    for (i, key) in keys.iter().enumerate() {
        let last = i == keys.len() - 1;
        let k = Value::String(key.to_string());
        if last {
            if let Some(m) = cur.as_mapping_mut() {
                m.remove(&k);
            }
            return;
        }
        if !cur.is_mapping() {
            return;
        }
        let m = cur.as_mapping_mut().unwrap();
        if !m.get(&k).map_or(false, |v| v.is_mapping()) {
            return;
        }
        cur = m.get_mut(&k).unwrap();
    }
}

// ============ 注册表 ============

fn reg_open() -> Option<winreg::RegKey> {
    use winreg::enums::*;
    use winreg::RegKey;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    // 先尝试直接打开（通常已存在），避免每次读取都走 CreateSubKey 的写路径
    hkcu.open_subkey_with_flags(REG_ROOT, KEY_READ | KEY_WRITE)
        .ok()
        .or_else(|| hkcu.create_subkey(REG_ROOT).ok().map(|(k, _)| k))
}

fn reg_read_dword(name: &str, def: u32) -> u32 {
    if let Some(key) = reg_open() {
        if let Ok(v) = key.get_value::<u32, _>(name) {
            return v;
        }
    }
    def
}

fn reg_read_str(name: &str, def: &str) -> String {
    if let Some(key) = reg_open() {
        if let Ok(v) = key.get_value::<String, _>(name) {
            return v;
        }
    }
    def.to_string()
}

fn reg_write_dword(name: &str, v: u32) -> bool {
    if let Some(key) = reg_open() {
        return key.set_value(name, &v).is_ok();
    }
    false
}

fn reg_write_str(name: &str, v: &str) -> bool {
    if let Some(key) = reg_open() {
        return key.set_value(name, &v).is_ok();
    }
    false
}

// ============ 读取：候选框 ============

pub fn page_size() -> i32 {
    // 与候选窗 UI（DadaWithWeasel 读注册表 PageSize）同源，避免"设置 9 实际 5"分裂。
    // 注册表有合法值则以其为准（写入时同步 yaml+注册表）；否则回退 yaml。
    let reg = reg_read_dword("PageSize", 0);
    if reg >= 3 && reg <= 9 {
        return reg as i32;
    }
    let mut root = load_yaml(&default_custom());
    let patch = patch_node(&mut root);
    let v = get_int(patch, "menu/page_size", 5);
    if v < 3 || v > 9 {
        5
    } else {
        v
    }
}

pub fn color_scheme() -> String {
    let mut root = load_yaml(&weasel_custom());
    let patch = patch_node(&mut root);
    get_str(patch, "style/color_scheme", "dada_wechat")
}

pub fn horizontal() -> bool {
    let mut root = load_yaml(&weasel_custom());
    let patch = patch_node(&mut root);
    get_bool(patch, "style/horizontal", true)
}

pub fn font_face() -> String {
    let mut root = load_yaml(&weasel_custom());
    let patch = patch_node(&mut root);
    get_str(patch, "style/font_face", "")
}

pub fn font_point() -> i32 {
    let mut root = load_yaml(&weasel_custom());
    let patch = patch_node(&mut root);
    let v = get_int(patch, "style/font_point", 14);
    if v < 8 || v > 32 {
        14
    } else {
        v
    }
}

pub fn enter_selects() -> bool {
    reg_read_dword("EnterSelectsCandidate", 0) != 0
}

/// 【联想 v249】上屏后联想。默认**开**（算法重做后才有资格默认开，见引擎
/// `Engine::assoc_enabled` 注释）。游戏通道（sid=0）不受此开关影响，恒关。
pub fn association() -> bool {
    reg_read_dword("Association", 1) != 0
}

pub fn fuzzy_bits() -> u32 {
    reg_read_dword("FuzzyConfig", 0x53F7)
}

pub fn show_comments() -> bool {
    let mut root = load_yaml(&rime_custom());
    let patch = patch_node(&mut root);
    get_bool(patch, "translator/always_show_comments", false)
}

pub fn comment_on_top() -> bool {
    let mut root = load_yaml(&weasel_custom());
    let patch = patch_node(&mut root);
    get_bool(patch, "style/comment_on_top", false)
}

/// 注音位置：0=下 1=上 2=右 3=左。优先读注册表 CommentPosition（DadaWithWeasel
/// 渲染用），无则从 yaml style/comment_position 回退，再回退 comment_on_top。
pub fn comment_position() -> i32 {
    let reg = reg_read_dword("CommentPosition", 0xFFFFFFFF);
    if reg <= 3 {
        return reg as i32;
    }
    let mut root = load_yaml(&weasel_custom());
    let patch = patch_node(&mut root);
    let pos = get_int(patch, "style/comment_position", -1);
    if (0..=3).contains(&pos) {
        return pos;
    }
    if comment_on_top() {
        1
    } else {
        0
    }
}

pub fn theme_mode() -> i32 {
    reg_read_dword("ThemeMode", 2) as i32
}

/// 系统当前是否偏好深色（AppsUseLightTheme == 0）。
pub fn system_prefers_dark() -> bool {
    use winreg::enums::*;
    use winreg::RegKey;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    hkcu.open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize")
        .ok()
        .and_then(|k| k.get_value::<u32, _>("AppsUseLightTheme").ok())
        .map(|v| v == 0)
        .unwrap_or(false)
}

/// 设置窗创建 WebView/标题栏前用的初始明暗（ThemeMode: 0 浅 / 1 深 / 2 跟随系统）。
pub fn initial_dark() -> bool {
    match theme_mode() {
        0 => false,
        1 => true,
        _ => system_prefers_dark(),
    }
}

// 日间/夜间自动切换（日出日落）
pub fn theme_auto_switch() -> bool {
    reg_read_dword("ThemeAutoSwitch", 0) != 0
}
pub fn day_scheme() -> String {
    reg_read_str("DayScheme", "dada_wechat")
}
pub fn night_scheme() -> String {
    reg_read_str("NightScheme", "dada_dark")
}
pub fn location_lat() -> String {
    reg_read_str("LocationLat", "23.1")
}
pub fn location_lng() -> String {
    reg_read_str("LocationLng", "114.4")
}

/// 通过 IP 定位自动获取经纬度（调用 ip-api.com，系统 curl.exe）
pub fn geo_locate() -> Option<(String, String)> {
    let out = std::process::Command::new("curl.exe")
        .args(["-s", "--max-time", "5", "http://ip-api.com/json/?fields=lat,lon"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout);
    let v: serde_json::Value = serde_json::from_str(&s).ok()?;
    let lat = v.get("lat")?.as_f64()?;
    let lon = v.get("lon")?.as_f64()?;
    Some((format!("{:.4}", lat), format!("{:.4}", lon)))
}

pub fn trad_mode() -> bool {
    reg_read_dword("TradMode", 0) != 0
}

pub fn quick_translate() -> bool {
    reg_read_dword("QuickTranslate", 1) != 0
}

pub fn english_candidate() -> bool {
    reg_read_dword("EnglishCandidate", 1) != 0
}

pub fn pinyin_in_candidate() -> bool {
    reg_read_dword("PinyinInCandidate", 0) != 0
}

/// 【v387】中英之间自动补空格，**默认关**（用户报「中文后打英文凭空多空格」）
pub fn cn_en_space() -> bool {
    reg_read_dword("CnEnSpace", 0) != 0
}

/// 翻译源语言：auto=自动检测（默认），或具体语言代码（zh-CN/en/ja/ko/ru/ug/bo/fr/de/es）
pub fn translate_src_lang() -> String {
    reg_read_str("TranslateSrcLang", "auto")
}

/// 翻译目标语言（默认 en）
pub fn translate_tgt_lang() -> String {
    reg_read_str("TranslateTargetLang", "en")
}

/// 翻译语言代码白名单（与后端 Translate.cpp 一致）
/// 当前输入语言（词库输入方案）：zh/en/ja/ko/ru/ug/bo/fr/de/es，默认 zh。
pub fn input_lang() -> String {
    let v = reg_read_str("InputLang", "zh");
    if INPUT_LANG_CODES.contains(&v.as_str()) { v } else { "zh".to_string() }
}

pub const INPUT_LANG_CODES: [&str; 10] =
    ["zh", "en", "ja", "ko", "ru", "ug", "bo", "fr", "de", "es"];

pub fn apply_input_lang(lang: &str) -> bool {
    if !INPUT_LANG_CODES.contains(&lang) {
        return false;
    }
    reg_write_str("InputLang", lang)
}

pub const TRANSLATE_LANG_CODES: [&str; 10] =
    ["zh-CN", "en", "ja", "ko", "ru", "ug", "bo", "fr", "de", "es"];

/// 写翻译源/目标语言（注册表，TSF 翻译每次读取；非法值回退默认）
pub fn apply_translate_langs(src: &str, tgt: &str) -> bool {
    let src = src.trim();
    let tgt = tgt.trim();
    let src_ok = src == "auto" || TRANSLATE_LANG_CODES.contains(&src);
    let tgt_ok = TRANSLATE_LANG_CODES.contains(&tgt);
    let s = if src_ok { src } else { "auto" };
    let t = if tgt_ok { tgt } else { "en" };
    reg_write_str("TranslateSrcLang", s) & reg_write_str("TranslateTargetLang", t)
}

pub fn custom_background() -> String {
    reg_read_str("CustomBackground", "")
}

pub fn corner_image() -> String {
    reg_read_str("CornerImage", "")
}

pub fn corner_position() -> i32 {
    let v = reg_read_dword("CornerPosition", 0);
    if v > 3 {
        0
    } else {
        v as i32
    }
}

pub fn sound_enabled() -> bool {
    reg_read_dword("SoundEnabled", 0) != 0
}

pub fn sound_wav() -> String {
    reg_read_str("SoundWav", "")
}

/// 游戏模式开关：注册表 GameMode=1 时启用（游戏画面按键直通）。
pub fn game_mode() -> bool {
    reg_read_dword("GameMode", 0) != 0
}

/// 敏感输入保护开关：注册表 SensitiveInputProtect=1 时启用（默认开启）。
pub fn sensitive_input_protect() -> bool {
    reg_read_dword("SensitiveInputProtect", 1) != 0
}

fn default_sensitive_protect() -> bool {
    true
}

/// 游戏进程列表（逗号分隔的 exe 名，如 "wegame.exe,minecraft.exe"）。
pub fn game_process_list() -> String {
    reg_read_str("GameProcessList", "")
}

/// 按键提示（Keyviz 风格）完整配置
pub struct KeyvizConfig {
    pub enabled: bool,
    pub position: i32,
    pub duration_ms: i32,
    pub opacity: i32,
    pub font_size: i32,
    pub bg: i32,
    pub text: i32,
    pub mouse_track: i32,
    pub anim: i32,
    pub filter: i32,
    pub filter_mode: i32,
    pub keycap: i32,
    pub mouse_follow: i32,
    pub indicator_size: i32,
}

/// 按键提示开关：注册表 KeyvizEnabled=1 时启用。
pub fn keyviz_enabled() -> bool {
    reg_read_dword("KeyvizEnabled", 0) != 0
}

/// 按键提示外观/行为配置（注册表）。
pub fn keyviz_position() -> i32 {
    reg_read_dword("KeyvizPosition", 0) as i32
}
pub fn keyviz_duration_ms() -> i32 {
    reg_read_dword("KeyvizDurationMs", 900) as i32
}
pub fn keyviz_opacity() -> i32 {
    reg_read_dword("KeyvizOpacity", 234) as i32
}
pub fn keyviz_font_size() -> i32 {
    reg_read_dword("KeyvizFontSize", 28) as i32
}
pub fn keyviz_bg() -> i32 {
    reg_read_dword("KeyvizBg", 0) as i32
}
pub fn keyviz_text() -> i32 {
    reg_read_dword("KeyvizText", 0) as i32
}
pub fn keyviz_mouse_track() -> i32 {
    reg_read_dword("KeyvizMouseTrack", 0) as i32
}
pub fn keyviz_anim() -> i32 {
    reg_read_dword("KeyvizAnim", 1) as i32
}
pub fn keyviz_filter() -> i32 {
    reg_read_dword("KeyvizFilter", 0) as i32
}
pub fn keyviz_filter_mode() -> i32 {
    reg_read_dword("KeyvizFilterMode", 0) as i32
}
pub fn keyviz_keycap() -> i32 {
    reg_read_dword("KeyvizKeycap", 0) as i32
}
pub fn keyviz_mouse_follow() -> i32 {
    reg_read_dword("KeyvizMouseFollow", 0) as i32
}
pub fn keyviz_indicator_size() -> i32 {
    reg_read_dword("KeyvizIndicatorSize", 50) as i32
}
/// 候选窗跟随模式：0=跟随输入光标（默认），1=跟随鼠标光标（server 端读取）
pub fn candidate_follow() -> i32 {
    reg_read_dword("CandidateFollow", 0) as i32
}
pub fn bg_style() -> i32 {
    // 【v293】默认值与候选窗（dada-tsf/config.rs）保持一致：两边都默认 1（毛玻璃）。
    // 之前这里默认 0、那边默认 1，读同一个注册表值却给出两套默认，属于双源。
    // 【v302】样式空间扩到 0..=4：0 纯色·标准、1 毛玻璃、2 动态·流光、3 动态·星点、4 纯色·渐变
    let v = reg_read_dword("BgStyle", 1) as i32;
    if (0..=4).contains(&v) {
        v
    } else {
        1
    }
}

fn default_glass_alpha() -> i32 {
    210
}

/// 【v293】毛玻璃浓度：候选窗与设置程序共用同一个注册表值 GlassAlpha。
pub fn glass_alpha() -> i32 {
    (reg_read_dword("GlassAlpha", 210) as i32).clamp(120, 255)
}

pub fn apply_glass_alpha(v: i32) -> bool {
    reg_write_dword("GlassAlpha", v.clamp(120, 255) as u32)
}

/// 【v293】主题 token：设置程序的 UI 也从"主题中心"这份配置取值。
///
/// 之前设置程序的玻璃浓淡/底色是 `index.css` 里写死的（`--glass-tint`、`--glass-a-top`…），
/// 候选窗那边读注册表 `ColorData`/`BgStyle`/`GlassAlpha` —— 两个界面看同一个主题却各说各话。
/// 这里把同一份值导出去，前端把它们灌进 CSS 变量，从此改一处两边一起变。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThemeTokens {
    /// 当前配色方案 id
    pub scheme: String,
    /// 候选窗背景样式 0 纯色 1 毛玻璃 2 流光 3 星点
    pub bg_style: i32,
    /// 毛玻璃浓度 0~255（与候选窗 SetLayeredWindowAttributes 用的是同一个数）
    pub glass_alpha: i32,
    /// 方案底色（#RRGGBB）
    pub back: String,
    /// 正文/候选文字色
    pub text: String,
    /// 高亮/强调色
    pub accent: String,
    /// 方案全量颜色，供需要更多字段的界面取用
    pub colors: std::collections::BTreeMap<String, String>,
}

pub fn theme_tokens() -> ThemeTokens {
    let scheme = color_scheme();
    let style = bg_style();
    let alpha = (reg_read_dword("GlassAlpha", 210) as i32).clamp(120, 255);
    // 【v293】底色必须取候选窗**真正在用**的那份：注册表 ColorData
    // （候选窗 dada-tsf 解析的就是它）。之前想从 weasel.yaml 的预设方案取，
    // 本机 yaml 里没有可用方案，取到的全是空值 —— 那就还是各说各话。
    let mut colors = parse_color_data_map(&reg_read_str("ColorData", ""));
    if colors.is_empty() {
        for s in color_scheme_data() {
            if s.id == scheme {
                colors = s.colors;
                break;
            }
        }
    }
    let pick = |key: &str, def: &str| -> String {
        colors
            .get(key)
            .cloned()
            .unwrap_or_else(|| def.to_string())
    };
    ThemeTokens {
        scheme,
        bg_style: style,
        glass_alpha: alpha,
        back: pick("back_color", "#1E1E24"),
        text: pick("candidate_text_color", "#E8E8EC"),
        accent: pick("hilited_candidate_back_color", "#3F8CFF"),
        colors,
    }
}

/// 解析注册表 `ColorData`：`key=0xAARRGGBB;key=...` → `{key: "#RRGGBB"}`
fn parse_color_data_map(s: &str) -> std::collections::BTreeMap<String, String> {
    let mut out = std::collections::BTreeMap::new();
    for part in s.split(';') {
        let t = part.trim();
        if t.is_empty() {
            continue;
        }
        let Some((k, v)) = t.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        let hex = if let Some(rest) = val.strip_prefix("0x").or_else(|| val.strip_prefix("0X")) {
            rest
        } else {
            val
        };
        let hex = hex.trim_start_matches('#');
        // 0xAARRGGBB → 取后 6 位 RGB；0xRRGGBB 直接用
        let rgb = if hex.len() == 8 { &hex[2..] } else { hex };
        if rgb.len() == 6 && rgb.chars().all(|c| c.is_ascii_hexdigit()) {
            out.insert(key.to_string(), format!("#{}", rgb.to_uppercase()));
        }
    }
    out
}

pub fn double_pinyin_scheme() -> i32 {
    let v = reg_read_dword("DoublePinyinScheme", 0) as i32;
    if (0..=7).contains(&v) {
        v
    } else {
        0
    }
}

/// 【v382】当前输入方案：0 全拼 / 1 双拼 / 2 五笔86
pub fn schema_mode() -> i32 {
    match reg_read_dword("Schema", 0) {
        2 => 2,
        1 => 1,
        _ => 0,
    }
}

/// 【v382】只改方案大类（不动双拼方案号）。写注册表后需重启引擎。
pub fn apply_schema_mode(v: i32) -> bool {
    let x = match v {
        2 => 2,
        1 => 1,
        _ => 0,
    };
    reg_write_dword("Schema", x)
}

pub fn apply_bg_style(v: i32) -> bool {
    let x = v.clamp(0, 4) as u32;
    reg_write_dword("BgStyle", x)
}

pub fn apply_double_pinyin_scheme(v: i32) -> bool {
    // -1 = 全拼（默认），0–7 = 双拼方案
    let x = if v < 0 { 0 } else { v.clamp(0, 7) as u32 };
    let ok = reg_write_dword("DoublePinyinScheme", x);
    // Schema: 0 全拼 1 双拼
    let ok2 = reg_write_dword("Schema", if v < 0 { 0 } else { 1 });
    ok && ok2
}

pub fn apply_candidate_follow(v: i32) -> bool {
    reg_write_dword("CandidateFollow", v as u32)
}

/// 写按键提示全部配置（注册表），保存后重启 dada_keyviz.exe 立即生效。
pub fn save_keyviz(cfg: &KeyvizConfig) -> bool {
    let _ = reg_write_dword("KeyvizEnabled", if cfg.enabled { 1 } else { 0 });
    let _ = reg_write_dword("KeyvizPosition", cfg.position as u32);
    let _ = reg_write_dword("KeyvizDurationMs", cfg.duration_ms as u32);
    let _ = reg_write_dword("KeyvizOpacity", cfg.opacity as u32);
    let _ = reg_write_dword("KeyvizFontSize", cfg.font_size as u32);
    let _ = reg_write_dword("KeyvizBg", cfg.bg as u32);
    let _ = reg_write_dword("KeyvizText", cfg.text as u32);
    let _ = reg_write_dword("KeyvizMouseTrack", cfg.mouse_track as u32);
    let _ = reg_write_dword("KeyvizAnim", cfg.anim as u32);
    let _ = reg_write_dword("KeyvizFilter", cfg.filter as u32);
    let _ = reg_write_dword("KeyvizFilterMode", cfg.filter_mode as u32);
    let _ = reg_write_dword("KeyvizKeycap", cfg.keycap as u32);
    let _ = reg_write_dword("KeyvizMouseFollow", cfg.mouse_follow as u32);
    let _ = reg_write_dword("KeyvizIndicatorSize", cfg.indicator_size as u32);
    let ok = true;
    // 重启进程使配置立即生效：先同步杀掉旧实例，再启动新实例（避免单实例互斥导致新实例退出）
    // 全部走 run_detached（CREATE_NO_WINDOW），杜绝终端窗口闪现
    let _ = run_detached(std::path::Path::new("taskkill"), &["/IM", "dada_keyviz.exe", "/F"]);
    std::thread::sleep(std::time::Duration::from_millis(300));
    if cfg.enabled {
        let exe = exe_dir().join("dada_keyviz.exe");
        if exe.exists() {
            let _ = run_detached(&exe, &[]);
        }
    }
    ok
}

/// 应用按键提示开关：写注册表并启停 dada_keyviz.exe（exe 同目录）。
/// 启用 → 启动进程（单实例互斥）；关闭 → 结束进程。
pub fn apply_keyviz(enabled: bool) -> bool {
    let ok = reg_write_dword("KeyvizEnabled", if enabled { 1 } else { 0 });
    let exe = exe_dir().join("dada_keyviz.exe");
    if enabled {
        if exe.exists() {
            let _ = run_detached(&exe, &[]);
        }
    } else {
        let _ = run_detached(std::path::Path::new("taskkill"), &["/IM", "dada_keyviz.exe", "/F"]);
    }
    ok
}

/// 从 <安装目录>\data\weasel.yaml 解析指定配色方案，生成 ColorData 键值串
/// （与 DadaWithWeasel 读取的格式一致："text_color=0xaarrggbb;back_color=…;"）。
/// ime-settings 保存外观时同步写 ColorData，否则 WeaselServer 读到空串会回退
/// 内置默认配色，造成「选的微信主题实际不是微信」。
pub fn resolve_color_data(scheme: &str) -> String {
    const KEYS: [&str; 16] = [
        "text_color", "candidate_text_color", "candidate_back_color", "back_color",
        "border_color", "shadow_color", "hilited_text_color", "hilited_back_color",
        "hilited_candidate_text_color", "hilited_candidate_back_color",
        "hilited_label_text_color", "hilited_comment_text_color",
        "label_color", "comment_text_color", "prevpage_color", "nextpage_color",
    ];
    let root = load_yaml(&weasel_yaml());
    if let Some(sc) = root.get("preset_color_schemes").and_then(|ps| ps.get(scheme)) {
        let mut out = String::new();
        for k in KEYS {
            let Some(v) = sc.get(k) else { continue };
            // 颜色必须字符串/整数两路都取：weasel.yaml 写的是裸 `0x262626`，YAML 1.1
            // 会解析成**整数**，只认 as_str() 会让整串 ColorData 变空 —— 表现就是
            // 「换了配色方案/日夜配色没反应」（预览走的是另一条已处理整数的路径，所以
            // 界面上看着是对的，更容易误判）。
            let raw = match (v.as_str(), v.as_u64()) {
                (Some(s), _) => s.to_string(),
                (None, Some(n)) => {
                    if n > 0xFFFFFF {
                        format!("0x{n:08X}")
                    } else {
                        format!("0x{n:06X}")
                    }
                }
                _ => continue,
            };
            if let Some(argb) = normalize_argb(&raw) {
                out.push_str(k);
                out.push_str("=0x");
                out.push_str(&argb);
                out.push(';');
            }
        }
        return out;
    }
    // 【v294】yaml 里没有这个 id：可能是内置品牌配色（dada_sougou / dada_wechat / dada_dark）。
    // 之前这些 id 在列表里但点上去是空数据 —— 现在从代码里的定义生成同一格式的 ColorData。
    if let Some(b) = builtin_scheme(scheme) {
        let mut out = String::new();
        for k in KEYS {
            let Some(v) = b.colors.get(k) else { continue };
            if let Some(argb) = normalize_argb(v) {
                out.push_str(k);
                out.push_str("=0x");
                out.push_str(&argb);
                out.push(';');
            }
        }
        return out;
    }
    String::new()
}

/// 配色值转 8 位 ARGB（支持 0xRRGGBB / #RRGGBB / 0xaarrggbb / 十进制 ARGB 整数）
fn normalize_argb(s: &str) -> Option<String> {
    let t = s.trim();
    let hex = t
        .strip_prefix("0x")
        .or_else(|| t.strip_prefix("0X"))
        .or_else(|| t.strip_prefix('#'));
    if let Some(h) = hex {
        if h.len() == 6 {
            return Some(format!("ff{}", h.to_ascii_lowercase()));
        }
        if h.len() == 8 {
            return Some(h.to_ascii_lowercase());
        }
        return None;
    }
    // 十进制（weasel.yaml 的 color_format: argb 时可能是十进制整数）
    if let Ok(v) = t.parse::<u64>() {
        if v > 0xFF_FF_FF_FF {
            return None;
        }
        return Some(format!("{:08x}", v));
    }
    None
}

pub fn color_schemes() -> Vec<String> {
    let mut out: Vec<String> = BUILTIN_SCHEME_IDS.iter().map(|s| s.to_string()).collect();
    let root = load_yaml(&weasel_yaml());
    if let Some(preset) = root.get("preset_color_schemes") {
        if let Some(m) = preset.as_mapping() {
            for k in m.keys() {
                if let Value::String(s) = k {
                    out.push(s.clone());
                }
            }
        }
    }
    let mut uniq: Vec<String> = Vec::new();
    for s in out {
        if !uniq.contains(&s) {
            uniq.push(s);
        }
    }
    uniq
}

/// 与 color_schemes() 一一对应的中文名称列表（从 weasel.yaml 的 name 字段读取）
pub fn color_scheme_names() -> Vec<String> {
    let ids = color_schemes();
    let root = load_yaml(&weasel_yaml());
    let mut name_map = std::collections::HashMap::new();
    if let Some(preset) = root.get("preset_color_schemes") {
        if let Some(m) = preset.as_mapping() {
            for (k, v) in m {
                if let (Value::String(id), Some(cmap)) = (k, v.as_mapping()) {
                    let name = match cmap.get(&Value::String("name".into())) {
                        Some(Value::String(n)) => n.clone(),
                        _ => id.clone(),
                    };
                    name_map.insert(id.clone(), name);
                }
            }
        }
    }
    ids.iter()
        .map(|id| {
            // 内置配色不在 yaml 里，名字从代码定义取（否则列表里会显示成 dada_light 这种 id）
            if let Some(b) = builtin_scheme(id) {
                return b.name;
            }
            name_map.get(id).cloned().unwrap_or_else(|| id.clone())
        })
        .collect()
}

/// 候选窗配色涉及的全部颜色字段（按显示顺序，前端预览/编辑共用）
pub const COLOR_FIELDS: [&str; 16] = [
    "back_color",
    "candidate_back_color",
    "text_color",
    "candidate_text_color",
    "hilited_back_color",
    "hilited_candidate_back_color",
    "hilited_text_color",
    "hilited_candidate_text_color",
    "hilited_label_text_color",
    "hilited_comment_text_color",
    "label_color",
    "comment_text_color",
    "border_color",
    "shadow_color",
    "prevpage_color",
    "nextpage_color",
];

/// 把 yaml 中的 0xRRGGBB 转成网页用的 #RRGGBB（无法解析返回空串）
fn hex_to_css(v: &str) -> String {
    let t = v.trim();
    let t = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")).unwrap_or(t);
    if (t.len() != 6 && t.len() != 8) || !t.chars().all(|c| c.is_ascii_hexdigit()) {
        return String::new();
    }
    format!("#{}", t.to_lowercase())
}

/// 把网页用的 #RRGGBB 转回 yaml 的 0xRRGGBB（无法解析返回原串）
fn css_to_hex(v: &str) -> String {
    let t = v.trim();
    let t = t.strip_prefix('#').unwrap_or(t);
    if t.len() == 6 && t.chars().all(|c| c.is_ascii_hexdigit()) {
        return format!("0x{}", t.to_uppercase());
    }
    v.to_string()
}

/// 【v294】内置的「哒哒」品牌配色（不依赖 weasel.yaml，随程序走）。
///
/// `color_schemes()` 一直把这三个 id 排在列表最前面，但 `resolve_color_data()` 只读 yaml，
/// 而 yaml 里没有这三个 id —— 于是选中它们是**空数据**、界面点了没反应；
/// 本次 yaml 丢失后更是整个列表都没了。这里给它们补上真实配色：
/// `dada_wechat` 用注册表 ColorData 的现有值（这就是它本来的样子），
/// `dada_sougou` 是浅色品牌风、`dada_dark` 是更黑的深色风。
fn builtin_scheme(id: &str) -> Option<ColorScheme> {
    let (name, pairs): (&str, &[(&str, &str)]) = match id {
        "dada_wechat" => (
            "哒哒·微信风",
            &[
                ("text_color", "#C8CCD4"),
                ("candidate_text_color", "#C8CCD4"),
                ("candidate_back_color", "#23262F"),
                ("back_color", "#1A1D24"),
                ("border_color", "#3A3F4B"),
                ("shadow_color", "#10151C"),
                ("hilited_text_color", "#FFFFFF"),
                ("hilited_back_color", "#203A2C"),
                // 微信输入法标志性的高亮绿（微信品牌绿 #07C160），白字
                ("hilited_candidate_text_color", "#FFFFFF"),
                ("hilited_candidate_back_color", "#07C160"),
                ("hilited_label_text_color", "#FFFFFF"),
                ("hilited_comment_text_color", "#E8FFF2"),
                ("label_color", "#7A8290"),
                ("comment_text_color", "#7A8290"),
                ("prevpage_color", "#7A8290"),
                ("nextpage_color", "#7A8290"),
            ],
        ),
        "dada_sougou" => (
            "哒哒·搜狗风",
            &[
                ("text_color", "#2B2F36"),
                ("candidate_text_color", "#2B2F36"),
                ("candidate_back_color", "#FFFFFF"),
                ("back_color", "#F7F8FA"),
                ("border_color", "#DCE0E6"),
                ("shadow_color", "#33000000"),
                ("hilited_text_color", "#2B2F36"),
                ("hilited_back_color", "#E8EEFB"),
                ("hilited_candidate_text_color", "#FFFFFF"),
                ("hilited_candidate_back_color", "#2F7CF6"),
                ("hilited_label_text_color", "#FFFFFF"),
                ("hilited_comment_text_color", "#E3ECFF"),
                ("label_color", "#8A8F99"),
                ("comment_text_color", "#8A8F99"),
                ("prevpage_color", "#8A8F99"),
                ("nextpage_color", "#8A8F99"),
            ],
        ),
        "dada_dark" => (
            "哒哒·极夜",
            &[
                ("text_color", "#E4E6EB"),
                ("candidate_text_color", "#E4E6EB"),
                ("candidate_back_color", "#16171B"),
                ("back_color", "#101114"),
                ("border_color", "#2B2E36"),
                ("shadow_color", "#00000000"),
                ("hilited_text_color", "#FFFFFF"),
                ("hilited_back_color", "#1E2027"),
                ("hilited_candidate_text_color", "#FFFFFF"),
                ("hilited_candidate_back_color", "#5B8CFF"),
                ("hilited_label_text_color", "#FFFFFF"),
                ("hilited_comment_text_color", "#C9D6FF"),
                ("label_color", "#6E7480"),
                ("comment_text_color", "#6E7480"),
                ("prevpage_color", "#6E7480"),
                ("nextpage_color", "#6E7480"),
            ],
        ),
        "dada_light" => (
            "哒哒·晴空",
            &[
                ("text_color", "#1F242B"),
                ("candidate_text_color", "#1F242B"),
                ("candidate_back_color", "#FFFFFF"),
                ("back_color", "#F4F6F9"),
                ("border_color", "#D6DBE3"),
                ("shadow_color", "#33000000"),
                ("hilited_text_color", "#0F1720"),
                ("hilited_back_color", "#E6F1FF"),
                ("hilited_candidate_text_color", "#0B1220"),
                ("hilited_candidate_back_color", "#7FB2FF"),
                ("hilited_label_text_color", "#0B1220"),
                ("hilited_comment_text_color", "#12325C"),
                ("label_color", "#77808C"),
                ("comment_text_color", "#77808C"),
                ("prevpage_color", "#77808C"),
                ("nextpage_color", "#77808C"),
            ],
        ),
        "dada_warm" => (
            "哒哒·暖沙",
            &[
                ("text_color", "#3A3128"),
                ("candidate_text_color", "#3A3128"),
                ("candidate_back_color", "#FDF8F0"),
                ("back_color", "#F6EEE1"),
                ("border_color", "#E0D3BF"),
                ("shadow_color", "#33000000"),
                ("hilited_text_color", "#2A2118"),
                ("hilited_back_color", "#F6E4C8"),
                ("hilited_candidate_text_color", "#FFFFFF"),
                ("hilited_candidate_back_color", "#C98A3C"),
                ("hilited_label_text_color", "#FFFFFF"),
                ("hilited_comment_text_color", "#F3E3CC"),
                ("label_color", "#9A8B77"),
                ("comment_text_color", "#9A8B77"),
                ("prevpage_color", "#9A8B77"),
                ("nextpage_color", "#9A8B77"),
            ],
        ),
        "dada_ink" => (
            "哒哒·墨玉",
            &[
                ("text_color", "#DDE3E6"),
                ("candidate_text_color", "#DDE3E6"),
                ("candidate_back_color", "#22282C"),
                ("back_color", "#191E21"),
                ("border_color", "#333C42"),
                ("shadow_color", "#00000000"),
                ("hilited_text_color", "#FFFFFF"),
                ("hilited_back_color", "#263037"),
                ("hilited_candidate_text_color", "#FFFFFF"),
                ("hilited_candidate_back_color", "#3FB6A8"),
                ("hilited_label_text_color", "#062521"),
                ("hilited_comment_text_color", "#B9E9E2"),
                ("label_color", "#71807F"),
                ("comment_text_color", "#71807F"),
                ("prevpage_color", "#71807F"),
                ("nextpage_color", "#71807F"),
            ],
        ),
        "dada_sakura" => (
            "哒哒·樱粉",
            &[
                ("text_color", "#3B2C31"),
                ("candidate_text_color", "#3B2C31"),
                ("candidate_back_color", "#FFF7F9"),
                ("back_color", "#FBF0F3"),
                ("border_color", "#EFD9E0"),
                ("shadow_color", "#33000000"),
                ("hilited_text_color", "#FFFFFF"),
                ("hilited_back_color", "#FFE1EA"),
                ("hilited_candidate_text_color", "#FFFFFF"),
                ("hilited_candidate_back_color", "#E86A93"),
                ("hilited_label_text_color", "#FFFFFF"),
                ("hilited_comment_text_color", "#FFE6EE"),
                ("label_color", "#A2848E"),
                ("comment_text_color", "#A2848E"),
                ("prevpage_color", "#A2848E"),
                ("nextpage_color", "#A2848E"),
            ],
        ),
        _ => return None,
    };
    let colors = pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    Some(ColorScheme {
        id: id.to_string(),
        name: name.to_string(),
        colors,
    })
}

/// 读取 weasel.yaml 全部配色方案的完整颜色数据（含名称与每个颜色字段）
pub fn color_scheme_data() -> Vec<ColorScheme> {
    let mut out: Vec<ColorScheme> = Vec::new();
    // 品牌内置配色随程序走，不依赖 data\weasel.yaml 是否还在
    for id in BUILTIN_SCHEME_IDS {
        if let Some(s) = builtin_scheme(id) {
            out.push(s);
        }
    }
    let root = load_yaml(&weasel_yaml());
    let m = root
        .get("preset_color_schemes")
        .and_then(|p| p.as_mapping());
    for (k, v) in m.into_iter().flat_map(|m| m.iter()) {
        let Value::String(id) = k else { continue };
        let Some(cmap) = v.as_mapping() else { continue };
        let mut colors = std::collections::BTreeMap::new();
        for (ck, cv) in cmap {
            let Value::String(fk) = ck else { continue };
            // YAML 中 0xRRGGBB 可能被解析为整数，需同时处理字符串和整数
            let raw = if let Some(s) = cv.as_str() {
                s.to_string()
            } else if let Some(n) = cv.as_u64() {
                if n > 0xFFFFFF { format!("0x{:08X}", n) } else { format!("0x{:06X}", n) }
            } else if let Some(n) = cv.as_i64() {
                let u = n as u64;
                if u > 0xFFFFFF { format!("0x{:08X}", u) } else { format!("0x{:06X}", u) }
            } else {
                continue;
            };
            let css = hex_to_css(&raw);
            if !css.is_empty() {
                colors.insert(fk.clone(), css);
            }
        }
        let yaml_name = match cmap.get(&Value::String("name".into())) {
            Some(Value::String(n)) if !n.is_empty() => Some(n.clone()),
            _ => None,
        };
        // 保存过的内置方案会落到 yaml：同名时以 yaml 自定义颜色覆盖内置默认，
        // 不重复插入一条（否则下拉列表会出现两个 dada_wechat）；缺失字段用内置值补齐。
        if let Some(existing) = out.iter_mut().find(|s| &s.id == id) {
            if let Some(b) = builtin_scheme(id) {
                for (fk, fv) in b.colors {
                    existing.colors.entry(fk).or_insert(fv);
                }
            }
            existing.colors.extend(colors);
            if let Some(n) = yaml_name {
                existing.name = n;
            }
        } else {
            out.push(ColorScheme {
                id: id.clone(),
                name: yaml_name.unwrap_or_else(|| id.clone()),
                colors,
            });
        }
    }
    // 【v294】自愈兜底：`data\weasel.yaml` 缺失时（本次事故就是它被部署覆盖掉了），
    // 上面一个方案都取不到 → 设置页「配色方案」列表整块消失，用户看到的是
    // "之前的那些主题样式怎么都不见了"。这里改成用注册表 `ColorData`（主题中心
    // 的真实值）合成一条「当前配色」，至少保证列表不空、当前配色可回选。
    if out.is_empty() {
        let mut colors = parse_color_data_map(&reg_read_str("ColorData", ""));
        if !colors.is_empty() {
            if !colors.contains_key("name") {
                colors.insert("name".to_string(), "当前配色（本机）".to_string());
            }
            out.push(ColorScheme {
                id: "dada_local".to_string(),
                name: "当前配色（本机）".to_string(),
                colors,
            });
        }
    }
    // 【v294】当前配色方案 id 在列表里找不到时（本机 `ColorScheme=dada_wechat`，
    // 但还原的 weasel.yaml 里没有这个 id —— 旧安装留下的悬空 id），
    // 用注册表 ColorData 合成一条「当前配色（本机）」放在最前，让当前样式可见、可回选。
    if !out.iter().any(|s| s.id == color_scheme()) {
        let colors = parse_color_data_map(&reg_read_str("ColorData", ""));
        if !colors.is_empty() {
            out.insert(
                0,
                ColorScheme {
                    id: LOCAL_SCHEME_ID.to_string(),
                    name: "当前配色（本机）".to_string(),
                    colors,
                },
            );
        }
    }
    out
}

/// 本机合成方案的固定 id（weasel.yaml 中没有当前方案时使用）
const LOCAL_SCHEME_ID: &str = "dada_local";

/// 【v295】自研内置配色（随程序分发，不依赖任何外部对照源）。
/// 顺序即设置页里的显示顺序：品牌风 → 浅色/暖色 → 深色/极夜。
pub const BUILTIN_SCHEME_IDS: [&str; 7] = [
    "dada_wechat",
    "dada_sougou",
    "dada_light",
    "dada_warm",
    "dada_sakura",
    "dada_dark",
    "dada_ink",
];

/// 当前方案 id 是否真的存在（不存在时回退到本机合成方案）
pub fn color_scheme_resolved() -> String {
    let cur = color_scheme();
    if color_scheme_data().iter().any(|s| s.id == cur) {
        cur
    } else {
        LOCAL_SCHEME_ID.to_string()
    }
}

/// 把修改后的配色写回 weasel.yaml 的 preset_color_schemes[id]，成功返回 true。
///
/// 【v396】之前只处理 yaml 里**已有**的方案，而 7 套内置方案只存在于代码
/// `builtin_scheme()` 里、weasel.yaml 往往根本不生成 ⇒ 点「保存配色」必失败。
/// 现在缺失 yaml / 缺失 preset_color_schemes / 缺失该内置 id 都会按内置值补建，
/// 写入后同步刷新注册表 ColorData（当前方案/日夜配色），候选窗立即换色。
pub fn save_color_scheme(id: &str, colors: &std::collections::BTreeMap<String, String>) -> bool {
    use serde_yaml::Mapping;
    let mut root = load_yaml(&weasel_yaml());
    if !root.is_mapping() {
        root = Value::Mapping(Mapping::new());
    }
    let root_map = root.as_mapping_mut().unwrap();
    let preset = root_map
        .entry(Value::String("preset_color_schemes".into()))
        .or_insert_with(|| Value::Mapping(Mapping::new()));
    if !preset.is_mapping() {
        *preset = Value::Mapping(Mapping::new());
    }
    let m = preset.as_mapping_mut().unwrap();
    let key = Value::String(id.to_string());
    let builtin = builtin_scheme(id);
    if !m.contains_key(&key) {
        let Some(b) = builtin.as_ref() else {
            return false;
        };
        let mut sm = Mapping::new();
        sm.insert(Value::String("name".into()), Value::String(b.name.clone()));
        for (k, v) in &b.colors {
            sm.insert(Value::String(k.clone()), Value::String(css_to_hex(v)));
        }
        m.insert(key.clone(), Value::Mapping(sm));
    }
    let Some(scheme) = m.get_mut(&key) else { return false };
    if !scheme.is_mapping() {
        return false;
    }
    let sm = scheme.as_mapping_mut().unwrap();
    // 老 yaml 里若只有部分字段，先用内置值补齐缺失项，避免保存后仍有空字段
    if let Some(b) = builtin.as_ref() {
        for (k, v) in &b.colors {
            let kk = Value::String(k.clone());
            if !sm.contains_key(&kk) {
                sm.insert(kk, Value::String(css_to_hex(v)));
            }
        }
        if !sm.contains_key(&Value::String("name".into())) {
            sm.insert(Value::String("name".into()), Value::String(b.name.clone()));
        }
    }
    for (fk, css) in colors {
        let css = css.trim();
        let css = css.strip_prefix('#').unwrap_or(css);
        if css.len() == 6 && css.chars().all(|c| c.is_ascii_hexdigit()) {
            sm.insert(Value::String(fk.clone()), Value::String(css_to_hex(css)));
        }
    }
    if !save_yaml(&weasel_yaml(), &root) {
        return false;
    }
    // 立即镜像到注册表：候选窗（dada-tsf）只认 ColorData，不等部署/重启输入法
    if color_scheme() == id {
        reg_write_str("ColorData", &resolve_color_data(id));
    }
    let _ = sync_day_night_color_data();
    true
}

/// 【v397】新增一套自定义配色方案（复制当前编辑的颜色，另起名称保存）。
/// id 由后端生成 `custom_<毫秒时间戳>`，避免与内置方案冲突；写入 weasel.yaml 后
/// 返回新 id，前端再调用外观应用接口把它设为当前方案。
pub fn create_color_scheme(
    name: &str,
    colors: &std::collections::BTreeMap<String, String>,
) -> Option<String> {
    use serde_yaml::Mapping;
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let mut root = load_yaml(&weasel_yaml());
    if !root.is_mapping() {
        root = Value::Mapping(Mapping::new());
    }
    let root_map = root.as_mapping_mut()?;
    let preset = root_map
        .entry(Value::String("preset_color_schemes".into()))
        .or_insert_with(|| Value::Mapping(Mapping::new()));
    if !preset.is_mapping() {
        *preset = Value::Mapping(Mapping::new());
    }
    let m = preset.as_mapping_mut()?;
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let mut id = format!("custom_{millis}");
    let mut seq = 1u32;
    while m.contains_key(&Value::String(id.clone())) {
        id = format!("custom_{millis}_{seq}");
        seq += 1;
    }
    // 以微信风内置的完整 16 色为兜底，用户没传到的字段也有合法颜色
    let mut sm = Mapping::new();
    sm.insert(Value::String("name".into()), Value::String(name.to_string()));
    if let Some(b) = builtin_scheme("dada_wechat") {
        for (k, v) in &b.colors {
            sm.insert(Value::String(k.clone()), Value::String(css_to_hex(v)));
        }
    }
    for (fk, css) in colors {
        let css = css.trim();
        let css = css.strip_prefix('#').unwrap_or(css);
        if css.len() == 6 && css.chars().all(|c| c.is_ascii_hexdigit()) {
            sm.insert(Value::String(fk.clone()), Value::String(css_to_hex(css)));
        }
    }
    m.insert(Value::String(id.clone()), Value::Mapping(sm));
    if !save_yaml(&weasel_yaml(), &root) {
        return None;
    }
    Some(id)
}

// ============ 读取：快捷键 / 剪贴板 ============

pub fn shortcut_cn_en() -> bool {
    reg_read_dword("ShortcutCnEn", 1) != 0
}
pub fn shortcut_full_half() -> bool {
    reg_read_dword("ShortcutFullHalf", 1) != 0
}
pub fn shortcut_punct() -> bool {
    reg_read_dword("ShortcutPunct", 1) != 0
}
pub fn shortcut_page() -> bool {
    reg_read_dword("ShortcutPage", 1) != 0
}

/// 按窗口记住中英文状态（TSF 壳里的 MODE_BY_HWND）。默认开。
pub fn remember_window_mode() -> bool {
    reg_read_dword("RememberWindowMode", 1) != 0
}

/// 退格回溯上一次输入（TSF 壳里的 `try_undo_commit`）。
/// 【v393】已停用，默认关闭；TSF 端退格不再走整串回溯。
pub fn backspace_undo_commit() -> bool {
    reg_read_dword("BackspaceUndoCommit", 0) != 0
}

pub fn clipboard_enabled() -> bool {
    reg_read_dword("ClipboardSyncEnabled", 1) != 0
}
pub fn clipboard_port() -> i32 {
    let v = reg_read_dword("ClipboardSyncPort", 15987);
    if v < 1024 || v > 65535 {
        15987
    } else {
        v as i32
    }
}

/// 文件/图片接收目录（注册表 ClipboardReceiveDir；缺省 %APPDATA%\Rime\transfers）
pub fn clipboard_receive_dir() -> String {
    let v = reg_read_str("ClipboardReceiveDir", "");
    if !v.trim().is_empty() {
        return v;
    }
    std::env::var("APPDATA")
        .map(|p| format!("{}\\Rime\\transfers", p))
        .unwrap_or_else(|_| "transfers".to_string())
}

// ============ 常用语 ============

pub fn custom_phrases() -> Vec<Phrase> {
    let mut out = Vec::new();
    let p = custom_phrases_path();
    if !p.exists() {
        return out;
    }
    if let Ok(content) = std::fs::read_to_string(&p) {
        for line in content.lines() {
            let t = line.trim_end_matches(['\r', '\n']);
            if t.is_empty() || t.starts_with('#') || t == "---" || t == "..." {
                continue;
            }
            if let Some(tab) = t.find('\t') {
                let code = &t[..tab];
                let rest = &t[tab + 1..];
                let text = match rest.find('\t') {
                    Some(tab2) => &rest[..tab2],
                    None => rest,
                };
                if code.is_empty() || text.is_empty() {
                    continue;
                }
                // 触发文本：不允许空白/#（避免与行结构/注释混淆），其余字符均可（含 @ 等符号）
                let code = normalize_halfwidth(code);
                let valid_code = !code
                    .chars()
                    .any(|c| c.is_whitespace() || c == '#');
                if valid_code {
                    out.push(Phrase {
                        code: code.to_string(),
                        text: text.to_string(),
                    });
                }
            }
        }
    }
    out
}

pub fn apply_custom_phrases(phrases: &[Phrase]) -> bool {
    let p = custom_phrases_path();
    if let Some(parent) = p.parent() {
        if !parent.exists() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    let mut s = String::new();
    s.push_str("---\n");
    s.push_str("name: custom_phrases\n");
    s.push_str("version: \"1.0\"\n");
    s.push_str("sort: by_weight\n");
    s.push_str("use_preset_vocabulary: false\n");
    s.push_str("...\n");
    for ph in phrases {
        let code = normalize_halfwidth(&ph.code.trim());
        let text = ph.text.trim();
        if code.is_empty() || text.is_empty() {
            continue;
        }
        s.push_str(&format!("{}\t{}\t100\n", code, text));
    }
    std::fs::write(&p, s).is_ok()
}

/// 全角→半角归一化（U+FF01~U+FF5E → ASCII）：保证触发文本以 @ 等半角符号保存，
/// 避免用户在设置界面中文态输入 @ 时被全角化（＠）导致解码端查不到。
fn normalize_halfwidth(s: &str) -> String {
    s.chars()
        .map(|c| {
            let u = c as u32;
            if (0xFF01..=0xFF5E).contains(&u) {
                char::from_u32(u - 0xFEE0).unwrap_or(c)
            } else {
                c
            }
        })
        .collect()
}

// ============ 自学习词库（user_dict.txt） ============

fn read_text_file(p: &Path) -> Option<String> {
    std::fs::read(p)
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// 写文本文件（**原子写**：临时文件 + rename）。
///
/// 【为何必须原子】原实现用 `fs::write`，即"截断 + 写入"。而 daemon 会同时读这些
/// 文件（用户词库/自定义词库），撞进写入窗口就会读到**空文件**或半截内容。
/// 用户报「自学习词库变成 0」即此类竞态。写入一律走 temp + rename，
/// 读者永远只会看到「旧版完整」或「新版完整」。
fn write_text_file(p: &Path, s: &str) -> bool {
    if let Some(parent) = p.parent() {
        if !parent.exists() && std::fs::create_dir_all(parent).is_err() {
            return false;
        }
    }
    let tmp = p.with_extension("tmp");
    if std::fs::write(&tmp, s).is_err() {
        return false;
    }
    // rename 可能因目标被 daemon 打开而短暂失败，退避重试
    for attempt in 0..5 {
        if std::fs::rename(&tmp, p).is_ok() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(20 * (attempt + 1)));
    }
    false
}

pub fn user_dict_entries() -> Vec<UserDictEntry> {
    let mut out = Vec::new();
    let p = user_dict_path();
    let Some(content) = read_text_file(&p) else {
        return out;
    };
    for line in content.lines() {
        let t = line.trim_end_matches(['\r', '\n']);
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let cols: Vec<&str> = t.split('\t').collect();
        if cols.len() < 4 {
            continue;
        }
        out.push(UserDictEntry {
            mode: cols[0].into(),
            key: cols[1].into(),
            word: cols[2].into(),
            count: cols[3].into(),
            // 保第 5 列（拼音），缺失时为空串
            pinyin: cols.get(4).copied().unwrap_or("").into(),
        });
    }
    out
}

pub fn write_user_dict_entries(entries: &[UserDictEntry]) -> bool {
    let mut s = String::from(
        "# dadashurufa user dictionary v2 (TSV: mode\tkey\tword\tcount\t[pinyin] | A\t前字\t后字\t次数)\n",
    );
    for e in entries {
        if e.mode.is_empty() || e.key.is_empty() || e.word.is_empty() {
            continue;
        }
        // P 行恒带第 5 列（即使为空），与 daemon 的序列化形态保持一致；
        // 非 P 行不带，避免给 A/T/E 行凭空加一列。
        if e.mode == "P" {
            s.push_str(&format!("{}\t{}\t{}\t{}\t{}\n", e.mode, e.key, e.word, e.count, e.pinyin));
        } else {
            s.push_str(&format!("{}\t{}\t{}\t{}\n", e.mode, e.key, e.word, e.count));
        }
    }
    write_text_file(&user_dict_path(), &s)
}

/// 【v195】生僻字词库是否启用。
/// 与 daemon 侧 `src/bin/dada_engine.rs::reg_dword("LoadRareDict", 1)` 同源 ——
/// 默认 1（启用）。这里只读注册表原始值，不做文件存在性判断。
pub fn rare_dict_enabled() -> bool {
    reg_read_dword("LoadRareDict", 1) != 0
}

/// 【v195】写入生僻字词库开关。
/// ⚠️ daemon **只在启动时**读这个值，所以调用方改完必须重启引擎才会生效
/// （httpd 的 /api/dict/rare 会做这件事）。
pub fn set_rare_dict(on: bool) -> bool {
    reg_write_dword("LoadRareDict", if on { 1 } else { 0 })
}

// ============ 可选分类词库（EnabledDicts） ============

/// 启用列表（逗号分隔）；注册表为空=默认全选；"NONE"=全部禁用
pub fn enabled_dicts() -> String {
    let v = reg_read_str("EnabledDicts", "");
    if v.is_empty() {
        "idiom,place,name,net,poem,tech".to_string()
    } else {
        v
    }
}

pub fn apply_enabled_dicts(ids: &str) -> bool {
    reg_write_str("EnabledDicts", ids)
}

// ============ 自定义词库（CustomDicts） ============

pub fn custom_dicts() -> Vec<CustomDict> {
    let mut out = Vec::new();
    let s = reg_read_str("CustomDicts", "");
    for ent in s.split(';') {
        if ent.is_empty() {
            continue;
        }
        let p1 = ent.find('|');
        let p3 = ent.rfind('|');
        if let (Some(a), Some(b)) = (p1, p3) {
            if b > a {
                let id = &ent[..a];
                let name = &ent[a + 1..b];
                let enabled = &ent[b + 1..] == "1";
                if !id.is_empty() {
                    out.push(CustomDict {
                        id: id.into(),
                        name: name.into(),
                        enabled,
                    });
                }
            }
        }
    }
    out
}

pub fn apply_custom_dicts(dicts: &[CustomDict]) -> bool {
    let mut s = String::new();
    for cd in dicts {
        if !s.is_empty() {
            s.push(';');
        }
        let name = if cd.name.is_empty() { &cd.id } else { &cd.name };
        s.push_str(&format!("{}|{}|{}", cd.id, name, if cd.enabled { "1" } else { "0" }));
    }
    reg_write_str("CustomDicts", &s)
}

/// 读取 .dict.yaml 内容中的 name: 头（UTF-8 首 20 行）
fn read_dict_name_from_content(content: &str) -> String {
    for line in content.lines().take(20) {
        let t = line.trim_end_matches(['\r', '\n']);
        if let Some(rest) = t.strip_prefix("name:") {
            let v = rest.trim();
            if v.len() >= 2
                && ((v.starts_with('"') && v.ends_with('"'))
                    || (v.starts_with('\'') && v.ends_with('\'')))
            {
                return v[1..v.len() - 1].to_string();
            }
            return v.to_string();
        }
    }
    String::new()
}

/// 由文件名 stem 生成合法 id（小写字母数字下划线）
fn sanitize_id(stem: &str) -> String {
    let mut out = String::new();
    for c in stem.chars() {
        if c.is_ascii_lowercase() {
            out.push(c);
        } else if c.is_ascii_digit() {
            out.push(c);
        } else if c == '_' || c == '-' || c == '.' {
            out.push('_');
        } else if c.is_ascii_uppercase() {
            out.push(c.to_ascii_lowercase());
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        out = "dict".to_string();
    }
    out
}

/// 导入一份 .dict.yaml（内容来自前端上传）→ custom_<id>.dict.yaml 并注册为启用。
/// 返回 Ok(id)；Err(错误信息)。
pub fn add_custom_dict(name: &str, content: &str) -> Result<String, String> {
    let mut stem = name.to_string();
    if stem.len() >= 5 && stem[stem.len() - 5..] == *".dict" {
        stem = stem[..stem.len() - 5].to_string();
    }
    let id = sanitize_id(&stem);
    let mut list = custom_dicts();
    let mut final_id = id.clone();
    let mut n = 1u32;
    while list.iter().any(|cd| cd.id == final_id) {
        final_id = format!("{id}_{n}");
        n += 1;
    }
    // 目录可写探测
    let dir = dict_dir();
    if !dir.exists() && std::fs::create_dir_all(&dir).is_err() {
        return Err("词典目录不可写（请用管理员身份运行设置程序）".into());
    }
    let dst = dir.join(format!("custom_{final_id}.dict.yaml"));
    if let Err(e) = std::fs::write(&dst, content) {
        let _ = e;
        return Err("词典目录不可写（请用管理员身份运行设置程序）".into());
    }
    let mut cname = read_dict_name_from_content(content);
    if cname.is_empty() {
        cname = stem;
    }
    list.push(CustomDict {
        id: final_id.clone(),
        name: cname,
        enabled: true,
    });
    if !apply_custom_dicts(&list) {
        return Err("注册表写入失败".into());
    }
    Ok(final_id)
}

/// 删除自定义词库（文件 + 注册表）
pub fn remove_custom_dict(id: &str) -> bool {
    let list = custom_dicts();
    let mut keep = Vec::new();
    let mut removed = false;
    for cd in list {
        if cd.id == id {
            removed = true;
            let p = dict_dir().join(format!("custom_{id}.dict.yaml"));
            let _ = std::fs::remove_file(p);
        } else {
            keep.push(cd);
        }
    }
    if !removed {
        return false;
    }
    apply_custom_dicts(&keep)
}

// ============ 词条浏览（自研词库/可选/自定义 .dict.yaml） ============

/// 解析 .dict.yaml 内容 → 词条列表（跳过 YAML 头/注释/键）
fn parse_dict_yaml(content: &str) -> Vec<UserDictEntry> {
    let mut out = Vec::new();
    for line in content.lines() {
        let raw = line.trim_end_matches(['\r', '\n']);
        let t = raw.trim();
        if t.is_empty() || t == "---" || t == "..." || t.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = raw.split_whitespace().collect();
        if parts.len() < 2 {
            continue;
        }
        let word = parts[0];
        if word.is_empty() || word.ends_with(':') {
            continue; // 残留 yaml 键（如 name: xxx）
        }
        // 最后一段为数字 → 词频；其余为拼音
        let mut freq = "0".to_string();
        let mut py_end = parts.len();
        if let Ok(_) = parts[parts.len() - 1].parse::<u64>() {
            freq = parts[parts.len() - 1].to_string();
            py_end = parts.len() - 1;
        }
        let pinyin = parts[1..py_end].join(" ");
        out.push(UserDictEntry {
            mode: String::new(),
            key: pinyin.clone(),
            word: word.to_string(),
            count: freq,
            // 静态词库为只读浏览（不会写回），拼音直接透出即可
            pinyin,
        });
    }
    out
}

/// 浏览词条：browse_id 为空 → 自学习词库；否则 base/可选/自定义 .dict.yaml
pub fn browse_dict(browse_id: &str) -> DictBrowse {
    // 自学习
    if browse_id.is_empty() {
        return DictBrowse {
            entries: user_dict_entries(),
            readonly: false,
            path: user_dict_path().to_string_lossy().into_owned(),
            name: "自学习词条".into(),
        };
    }
    // 自研词库 base 与可选分类：只读；自定义：custom_<id>.dict.yaml
    let readonly = browse_id == "base" || DICT_OPT_IDS.contains(&browse_id);
    let fname = if readonly {
        format!("{browse_id}.dict.yaml")
    } else {
        format!("custom_{browse_id}.dict.yaml")
    };
    let path = dict_dir().join(&fname);
    let name = if browse_id == "base" {
        "自研词库".to_string()
    } else if let Some(i) = DICT_OPT_IDS.iter().position(|&x| x == browse_id) {
        DICT_OPT_NAMES[i].to_string()
    } else {
        custom_dicts()
            .iter()
            .find(|cd| cd.id == browse_id)
            .map(|cd| cd.name.clone())
            .unwrap_or_else(|| browse_id.to_string())
    };
    let entries = match read_text_file(&path) {
        Some(c) => parse_dict_yaml(&c),
        None => Vec::new(),
    };
    DictBrowse {
        entries,
        readonly,
        path: path.to_string_lossy().into_owned(),
        name,
    }
}

/// 自定义词库词条删除：按展示索引删除对应行并写回（保留 YAML 头/注释）
pub fn delete_custom_dict_entry(browse_id: &str, index: usize) -> Result<(), String> {
    let fname = format!("custom_{browse_id}.dict.yaml");
    let path = dict_dir().join(&fname);
    let Some(content) = read_text_file(&path) else {
        return Err("读取词库文件失败".into());
    };
    let lines: Vec<&str> = content.lines().collect();
    // 重新计算词条 → 文件行号
    let mut entry_line = Vec::new();
    for (li, line) in lines.iter().enumerate() {
        let t = line.trim_end_matches(['\r', '\n']).trim();
        if t.is_empty() || t == "---" || t == "..." || t.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 2 {
            continue;
        }
        if parts[0].is_empty() || parts[0].ends_with(':') {
            continue;
        }
        entry_line.push(li);
    }
    if index >= entry_line.len() {
        return Err("词条不存在".into());
    }
    let line_idx = entry_line[index];
    let mut new_lines: Vec<&str> = lines.to_vec();
    new_lines.remove(line_idx);
    let out = new_lines.join("\n");
    if !write_text_file(&path, &out) {
        return Err("写入词库文件失败，请检查文件权限".into());
    }
    Ok(())
}

// ============ 写入 ============

/// 应用外观（候选框 yaml + 镜像注册表）。返回是否成功。
pub fn apply_appearance(
    page_size: i32,
    color_scheme: &str,
    horizontal: bool,
    font_face: &str,
    font_point: i32,
) -> bool {
    {
        let mut root = load_yaml(&default_custom());
        let patch = patch_node(&mut root);
        set_nested(patch, "menu/page_size", Value::Number(Number::from(page_size)));
        if !save_yaml(&default_custom(), &root) {
            return false;
        }
    }
    {
        let mut root = load_yaml(&weasel_custom());
        let patch = patch_node(&mut root);
        set_nested(patch, "style/color_scheme", Value::String(color_scheme.into()));
        set_nested(patch, "style/color_scheme_dark", Value::String(color_scheme.into()));
        set_nested(patch, "style/horizontal", Value::Bool(horizontal));
        if font_face.is_empty() {
            remove_nested(patch, "style/font_face");
        } else {
            set_nested(patch, "style/font_face", Value::String(font_face.into()));
        }
        set_nested(patch, "style/font_point", Value::Number(Number::from(font_point)));
        if !save_yaml(&weasel_custom(), &root) {
            return false;
        }
    }
    sync_registry(page_size, color_scheme, horizontal, font_face, font_point)
}

pub fn apply_comments(show: bool, on_top: bool, position: Option<i32>) -> bool {
    {
        let mut root = load_yaml(&rime_custom());
        let patch = patch_node(&mut root);
        set_nested(patch, "translator/always_show_comments", Value::Bool(show));
        set_nested(
            patch,
            "translator/spelling_hints",
            Value::Number(Number::from(if show { 8 } else { 0 })),
        );
        if !save_yaml(&rime_custom(), &root) {
            return false;
        }
    }
    // 注音位置（0=下 1=上 2=右 3=左；向下兼容旧 CommentOnTop 布尔）
    let pos = position
        .unwrap_or(if on_top { 1 } else { 0 })
        .clamp(0, 3);
    {
        let mut root = load_yaml(&weasel_custom());
        let patch = patch_node(&mut root);
        set_nested(patch, "style/comment_on_top", Value::Bool(pos == 1));
        set_nested(patch, "style/comment_position", Value::Number(Number::from(pos)));
        if !save_yaml(&weasel_custom(), &root) {
            return false;
        }
    }
    // 候选窗 UI（DadaWithWeasel）读注册表决定注释位置，必须同步
    reg_write_dword("ShowComments", if show { 1 } else { 0 })
        & reg_write_dword("CommentOnTop", if pos == 1 { 1 } else { 0 })
        & reg_write_dword("CommentPosition", pos as u32)
}

pub fn dict_counts() -> Vec<i32> {
    let mut out = Vec::new();
    // 自学习词库
    out.push(count_dict_lines(&user_dict_path()));
    // 核心词库：优先 core.dict（dictgen），回退 base.dict.yaml
    let core = {
        let a = dict_dir().join("core.dict");
        if a.exists() {
            a
        } else {
            dict_dir().join("base.dict.yaml")
        }
    };
    out.push(count_dict_lines(&core));
    // 【v195】生僻字词库（core_rare.dict）—— 与 core.dict 配对存在（dictgen 分层产出）。
    // 索引位置固定为 2，前端 buildItems/itemIndexOf 必须与之一致。
    out.push(count_dict_lines(&dict_dir().join("core_rare.dict")));
    // 可选分类词库：*.dict 优先
    for id in DICT_OPT_IDS {
        let p1 = dict_dir().join(format!("{id}.dict"));
        let p2 = dict_dir().join(format!("{id}.dict.yaml"));
        let p = if p1.exists() { p1 } else { p2 };
        out.push(count_dict_lines(&p));
    }
    // 自定义词库
    for cd in custom_dicts() {
        out.push(count_dict_lines(
            &dict_dir().join(format!("custom_{}.dict.yaml", cd.id)),
        ));
    }
    out
}

/// 统计词库文件中实际词条行数（跳过空行/注释/YAML 头尾）
fn count_dict_lines(p: &Path) -> i32 {
    let Some(content) = read_text_file(p) else {
        return 0;
    };
    let mut n = 0i32;
    for line in content.lines() {
        let t = line.trim();
        if t.is_empty() || t == "---" || t == "..." || t.starts_with('#') {
            continue;
        }
        // 数据行：词 + 编码至少两列
        if t.split_whitespace().count() >= 2 {
            n += 1;
        }
    }
    n
}

/// 镜像注册表（DadaWithWeasel 后端读取，改完即生效）
pub fn sync_registry(
    page_size: i32,
    color_scheme: &str,
    horizontal: bool,
    font_face: &str,
    font_point: i32,
) -> bool {
    let ok = reg_write_dword("PageSize", page_size as u32)
        & reg_write_dword("CandidateLayout", if horizontal { 1 } else { 0 })
        & reg_write_dword("FontPoint", font_point as u32)
        & reg_write_str("FontFace", font_face)
        & reg_write_str("ColorScheme", color_scheme)
        & reg_write_str("ColorData", &resolve_color_data(color_scheme));
    ok
}

/// 应用外观增强：回车行为 / 模糊拼音 / 繁体输出 / 快捷翻译 / 候选窗自定义
pub fn apply_extra(
    enter_selects: bool,
    association: bool,
    fuzzy_bits: u32,
    trad_mode: bool,
    quick_translate: bool,
    english_candidate: bool,
    pinyin_in_candidate: bool,
    cn_en_space: bool,
    bg: &str,
    corner: &str,
    corner_pos: i32,
    sound_on: bool,
    wav: &str,
    keyviz_on: bool,
    auto_switch: bool,
    day_sch: &str,
    night_sch: &str,
    lat: &str,
    lng: &str,
    game_on: bool,
    game_list: &str,
    sensitive_protect: bool,
) -> bool {
    let pos = if corner_pos < 0 || corner_pos > 3 { 0 } else { corner_pos };
    let ok = reg_write_dword("EnterSelectsCandidate", if enter_selects { 1 } else { 0 })
        & reg_write_dword("Association", if association { 1 } else { 0 })
        & reg_write_dword("FuzzyConfig", fuzzy_bits)
        & reg_write_dword("TradMode", if trad_mode { 1 } else { 0 })
        & reg_write_dword("QuickTranslate", if quick_translate { 1 } else { 0 })
        & reg_write_dword("EnglishCandidate", if english_candidate { 1 } else { 0 })
        & reg_write_dword("PinyinInCandidate", if pinyin_in_candidate { 1 } else { 0 })
        & reg_write_dword("CnEnSpace", if cn_en_space { 1 } else { 0 })
        & reg_write_str("CustomBackground", bg)
        & reg_write_str("CornerImage", corner)
        & reg_write_dword("CornerPosition", pos as u32)
        & reg_write_dword("SoundEnabled", if sound_on { 1 } else { 0 })
        & reg_write_str("SoundWav", wav)
        & reg_write_dword("ThemeAutoSwitch", if auto_switch { 1 } else { 0 })
        & reg_write_str("DayScheme", day_sch)
        & reg_write_str("NightScheme", night_sch)
        & reg_write_str("LocationLat", lat)
        & reg_write_str("LocationLng", lng)
        & reg_write_dword("GameMode", if game_on { 1 } else { 0 })
        & reg_write_str("GameProcessList", game_list)
        & reg_write_dword("SensitiveInputProtect", if sensitive_protect { 1 } else { 0 });
    let _ = apply_keyviz(keyviz_on);
    let _ = sync_day_night_color_data();
    ok
}

/// 把「日间/夜间配色方案」解析成输入法能直接用的两串 ColorData 写回注册表。
///
/// 【为何必须解析后落盘】`dada_tsf` 不解析 weasel.yaml，只认 `ColorData*` 字符串；
/// 以前这里只写 DayScheme/NightScheme 两个方案 id，开「日出日落自动切换」时输入法
/// 挑不出颜色，只能退回内置深浅色 —— 用户改了「夜间配色」毫无反应（v204 修）。
pub fn sync_day_night_color_data() -> bool {
    let day = reg_read_str("DayScheme", "dada_wechat");
    let night = reg_read_str("NightScheme", "dada_dark");
    let (a, b) = (resolve_color_data(&day), resolve_color_data(&night));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    reg_write_str("ColorDataDay", &a) & reg_write_str("ColorDataNight", &b)
}

pub fn apply_theme_auto_switch(on: bool) -> bool {
    let ok = reg_write_dword("ThemeAutoSwitch", if on { 1 } else { 0 });
    let _ = sync_day_night_color_data();
    ok
}

pub fn apply_theme_mode(mode: i32) -> bool {
    let m = if mode < 0 || mode > 2 { 2 } else { mode };
    reg_write_dword("ThemeMode", m as u32)
}

pub fn apply_shortcuts(
    cn_en: bool,
    full_half: bool,
    punct: bool,
    page: bool,
    remember_window_mode: bool,
    backspace_undo_commit: bool,
) -> bool {
    let ok = reg_write_dword("ShortcutCnEn", if cn_en { 1 } else { 0 })
        & reg_write_dword("ShortcutFullHalf", if full_half { 1 } else { 0 })
        & reg_write_dword("ShortcutPunct", if punct { 1 } else { 0 })
        & reg_write_dword("ShortcutPage", if page { 1 } else { 0 })
        & reg_write_dword(
            "RememberWindowMode",
            if remember_window_mode { 1 } else { 0 },
        )
        & reg_write_dword(
            "BackspaceUndoCommit",
            if backspace_undo_commit { 1 } else { 0 },
        );
    ok
}

pub fn apply_clipboard(enabled: bool, port: i32, receive_dir: &str) -> bool {
    let p = if port < 1024 || port > 65535 { 15987 } else { port };
    let ok = reg_write_dword("ClipboardSyncEnabled", if enabled { 1 } else { 0 })
        & reg_write_dword("ClipboardSyncPort", p as u32);
    let dir = receive_dir.trim();
    let ok_dir = if dir.is_empty() {
        // 空=使用默认目录，删除注册表项恢复默认
        match reg_open() {
            Some(key) => key.delete_value("ClipboardReceiveDir").is_ok(),
            None => false,
        }
    } else {
        reg_write_str("ClipboardReceiveDir", dir)
    };
    ok & ok_dir
}

// ============ 部署 / 重启后端 ============

/// 触发重新部署（WeaselDeployer.exe，存在才调用）。返回是否存在部署程序。
pub fn deploy() -> bool {
    let dep = exe_dir().join("WeaselDeployer.exe");
    if !dep.exists() {
        return false;
    }
    run_detached(&dep, &[])
}

// ============ 【v195】解码引擎生命周期（设置页改词库的前置条件） ============

/// 终止自研解码引擎 `dada_engine.exe`，并等待它真正退出。
///
/// **为什么设置页必须自己停引擎**（这是一个真实 bug 的修复）：
///   `dada_engine` 在内存里持有 `user_dict`，并在两处把内存态**覆盖写回文件**：
///     ① `Reset`（输入框失焦）       —— `src/bin/dada_engine.rs`
///     ② 新连接且空闲 > 5s           —— `src/bin/dada_engine.rs`
///   而 `restart_server()` 重启的是 `WeaselServer.exe`（C++ 前端），**完全不碰 daemon**。
///   于是设置页写完「删除词条 / 清空词库」之后，用户只要切走一次输入框（触发 Reset），
///   daemon 就把内存里的**旧词库**写回文件 ——
///   表现为「在设置页删了词条，打字时又回来了」「清空后词条全部复活」。
///
/// 因此正确顺序恒为：**停 daemon → 改文件 → 起 daemon**（后者启动时加载新词库）。
/// 返回是否确实终止了至少一个进程。
pub fn stop_engine() -> bool {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, WaitForSingleObject};
    let mut killed = false;
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap != INVALID_HANDLE_VALUE {
            let mut pe = windows_sys::Win32::System::Diagnostics::ToolHelp::PROCESSENTRY32W {
                dwSize: std::mem::size_of::<windows_sys::Win32::System::Diagnostics::ToolHelp::PROCESSENTRY32W>() as u32,
                ..std::mem::zeroed()
            };
            let mut first = true;
            loop {
                let ok = if first {
                    Process32FirstW(snap, &mut pe)
                } else {
                    Process32NextW(snap, &mut pe)
                };
                first = false;
                if ok == 0 {
                    break;
                }
                let end = pe
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(pe.szExeFile.len());
                let name = String::from_utf16_lossy(&pe.szExeFile[..end]);
                if name.eq_ignore_ascii_case("dada_engine.exe") {
                    // PROCESS_TERMINATE(0x0001) | SYNCHRONIZE(0x00100000)
                    let h = OpenProcess(0x0010_0001u32, 0, pe.th32ProcessID);
                    if !h.is_null() {
                        if TerminateProcess(h, 0) != 0 {
                            // 必须等它真的退出：否则改文件时它可能还在 flush，
                            // 或者立刻被 TSF 探活拉起，两边抢写同一个文件。
                            WaitForSingleObject(h, 3000);
                            killed = true;
                        }
                        windows_sys::Win32::Foundation::CloseHandle(h);
                    }
                }
            }
            windows_sys::Win32::Foundation::CloseHandle(snap);
        }
    }
    killed
}

/// 重新拉起自研解码引擎（启动时加载最新词库）。
/// exe 不存在时返回 false —— 此时靠 TSF 在下次按键时自动拉起（`dada-tsf/src/tsf.rs`）。
pub fn start_engine() -> bool {
    let exe = exe_dir().join("dada_engine.exe");
    if !exe.exists() {
        return false;
    }
    run_detached(&exe, &[])
}

/// 【v195】按**内容**删除一条自学习词条（而不是按索引）。
///
/// 为什么不能用索引：
///   · 前端的浏览列表是「打开该词库那一刻」读到的**文件快照**；daemon 随时可能
///     flush 进新学条目 → 索引错位 → 删掉的是**别的词**。
///   · 更要命的是「读快照 → 改一条 → 整表写回」会把快照之后 daemon 新学的条目
///     **全部抹掉**（这是一条真实的数据损失路径）。
///
/// 这里改为：重新读**当前文件** → 定位第一处 `(mode, key, word)` 完全匹配 → 只删这一条 → 写回。
/// 并发新增的条目一条不动。找不到匹配时**不写文件**（宁可不删，也不把整表写坏）。
pub fn delete_user_dict_entry(mode: &str, key: &str, word: &str) -> bool {
    let mut entries = user_dict_entries();
    let Some(pos) = entries
        .iter()
        .position(|e| e.mode == mode && e.key == key && e.word == word)
    else {
        return false;
    };
    entries.remove(pos);
    write_user_dict_entries(&entries)
}

// ---- 直接命令在跑的 dada_engine 改自学习词库 ----------------------------------
//
// 【为何要这一组】原先「删除词条 / 清空词库」是 `stop_engine()` → 改文件 →
// `start_engine()`，因为引擎内存里持有一份 user_dict，下次 flush 会把内存态
// **整个写回**（删了等于没删）。但实机 `dada_engine.exe` 由 `DadaIME_GuardSvc`
// （`StartName=LocalSystem`）看着拉起，`TerminateProcess`/`taskkill` 全都拒绝
// 访问 ⇒ 那条路在真实安装上根本不成立。引擎是**全机唯一一份内存词库**
// （单会话模型：`create_session()` 恒返回 0），所以让引擎自己删才是可靠口径。
//
// 帧格式与 `src/tsf_proto.rs` 一致（magic "DADA" + 版本 + 长度 + JSON）。
// 这里不依赖 ime-core（本 crate 是独立 workspace，只吃这条本地协议）。
// 【v385】原固定 TCP 127.0.0.1:5557 已废弃：IPC 改为按登录会话命名的命名管道
// （`\\.\pipe\dada_ime_engine_s<sid>`，与 ime-core::pipe_io 同一命名规则）。
const ENGINE_MAGIC: u32 = 0x4441_4441;
const ENGINE_PROTO_VER: u32 = 1;

/// 本登录会话的引擎管道名。
fn engine_pipe_name() -> String {
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    let mut sid: u32 = 0;
    unsafe {
        let _ = ProcessIdToSessionId(std::process::id(), &mut sid);
    }
    format!(r"\\.\pipe\dada_ime_engine_s{}", sid)
}

/// 极简命名管道客户端：只给 engine_request 用（写一帧、读一帧、关掉）。
struct PipeClient(windows_sys::Win32::Foundation::HANDLE);

unsafe impl Send for PipeClient {}

impl Drop for PipeClient {
    fn drop(&mut self) {
        unsafe {
            let _ = windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

impl PipeClient {
    fn connect(name: &str, timeout: std::time::Duration) -> Option<PipeClient> {
        use windows_sys::Win32::Foundation::{
            GetLastError, ERROR_PIPE_BUSY, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE,
        };
        use windows_sys::Win32::Storage::FileSystem::{
            CreateFileW, FILE_ATTRIBUTE_NORMAL, OPEN_EXISTING,
        };
        use windows_sys::Win32::System::Pipes::WaitNamedPipeW;
        let w: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let h = unsafe {
                CreateFileW(
                    w.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    std::ptr::null_mut(),
                )
            };
            if !h.is_null() && h != INVALID_HANDLE_VALUE {
                return Some(PipeClient(h));
            }
            let err = unsafe { GetLastError() };
            if err == ERROR_PIPE_BUSY {
                let remain = deadline.saturating_duration_since(std::time::Instant::now());
                if remain.is_zero() {
                    return None;
                }
                unsafe {
                    let _ = WaitNamedPipeW(w.as_ptr(), remain.as_millis().clamp(1, 20) as u32);
                }
                continue;
            }
            return None;
        }
    }

    fn write_all(&mut self, data: &[u8]) -> Option<()> {
        use windows_sys::Win32::Storage::FileSystem::WriteFile;
        let mut off = 0usize;
        while off < data.len() {
            let mut w: u32 = 0;
            let ok = unsafe {
                WriteFile(
                    self.0,
                    data[off..].as_ptr(),
                    (data.len() - off) as u32,
                    &mut w,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 || w == 0 {
                return None;
            }
            off += w as usize;
        }
        Some(())
    }

    fn read_exact(&mut self, buf: &mut [u8], timeout: std::time::Duration) -> Option<()> {
        use windows_sys::Win32::Storage::FileSystem::ReadFile;
        use windows_sys::Win32::System::Pipes::PeekNamedPipe;
        let deadline = std::time::Instant::now() + timeout;
        let mut off = 0usize;
        while off < buf.len() {
            let mut avail: u32 = 0;
            let ok = unsafe {
                PeekNamedPipe(
                    self.0,
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null_mut(),
                    &mut avail,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                return None;
            }
            if avail == 0 {
                if std::time::Instant::now() >= deadline {
                    return None;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
                continue;
            }
            let want = (avail as usize).min(buf.len() - off) as u32;
            let mut got: u32 = 0;
            let ok2 = unsafe {
                ReadFile(
                    self.0,
                    buf[off..].as_mut_ptr(),
                    want,
                    &mut got,
                    std::ptr::null_mut(),
                )
            };
            if ok2 == 0 || got == 0 {
                return None;
            }
            off += got as usize;
        }
        Some(())
    }
}

/// 词库文件里的 mode 字母 → 引擎内部 mode 编号（见 `src/decoder/user_dict.rs::remove`）
fn user_dict_mode_id(letter: &str) -> Option<u8> {
    Some(match letter {
        "P" => 0, // 全拼/双拼（拼音串）
        "T" => 1, // 九键
        "A" => 2, // 字间关联
        "E" => 3, // 英文
        _ => return None,
    })
}

/// 发一帧请求给引擎，取响应里的 `ok`。
/// 返回 `None` = 连不上/协议不合 —— 调用方据此回退到"直接改文件"。
fn engine_request(body: &serde_json::Value) -> Option<bool> {
    use std::time::Duration;

    let json = serde_json::to_vec(body).ok()?;
    // 【v385】按会话命名管道替代固定 TCP 5557
    let mut s = PipeClient::connect(&engine_pipe_name(), Duration::from_millis(300))?;
    let mut frame = Vec::with_capacity(12 + json.len());
    frame.extend_from_slice(&ENGINE_MAGIC.to_le_bytes());
    frame.extend_from_slice(&ENGINE_PROTO_VER.to_le_bytes());
    frame.extend_from_slice(&(json.len() as u32).to_le_bytes());
    frame.extend_from_slice(&json);
    s.write_all(&frame)?;

    // 删除会让引擎重建工作词典（约 0.7s，见 session.rs 的 remove_user_dict_entry）
    let mut head = [0u8; 12];
    s.read_exact(&mut head, Duration::from_secs(15))?;
    if u32::from_le_bytes(head[0..4].try_into().ok()?) != ENGINE_MAGIC {
        return None;
    }
    let len = u32::from_le_bytes(head[8..12].try_into().ok()?) as usize;
    if len == 0 || len > (1 << 20) {
        return None;
    }
    let mut buf = vec![0u8; len];
    s.read_exact(&mut buf, Duration::from_secs(15))?;
    serde_json::from_slice::<serde_json::Value>(&buf)
        .ok()
        .and_then(|v| v.get("ok").and_then(|b| b.as_bool()))
}

/// 让引擎删一条自学习词条（内存 + 落盘一次完成）。`None` = 引擎没在跑。
pub fn engine_delete_user_dict_entry(mode: &str, key: &str, word: &str) -> Option<bool> {
    let m = user_dict_mode_id(mode)?;
    engine_request(&serde_json::json!({
        "DeleteUserEntry": { "mode": m, "key": key, "word": word }
    }))
}

/// 让引擎清空整个自学习词库。`None` = 引擎没在跑。
pub fn engine_clear_user_dict() -> Option<bool> {
    engine_request(&serde_json::json!({ "ClearUserDict": {} }))
}

/// 让引擎合并自学习词库里的重复/长句前缀链词条（内存 + 落盘一次完成）。
/// `None` = 引擎没在跑（合并需要引擎里的词典做拼音/读音校验，不能只改文件）。
pub fn engine_compact_user_dict() -> Option<bool> {
    engine_request(&serde_json::json!({ "CompactUserDict": {} }))
}

/// 【v400】让运行中的引擎立即切到指定方案（0 全拼 / 1 双拼 / 2 五笔86）。
/// 设置页改完注册表后调用：不必等下一次 ReloadConfig / 重启引擎就能生效。
pub fn engine_set_schema(schema: u8) -> Option<bool> {
    engine_request(&serde_json::json!({ "SetSchema": { "sid": 0, "schema": schema } }))
}

/// 结束并重启同目录 WeaselServer.exe（Toolhelp32 枚举，禁用外部命令）。
/// 返回是否成功拉起。
pub fn restart_server() -> bool {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess};
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap != INVALID_HANDLE_VALUE {
            let mut pe = windows_sys::Win32::System::Diagnostics::ToolHelp::PROCESSENTRY32W {
                dwSize: std::mem::size_of::<windows_sys::Win32::System::Diagnostics::ToolHelp::PROCESSENTRY32W>() as u32,
                ..std::mem::zeroed()
            };
            let mut first = true;
            loop {
                let ok = if first {
                    Process32FirstW(snap, &mut pe)
                } else {
                    Process32NextW(snap, &mut pe)
                };
                first = false;
                if ok == 0 {
                    break;
                }
                // szExeFile 是 [u16; 260]
                let name_trim = |bytes: &[u16]| -> String {
                    let end = bytes.iter().position(|&c| c == 0).unwrap_or(bytes.len());
                    String::from_utf16_lossy(&bytes[..end])
                };
                let name = name_trim(&pe.szExeFile);
                if name.eq_ignore_ascii_case("WeaselServer.exe") {
                    let h = OpenProcess(windows_sys::Win32::System::Threading::PROCESS_TERMINATE, 0, pe.th32ProcessID);
                    if !h.is_null() {
                        let _ = TerminateProcess(h, 0);
                        windows_sys::Win32::Foundation::CloseHandle(h);
                    }
                }
            }
            windows_sys::Win32::Foundation::CloseHandle(snap);
        }
    }
    let exe = exe_dir().join("WeaselServer.exe");
    if !exe.exists() {
        return false;
    }
    run_detached(&exe, &[])
}

/// 以 CREATE_NO_WINDOW 方式异步拉起进程（无终端窗口闪现）
fn run_detached(exe: &Path, args: &[&str]) -> bool {
    use windows_sys::Win32::System::Threading::{
        CreateProcessW, PROCESS_INFORMATION, STARTUPINFOW, CREATE_NO_WINDOW,
    };
    use std::os::windows::ffi::OsStrExt;
    let mut cmd: Vec<u16> = exe.as_os_str().encode_wide().collect();
    for a in args {
        cmd.push(' ' as u16);
        cmd.extend(a.encode_utf16());
    }
    cmd.push(0);
    let mut si: STARTUPINFOW = unsafe { std::mem::zeroed() };
    si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
    let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    unsafe {
        let r = CreateProcessW(
            std::ptr::null(),
            cmd.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            CREATE_NO_WINDOW,
            std::ptr::null(),
            std::ptr::null(),
            &si,
            &mut pi,
        );
        if r == 0 {
            return false;
        }
        windows_sys::Win32::Foundation::CloseHandle(pi.hThread);
        windows_sys::Win32::Foundation::CloseHandle(pi.hProcess);
    }
    true
}

// ============ ime-core 本地 HTTP 调用（配对） ============

/// 调用 ime-core 的本地 HTTP 接口（127.0.0.1:port），返回响应体文本（失败返回空串）。
///
/// 新架构里这套接口由 `dada_sync.exe` 提供。如果它没在运行（开机自启失败、
/// 用户手动结束后台进程、旧安装没带守护进程），设置页的保险箱/配对会一直
/// 报“无法连接 ime-core”。这里在连接失败时尝试拉起同目录的 `dada_sync.exe`，
/// 等它绑定端口后再重试一次。
pub fn core_http(port: u16, method: &str, path: &str, body: &str) -> String {
    core_http_with_timeout(port, method, path, body, 1500, 3000)
}

/// Long-running local call: DAA may keep the request open while the user reads
/// and approves it in the desktop window.
pub fn core_http_long(port: u16, method: &str, path: &str, body: &str) -> String {
    core_http_with_timeout(port, method, path, body, 3000, 200_000)
}

fn core_http_with_timeout(
    port: u16,
    method: &str,
    path: &str,
    body: &str,
    connect_ms: u64,
    read_ms: u64,
) -> String {
    core_http_with_recovery(port, method, path, body, connect_ms, read_ms, || {
        if !ensure_core_running() {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(900));
        true
    })
}

fn core_http_with_recovery(
    port: u16, method: &str, path: &str, body: &str,
    connect_ms: u64, read_ms: u64, recover: impl FnOnce() -> bool,
) -> String {
    use std::net::{SocketAddr, TcpStream};
    use std::time::Duration;

    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let stream = connect_with_recovery(
        || TcpStream::connect_timeout(&addr, Duration::from_millis(connect_ms)),
        recover,
    );
    // Only connection establishment is retried; a POST may have taken effect
    // even if the peer closes the socket without sending a response.
    match stream {
        Ok(stream) => core_http_exchange(stream, port, method, path, body, read_ms),
        Err(_) => String::new(),
    }
}

fn connect_with_recovery<T>(
    mut connect: impl FnMut() -> std::io::Result<T>,
    recover: impl FnOnce() -> bool,
) -> std::io::Result<T> {
    match connect() {
        Err(_) if recover() => connect(),
        result => result,
    }
}

fn claim_spawn_slot(last: &std::sync::Mutex<Option<std::time::Instant>>) -> bool {
    let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
    let now = std::time::Instant::now();
    if last.is_some_and(|prev| now.duration_since(prev) < std::time::Duration::from_secs(5)) {
        return false;
    }
    *last = Some(now);
    true
}

/// 拉起同目录的 dada_sync.exe；5 秒内只尝试一次，避免设置页轮询时反复弹进程。
fn ensure_core_running() -> bool {
    use std::{sync::Mutex, time::Instant};

    static LAST_SPAWN: Mutex<Option<Instant>> = Mutex::new(None);
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let Some(dir) = exe.parent() else {
        return false;
    };
    let daemon = dir.join("dada_sync.exe");
    if !daemon.is_file() {
        return false;
    }
    if !claim_spawn_slot(&LAST_SPAWN) {
        return false;
    }

    let mut cmd = std::process::Command::new(&daemon);
    cmd.current_dir(dir);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.spawn().is_ok()
}

fn core_http_exchange(
    mut stream: std::net::TcpStream,
    port: u16,
    method: &str,
    path: &str,
    body: &str,
    read_ms: u64,
) -> String {
    use std::io::{Read, Write};
    use std::time::Duration;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(read_ms)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(read_ms)));
    let body_bytes = body.as_bytes();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body_bytes.len(),
        body
    );
    if stream.write_all(req.as_bytes()).is_err() {
        return String::new();
    }
    let _ = stream.flush();
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    let s = String::from_utf8_lossy(&buf).into_owned();
    match s.find("\r\n\r\n") {
        Some(idx) => s[idx + 4..].to_string(),
        None => s,
    }
}

#[cfg(test)]
mod core_transport_tests {
    use super::{claim_spawn_slot, connect_with_recovery, core_http_with_recovery};
    use std::io::{ErrorKind, Read, Write};
    use std::net::TcpListener;
    use std::sync::{Barrier, Mutex};
    use std::time::{Duration, Instant};

    #[test]
    fn empty_post_reply_needs_no_recovery() {
        for reply in [b"HTTP/1.1 204 No Content\r\n\r\n".as_slice(), b""] {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let addr = listener.local_addr().unwrap();
            std::thread::scope(|scope| {
                scope.spawn(move || {
                    let (mut peer, _) = listener.accept().unwrap();
                    peer.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                    let mut request = Vec::new();
                    while !request.ends_with(b"\r\n\r\n{}") {
                        let mut byte = [0];
                        peer.read_exact(&mut byte).unwrap();
                        request.push(byte[0]);
                    }
                    assert!(request.starts_with(b"POST /test HTTP/1.1\r\n"));
                    peer.write_all(reply).unwrap();
                });
                let body = core_http_with_recovery(addr.port(), "POST", "/test", "{}", 2000, 2000,
                    || panic!("a connected POST must never trigger recovery"));
                assert!(body.is_empty());
            });
        }
    }

    #[test]
    fn failed_connect_retries_only_once_if_recovered() {
        for recover in [false, true] {
            let mut attempts = 0;
            let result = connect_with_recovery(|| {
                attempts += 1;
                Err::<(), _>(ErrorKind::ConnectionRefused.into())
            }, || recover);
            assert!(result.is_err());
            assert_eq!(attempts, if recover { 2 } else { 1 });
        }
    }

    #[test]
    fn simultaneous_callers_share_one_spawn_slot() {
        let last = Mutex::new(None);
        let start = Barrier::new(8);
        let winners = std::thread::scope(|scope| {
            let threads: Vec<_> = (0..8).map(|_| scope.spawn(|| {
                start.wait();
                claim_spawn_slot(&last)
            })).collect();
            threads.into_iter().map(|t| t.join().unwrap() as usize).sum::<usize>()
        });
        assert_eq!(winners, 1);
        *last.lock().unwrap() = Some(Instant::now() - Duration::from_secs(5));
        assert!(claim_spawn_slot(&last));
    }
}

// ============ 状态组装 ============

/// 组装完整状态
pub fn state() -> AppState {
    AppState {
        page_size: page_size(),
        color_scheme: color_scheme_resolved(),
        color_schemes: color_schemes(),
        color_scheme_names: color_scheme_names(),
        horizontal: horizontal(),
        font_face: font_face(),
        font_point: font_point(),
        enter_selects: enter_selects(),
        association: association(),
        fuzzy_bits: fuzzy_bits(),
        fuzzy_names: FUZZY_NAMES.iter().map(|s| s.to_string()).collect(),
        show_comments: show_comments(),
        comment_on_top: comment_on_top(),
        comment_position: comment_position(),
        theme_mode: theme_mode(),
        theme_auto_switch: theme_auto_switch(),
        day_scheme: day_scheme(),
        night_scheme: night_scheme(),
        location_lat: location_lat(),
        location_lng: location_lng(),
        trad_mode: trad_mode(),
        quick_translate: quick_translate(),
        english_candidate: english_candidate(),
        pinyin_in_candidate: pinyin_in_candidate(),
        cn_en_space: cn_en_space(),
        translate_src_lang: translate_src_lang(),
        translate_tgt_lang: translate_tgt_lang(),
        input_lang: input_lang(),
        custom_background: custom_background(),
        corner_image: corner_image(),
        corner_position: corner_position(),
        sound_enabled: sound_enabled(),
        sound_wav: sound_wav(),
        game_mode: game_mode(),
        game_process_list: game_process_list(),
        sensitive_input_protect: sensitive_input_protect(),
        keyviz_enabled: keyviz_enabled(),
        keyviz_position: keyviz_position(),
        keyviz_duration_ms: keyviz_duration_ms(),
        keyviz_opacity: keyviz_opacity(),
        keyviz_font_size: keyviz_font_size(),
        keyviz_bg: keyviz_bg(),
        keyviz_text: keyviz_text(),
        keyviz_mouse_track: keyviz_mouse_track(),
        keyviz_anim: keyviz_anim(),
        keyviz_filter: keyviz_filter(),
        keyviz_filter_mode: keyviz_filter_mode(),
        keyviz_keycap: keyviz_keycap(),
        keyviz_mouse_follow: keyviz_mouse_follow(),
        keyviz_indicator_size: keyviz_indicator_size(),
        candidate_follow: candidate_follow(),
        bg_style: bg_style(),
        glass_alpha: glass_alpha(),
        double_pinyin_scheme: double_pinyin_scheme(),
        schema: schema_mode(),
        phrases: custom_phrases(),
        shortcut_cn_en: shortcut_cn_en(),
        shortcut_full_half: shortcut_full_half(),
        shortcut_punct: shortcut_punct(),
        shortcut_page: shortcut_page(),
        remember_window_mode: remember_window_mode(),
        backspace_undo_commit: backspace_undo_commit(),
        clipboard_enabled: clipboard_enabled(),
        clipboard_port: clipboard_port(),
        clipboard_receive_dir: clipboard_receive_dir(),
        // 【性能】自学习词条动辄数万条（3MB+ JSON），设置页列表只显示词条数，
        // 浏览词条走 /api/dict/browse 单独按需加载。这里不再把整份词条塞进首屏 state，
        // 避免每次打开设置都要序列化/传输/解析几 MB 数据。
        user_dict: Vec::new(),
        user_dict_path: user_dict_path().to_string_lossy().into_owned(),
        enabled_dicts: enabled_dicts(),
        dict_opt_ids: DICT_OPT_IDS.iter().map(|s| s.to_string()).collect(),
        dict_opt_names: DICT_OPT_NAMES.iter().map(|s| s.to_string()).collect(),
        custom_dicts: custom_dicts(),
        dict_dir: dict_dir().to_string_lossy().into_owned(),
        dict_counts: dict_counts(),
        rare_dict_enabled: rare_dict_enabled(),
        dict_prompt_template: DICT_PROMPT_TEMPLATE.to_string(),
        data_dir: data_dir().to_string_lossy().into_owned(),
    }
}

/// 【v397】枚举本机已安装的全部字体族（GDI）。去掉 '@' 开头的竖排别名并去重。
/// 设置页「候选窗字体」下拉不再用写死的 10 个字体，而是展示系统实际装了的字体。
pub fn installed_fonts() -> Vec<String> {
    use std::collections::BTreeSet;
    use windows_sys::Win32::Graphics::Gdi::{
        EnumFontFamiliesExW, GetDC, ReleaseDC, DEFAULT_CHARSET, LOGFONTW, TEXTMETRICW,
    };
    unsafe extern "system" fn collect(
        lf: *const LOGFONTW,
        _tm: *const TEXTMETRICW,
        _ft: u32,
        lparam: isize,
    ) -> i32 {
        if lf.is_null() || lparam == 0 {
            return 1;
        }
        let logfont = unsafe { &*lf };
        let len = logfont
            .lfFaceName
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(logfont.lfFaceName.len());
        let name = String::from_utf16_lossy(&logfont.lfFaceName[..len])
            .trim()
            .to_string();
        if !name.is_empty() && !name.starts_with('@') {
            let set = unsafe { &mut *(lparam as *mut BTreeSet<String>) };
            set.insert(name);
        }
        1
    }
    let mut set: BTreeSet<String> = BTreeSet::new();
    unsafe {
        let hdc = GetDC(std::ptr::null_mut());
        if hdc.is_null() {
            return Vec::new();
        }
        let mut lf: LOGFONTW = std::mem::zeroed();
        lf.lfCharSet = DEFAULT_CHARSET;
        let _ = EnumFontFamiliesExW(
            hdc,
            &lf,
            Some(collect),
            &mut set as *mut _ as isize,
            0,
        );
        ReleaseDC(std::ptr::null_mut(), hdc);
    }
    let mut out: Vec<String> = set.into_iter().collect();
    out.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));
    out
}
