use std::path::PathBuf;
use libloading::{Library, Symbol};

pub mod ffi;
pub mod ai;
pub mod sync;
pub mod bt_rfcomm;
pub mod engine;
pub mod server;
pub mod http_server;
pub mod config_api;
/// 一次性凭据剪贴板：不进 Win+V / 云剪贴板 / 局域网同步，45 秒自动清空。
#[cfg(windows)]
pub mod clipboard_sec;
/// 输入统计：字数 / 词频 / 速度 / 日序列（只落本机，可关可清）
pub mod stats;
/// 【v385】安装资源清单（manifest）校验 + 安装版本标记
pub mod asset_manifest;
/// 【v385】按登录会话命名的引擎 IPC 命名管道（取代固定 TCP 5557）
#[cfg(windows)]
pub mod pipe_io;
/// 【v386】单例 UI 进程（dada_ui.exe）与宿主 DLL 的上屏约定 / 手写悬浮窗
pub mod ui_protocol;
#[cfg(windows)]
pub mod hw_window;
/// 自研输入法解码核心（替换 Rime 解码层：全拼/T9/双拼/笔画/英文）
pub mod decoder;
/// 密码保险箱（KeePass kdbx4 存储 + 主密码解锁 + 条目/分组管理）
pub mod vault;
// 密码保险箱 ↔ 数字身份（DAA）双向搬运。
// 桌面端 + 仅 dada_engine/dada_sync 的 `daa` 特性开启时才编译（rusqlite 不进 DLL / APK）
#[cfg(all(feature = "daa", not(target_os = "android")))]
pub mod vault_daa;
/// TSF ↔ DadaEngine 本地协议（二进制帧 + 桌面会话状态机）
pub mod tsf_proto;
/// 游戏兼容输入通道（全局低级键盘钩子 + 自带候选窗 + SendInput 上屏）
///
/// 🔴 纯 Windows 实现（WH_KEYBOARD_LL / SendInput / GDI 候选窗），**必须 gate**
/// ——否则交叉编译到 aarch64-linux-android 时会把 win32 调用带进来，整包失败
/// （踩过：安卓 .so 构建 130 个 E0425「cannot find GetForegroundWindow」）。
#[cfg(windows)]
pub mod game_ime;
/// 游戏通道候选窗的主题层（与 dada-tsf/src/theme.rs 共用同一份注册表配色/字体/背景）
#[cfg(windows)]
pub mod game_theme;
/// 任务栏明暗状态的跨进程事实来源（引擎写、各宿进程的 DLL 读）。
///
/// 🔴 同样**必须 gate**：内部用了 `RegGetValueW` / `GetPixel` / `FindWindowW`，
/// 不 gate 会让 aarch64-linux-android 构建整包失败（老坑，见 `game_ime`）。
#[cfg(windows)]
pub mod theme_state;
/// 局域网同步 / 密码保险箱守护进程（配对、剪贴板、词库快照）。
/// 老 ime-core 那套依赖 rime.dll，新架构没有它；设置页的配对/剪贴板/保险箱
/// 全部代理到本模块起的 HTTP 服务。纯 Windows 桌面用途，Android 不需要。
#[cfg(windows)]
pub mod syncd;
#[cfg(windows)]
pub mod indicator_win;
pub mod lm_rerank;

use crate::ffi::*;

/// RIME 输入法核心引擎封装
pub struct RimeEngine {
    api: *const RimeApi,
    _lib: Library,
}

// 线程安全声明
unsafe impl Send for RimeEngine {}
unsafe impl Sync for RimeEngine {}

impl RimeEngine {
    /// 初始化 RIME 引擎
    pub fn new() -> Result<Self, String> {
        let dll_path = Self::find_rime_dll()?;
        
        let lib = unsafe { Library::new(&dll_path) }
            .map_err(|e| format!("Failed to load rime.dll: {}", e))?;
        
        let get_api: Symbol<unsafe extern "C" fn() -> *const RimeApi> = unsafe {
            lib.get(b"rime_get_api")
                .map_err(|e| format!("Failed to get rime_get_api: {}", e))?
        };
        
        let api = unsafe { get_api() };
        if api.is_null() {
            return Err("rime_get_api returned null".into());
        }
        
        Ok(Self { api, _lib: lib })
    }
    
