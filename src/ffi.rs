//! RIME C API FFI 绑定
//! 手动绑定自 rime_api.h
//! 使用 c_char 替代 i8 以支持跨平台（Windows: i8, Android/Linux: u8）

#![allow(non_camel_case_types)]
#![allow(non_snake_case)]
#![allow(non_upper_case_globals)]
#![allow(dead_code)]

use std::ffi::{c_char, c_void};

pub type RimeSessionId = i64;
pub type Bool = i32;
pub type size_t = usize;

pub const True: Bool = 1;
pub const False: Bool = 0;

/// RIME Traits - 初始化配置
#[repr(C)]
#[derive(Debug, Default, Clone)]
pub struct RimeTraits {
    pub data_size: i32,
    pub shared_data_dir: *const c_char,
    pub user_data_dir: *const c_char,
    pub distribution_name: *const c_char,
    pub distribution_code_name: *const c_char,
    pub distribution_version: *const c_char,
    pub app_name: *const c_char,
    pub modules: *const *const c_char,
    pub min_log_level: i32,
    pub log_dir: *const c_char,
    pub prebuilt_data_dir: *const c_char,
    pub staging_dir: *const c_char,
}

/// 组合文本
#[repr(C)]
#[derive(Debug, Default, Clone)]
pub struct RimeComposition {
    pub length: i32,
    pub cursor_pos: i32,
    pub sel_start: i32,
    pub sel_end: i32,
    pub preedit: *mut c_char,
}

/// 候选词
#[repr(C)]
#[derive(Debug, Default, Clone)]
pub struct RimeCandidate {
    pub text: *mut c_char,
    pub comment: *mut c_char,
    pub reserved: *mut c_void,
}

/// 候选列表
#[repr(C)]
#[derive(Debug, Default, Clone)]
pub struct RimeMenu {
    pub page_size: i32,
    pub page_no: i32,
    pub is_last_page: Bool,
    pub highlighted_candidate_index: i32,
    pub num_candidates: i32,
    pub candidates: *mut RimeCandidate,
    pub select_keys: *mut c_char,
}

/// 上屏文本
#[repr(C)]
#[derive(Debug, Default, Clone)]
pub struct RimeCommit {
    pub data_size: i32,
    pub text: *mut c_char,
}

/// 输入上下文
#[repr(C)]
#[derive(Debug, Default, Clone)]
pub struct RimeContext {
    pub data_size: i32,
    pub composition: RimeComposition,
    pub menu: RimeMenu,
    pub commit_text_preview: *mut c_char,
    pub select_labels: *mut *mut c_char,
}

/// 输入状态
#[repr(C)]
#[derive(Debug, Default, Clone)]
pub struct RimeStatus {
    pub data_size: i32,
    pub schema_id: *mut c_char,
    pub schema_name: *mut c_char,
    pub is_disabled: Bool,
    pub is_composing: Bool,
    pub is_ascii_mode: Bool,
    pub is_full_shape: Bool,
    pub is_simplified: Bool,
    pub is_traditional: Bool,
    pub is_ascii_punct: Bool,
}

/// 配置对象
#[repr(C)]
#[derive(Debug, Default, Clone)]
pub struct RimeConfig {
    pub ptr: *mut c_void,
}

/// 配置迭代器
#[repr(C)]
#[derive(Debug, Default, Clone)]
pub struct RimeConfigIterator {
    pub list: *mut c_void,
    pub map: *mut c_void,
    pub index: i32,
    pub key: *const c_char,
    pub path: *const c_char,
}

/// 候选项列表迭代器
#[repr(C)]
#[derive(Debug, Default, Clone)]
pub struct RimeCandidateListIterator {
    pub ptr: *mut c_void,
    pub index: i32,
    pub candidate: RimeCandidate,
}