    /// 查找 rime.dll 位置
    fn find_rime_dll() -> Result<PathBuf, String> {
        // 跨平台库名：Windows=rime.dll, Linux/Android=librime.so, macOS=librime.dylib
        let lib_name = if cfg!(windows) {
            "rime.dll"
        } else if cfg!(target_os = "android") {
            "librime.so"
        } else {
            "librime.so"
        };

        let path_sep = if cfg!(windows) { ';' } else { ':' };

        let mut paths = vec![
            // exe 同目录
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.join(lib_name))),
            // 项目 lib 目录
            Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("lib").join(lib_name)),
            // weasel output 目录
            Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("weasel").join("output").join(lib_name)),
        ];

        if cfg!(windows) {
            paths.push(Some(PathBuf::from(r"C:\Program Files\Rime\weasel-0.17.4\rime.dll")));
        }

        // 也检查 PATH/LD_LIBRARY_PATH 中的库
        let path_var = if cfg!(windows) { "PATH" } else { "LD_LIBRARY_PATH" };
        if let Ok(path_env) = std::env::var(path_var) {
            for dir in path_env.split(path_sep) {
                if !dir.is_empty() {
                    paths.push(Some(PathBuf::from(dir).join(lib_name)));
                }
            }
        }

        for path in paths.into_iter().flatten() {
            if path.exists() {
                return Ok(path);
            }
        }

        Err(format!("{} not found. Place it in lib/ or weasel/output/ directory", lib_name))
    }
    
    /// 获取 API 引用
    pub fn api(&self) -> &RimeApi {
        unsafe { &*self.api }
    }
    
    /// 初始化 RIME 运行时
    pub fn initialize(&self, shared_data_dir: &str, user_data_dir: &str) -> Result<(), String> {
        let api = self.api();
        
        let shared_dir_cstr = std::ffi::CString::new(shared_data_dir)
            .map_err(|e| format!("Invalid shared_data_dir: {}", e))?;
        let user_dir_cstr = std::ffi::CString::new(user_data_dir)
            .map_err(|e| format!("Invalid user_data_dir: {}", e))?;
        
        let traits = RimeTraits {
            data_size: std::mem::size_of::<RimeTraits>() as i32 - 4,
            shared_data_dir: shared_dir_cstr.as_ptr(),
            user_data_dir: user_dir_cstr.as_ptr(),
            distribution_name: b"IME Custom\0".as_ptr() as *const std::ffi::c_char,
            distribution_code_name: b"ime-custom\0".as_ptr() as *const std::ffi::c_char,
            distribution_version: b"0.1.0\0".as_ptr() as *const std::ffi::c_char,
            app_name: b"ime.rust\0".as_ptr() as *const std::ffi::c_char,
            modules: std::ptr::null(),
            min_log_level: 0,
            log_dir: std::ptr::null(),
            prebuilt_data_dir: std::ptr::null(),
            staging_dir: std::ptr::null(),
        };
        
        if unsafe { (api.initialize)(&traits as *const _ as *mut _) } != 0 {
            Ok(())
        } else {
            Err("Failed to initialize RIME".into())
        }
    }
    
    /// 关闭 RIME
    pub fn finalize(&self) {
        let api = self.api();
        unsafe { (api.finalize)(); }
    }
    
    /// 创建输入会话
    pub fn create_session(&self) -> RimeSessionId {
        let api = self.api();
        unsafe { (api.create_session)() }
    }
    
    /// 销毁会话
    pub fn destroy_session(&self, session_id: RimeSessionId) -> Bool {
        let api = self.api();
        unsafe { (api.destroy_session)(session_id) }
    }
    
    /// 处理按键
    pub fn process_key(&self, session_id: RimeSessionId, keycode: i32, mask: i32) -> Bool {
        let api = self.api();
        unsafe { (api.process_key)(session_id, keycode, mask) }
    }
    
    /// 获取候选列表
    pub fn get_context(&self, session_id: RimeSessionId) -> Option<RimeContext> {
        let api = self.api();
        let mut ctx = RimeContext::default();
        ctx.data_size = std::mem::size_of::<RimeContext>() as i32 - 4;
        
        if unsafe { (api.get_context)(session_id, &mut ctx as *mut _) } != 0 {
            Some(ctx)
        } else {
            None
        }
    }
    
    /// 获取上屏文本
    pub fn get_commit(&self, session_id: RimeSessionId) -> Option<RimeCommit> {
        let api = self.api();
        let mut commit = RimeCommit::default();
        commit.data_size = std::mem::size_of::<RimeCommit>() as i32 - 4;
        
        if unsafe { (api.get_commit)(session_id, &mut commit as *mut _) } != 0 {
            Some(commit)
        } else {
            None
        }
    }
    
    /// 提交组合
    pub fn commit_composition(&self, session_id: RimeSessionId) -> Bool {
        let api = self.api();
        unsafe { (api.commit_composition)(session_id) }
    }
    
    /// 清空组合
    pub fn clear_composition(&self, session_id: RimeSessionId) {
        let api = self.api();
        unsafe { (api.clear_composition)(session_id) };
    }
    
    /// 选择候选
    pub fn select_candidate(&self, session_id: RimeSessionId, index: usize) -> Bool {
        let api = self.api();
        unsafe { (api.select_candidate)(session_id, index) }
    }
    
    /// 获取版本
    pub fn get_version(&self) -> String {
        let api = self.api();
        unsafe { 
            let ptr = (api.get_version)();
            if ptr.is_null() { 
                String::new()
            } else { 
                std::ffi::CStr::from_ptr(ptr)
                    .to_string_lossy()
                    .to_string()
            }
        }
    }
    
    /// 获取输入字符串
    pub fn get_input(&self, session_id: RimeSessionId) -> String {
        let api = self.api();
        unsafe {
            let ptr = (api.get_input)(session_id);
            if ptr.is_null() {
                String::new()
            } else {
                std::ffi::CStr::from_ptr(ptr)
                    .to_string_lossy()
                    .to_string()
            }
        }
    }
}

impl Drop for RimeEngine {
    fn drop(&mut self) {
        self.finalize();
    }
}