/// 方案列表项
#[repr(C)]
#[derive(Debug, Default, Clone)]
pub struct RimeSchemaListItem {
    pub schema_id: *mut c_char,
    pub name: *mut c_char,
    pub reserved: *mut c_void,
}

/// 方案列表
#[repr(C)]
#[derive(Debug, Default, Clone)]
pub struct RimeSchemaList {
    pub size: size_t,
    pub list: *mut RimeSchemaListItem,
}

/// 字符串切片
#[repr(C)]
#[derive(Debug, Default, Clone, Copy)]
pub struct RimeStringSlice {
    pub str: *const c_char,
    pub length: size_t,
}

/// 通知回调
pub type RimeNotificationHandler = unsafe extern "C" fn(
    context_object: *mut c_void,
    session_id: RimeSessionId,
    message_type: *const c_char,
    message_value: *const c_char,
);

/// RIME API 结构体
#[repr(C)]
pub struct RimeApi {
    pub data_size: i32,

    // setup
    pub setup: unsafe extern "C" fn(*mut RimeTraits),
    pub set_notification_handler: unsafe extern "C" fn(RimeNotificationHandler, *mut c_void),

    // entry and exit
    pub initialize: unsafe extern "C" fn(*mut RimeTraits) -> Bool,
    pub finalize: unsafe extern "C" fn(),

    // maintenance
    pub start_maintenance: unsafe extern "C" fn(Bool) -> Bool,
    pub is_maintenance_mode: unsafe extern "C" fn() -> Bool,
    pub join_maintenance_thread: unsafe extern "C" fn(),

    // deployment
    pub deployer_initialize: unsafe extern "C" fn(*mut RimeTraits),
    pub prebuild: unsafe extern "C" fn() -> Bool,
    pub deploy: unsafe extern "C" fn() -> Bool,
    pub deploy_schema: unsafe extern "C" fn(*const c_char) -> Bool,
    pub deploy_config_file: unsafe extern "C" fn(*const c_char, *const c_char) -> Bool,
    pub sync_user_data: unsafe extern "C" fn() -> Bool,

    // session management
    pub create_session: unsafe extern "C" fn() -> RimeSessionId,
    pub find_session: unsafe extern "C" fn(RimeSessionId) -> Bool,
    pub destroy_session: unsafe extern "C" fn(RimeSessionId) -> Bool,
    pub cleanup_stale_sessions: unsafe extern "C" fn(),
    pub cleanup_all_sessions: unsafe extern "C" fn(),

    // input
    pub process_key: unsafe extern "C" fn(RimeSessionId, i32, i32) -> Bool,
    pub commit_composition: unsafe extern "C" fn(RimeSessionId) -> Bool,
    pub clear_composition: unsafe extern "C" fn(RimeSessionId),

    // output
    pub get_commit: unsafe extern "C" fn(RimeSessionId, *mut RimeCommit) -> Bool,
    pub free_commit: unsafe extern "C" fn(*mut RimeCommit) -> Bool,
    pub get_context: unsafe extern "C" fn(RimeSessionId, *mut RimeContext) -> Bool,
    pub free_context: unsafe extern "C" fn(*mut RimeContext) -> Bool,
    pub get_status: unsafe extern "C" fn(RimeSessionId, *mut RimeStatus) -> Bool,
    pub free_status: unsafe extern "C" fn(*mut RimeStatus) -> Bool,

    // runtime options
    pub set_option: unsafe extern "C" fn(RimeSessionId, *const c_char, Bool),
    pub get_option: unsafe extern "C" fn(RimeSessionId, *const c_char) -> Bool,
    pub set_property: unsafe extern "C" fn(RimeSessionId, *const c_char, *const c_char),
    pub get_property: unsafe extern "C" fn(RimeSessionId, *const c_char, *mut c_char, size_t) -> Bool,

    pub get_schema_list: unsafe extern "C" fn(*mut RimeSchemaList) -> Bool,
    pub free_schema_list: unsafe extern "C" fn(*mut RimeSchemaList),
    pub get_current_schema: unsafe extern "C" fn(RimeSessionId, *mut c_char, size_t) -> Bool,
    pub select_schema: unsafe extern "C" fn(RimeSessionId, *const c_char) -> Bool,

    // configuration
    pub schema_open: unsafe extern "C" fn(*const c_char, *mut RimeConfig) -> Bool,
    pub config_open: unsafe extern "C" fn(*const c_char, *mut RimeConfig) -> Bool,
    pub config_close: unsafe extern "C" fn(*mut RimeConfig) -> Bool,
    pub config_get_bool: unsafe extern "C" fn(*mut RimeConfig, *const c_char, *mut Bool) -> Bool,
    pub config_get_int: unsafe extern "C" fn(*mut RimeConfig, *const c_char, *mut i32) -> Bool,
    pub config_get_double: unsafe extern "C" fn(*mut RimeConfig, *const c_char, *mut f64) -> Bool,
    pub config_get_string: unsafe extern "C" fn(*mut RimeConfig, *const c_char, *mut c_char, size_t) -> Bool,
    pub config_get_cstring: unsafe extern "C" fn(*mut RimeConfig, *const c_char) -> *const c_char,
    pub config_update_signature: unsafe extern "C" fn(*mut RimeConfig, *const c_char) -> Bool,
    pub config_begin_map: unsafe extern "C" fn(*mut RimeConfigIterator, *mut RimeConfig, *const c_char) -> Bool,
    pub config_next: unsafe extern "C" fn(*mut RimeConfigIterator) -> Bool,
    pub config_end: unsafe extern "C" fn(*mut RimeConfigIterator),

    // testing
    pub simulate_key_sequence: unsafe extern "C" fn(RimeSessionId, *const c_char) -> Bool,

    // module
    pub register_module: unsafe extern "C" fn(*mut c_void) -> Bool,
    pub find_module: unsafe extern "C" fn(*const c_char) -> *mut c_void,
    pub run_task: unsafe extern "C" fn(*const c_char) -> Bool,

    // deprecated
    pub get_shared_data_dir: unsafe extern "C" fn() -> *const c_char,
    pub get_user_data_dir: unsafe extern "C" fn() -> *const c_char,
    pub get_sync_dir: unsafe extern "C" fn() -> *const c_char,
    pub get_user_id: unsafe extern "C" fn() -> *const c_char,
    pub get_user_data_sync_dir: unsafe extern "C" fn(*mut c_char, size_t),

    // config init
    pub config_init: unsafe extern "C" fn(*mut RimeConfig) -> Bool,
    pub config_load_string: unsafe extern "C" fn(*mut RimeConfig, *const c_char) -> Bool,

    // setters
    pub config_set_bool: unsafe extern "C" fn(*mut RimeConfig, *const c_char, Bool) -> Bool,
    pub config_set_int: unsafe extern "C" fn(*mut RimeConfig, *const c_char, i32) -> Bool,
    pub config_set_double: unsafe extern "C" fn(*mut RimeConfig, *const c_char, f64) -> Bool,
    pub config_set_string: unsafe extern "C" fn(*mut RimeConfig, *const c_char, *const c_char) -> Bool,

    // complex structures
    pub config_get_item: unsafe extern "C" fn(*mut RimeConfig, *const c_char, *mut RimeConfig) -> Bool,
    pub config_set_item: unsafe extern "C" fn(*mut RimeConfig, *const c_char, *mut RimeConfig) -> Bool,
    pub config_clear: unsafe extern "C" fn(*mut RimeConfig, *const c_char) -> Bool,
    pub config_create_list: unsafe extern "C" fn(*mut RimeConfig, *const c_char) -> Bool,
    pub config_create_map: unsafe extern "C" fn(*mut RimeConfig, *const c_char) -> Bool,
    pub config_list_size: unsafe extern "C" fn(*mut RimeConfig, *const c_char) -> size_t,
    pub config_begin_list: unsafe extern "C" fn(*mut RimeConfigIterator, *mut RimeConfig, *const c_char) -> Bool,

    // raw input
    pub get_input: unsafe extern "C" fn(RimeSessionId) -> *const c_char,
    pub get_caret_pos: unsafe extern "C" fn(RimeSessionId) -> size_t,

    // select candidate
    pub select_candidate: unsafe extern "C" fn(RimeSessionId, size_t) -> Bool,

    // version
    pub get_version: unsafe extern "C" fn() -> *const c_char,

    // set caret
    pub set_caret_pos: unsafe extern "C" fn(RimeSessionId, size_t),

    // select from current page
    pub select_candidate_on_current_page: unsafe extern "C" fn(RimeSessionId, size_t) -> Bool,

    // candidate list access
    pub candidate_list_begin: unsafe extern "C" fn(RimeSessionId, *mut RimeCandidateListIterator) -> Bool,
    pub candidate_list_next: unsafe extern "C" fn(*mut RimeCandidateListIterator) -> Bool,
    pub candidate_list_end: unsafe extern "C" fn(*mut RimeCandidateListIterator),

    // user config
    pub user_config_open: unsafe extern "C" fn(*const c_char, *mut RimeConfig) -> Bool,

    pub candidate_list_from_index: unsafe extern "C" fn(RimeSessionId, *mut RimeCandidateListIterator, i32) -> Bool,

    // directories
    pub get_prebuilt_data_dir: unsafe extern "C" fn() -> *const c_char,
    pub get_staging_dir: unsafe extern "C" fn() -> *const c_char,

    // proto
    pub commit_proto: unsafe extern "C" fn(RimeSessionId, *mut c_void),
    pub context_proto: unsafe extern "C" fn(RimeSessionId, *mut c_void),
    pub status_proto: unsafe extern "C" fn(RimeSessionId, *mut c_void),

    pub get_state_label: unsafe extern "C" fn(RimeSessionId, *const c_char, Bool) -> *const c_char,

    // delete candidate
    pub delete_candidate: unsafe extern "C" fn(RimeSessionId, size_t) -> Bool,
    pub delete_candidate_on_current_page: unsafe extern "C" fn(RimeSessionId, size_t) -> Bool,

    pub get_state_label_abbreviated: unsafe extern "C" fn(RimeSessionId, *const c_char, Bool, Bool) -> RimeStringSlice,

    pub set_input: unsafe extern "C" fn(RimeSessionId, *const c_char) -> Bool,

    // safe dir access
    pub get_shared_data_dir_s: unsafe extern "C" fn(*mut c_char, size_t),
    pub get_user_data_dir_s: unsafe extern "C" fn(*mut c_char, size_t),
    pub get_prebuilt_data_dir_s: unsafe extern "C" fn(*mut c_char, size_t),
    pub get_staging_dir_s: unsafe extern "C" fn(*mut c_char, size_t),
    pub get_sync_dir_s: unsafe extern "C" fn(*mut c_char, size_t),

    // highlight
    pub highlight_candidate: unsafe extern "C" fn(RimeSessionId, size_t) -> Bool,
    pub highlight_candidate_on_current_page: unsafe extern "C" fn(RimeSessionId, size_t) -> Bool,

    pub change_page: unsafe extern "C" fn(RimeSessionId, Bool) -> Bool,
}

// 不提供 `Default`：RimeApi 全是 `extern "C" fn` 函数指针，函数指针类型不允许零值，
// `mem::zeroed()` 属于未定义行为（rustc 会报 `does not permit zero-initialization`）。
// 正确做法只有一个方向——由 rime 的 `RimeGetApi` 返回真实表（见 `RimeCore`），
// 想表达「空表」请用 `Option<RimeApi>`，不要伪造零值结构体。
