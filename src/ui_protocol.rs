//! 【v386】单例 UI 进程（`dada_ui.exe`）与各宿主进程 TSF DLL 之间的约定。
//!
//! 背景（#41）：此前 Ctrl+Alt+H 热键与手写窗都住在「加载了 dada_tsf.dll 的宿主
//! 进程」里 —— 每个宿主各装一份低级键盘钩子、各自建窗、各自上屏，于是出现
//! 「按出一次后面按不出」「窗口在 A 进程里，上屏却找 B 进程的 TIP」这类问题。
//! 现在统一搬到一个按登录会话单例的 `dada_ui.exe`：
//!   · 热键：UI 进程 `RegisterHotKey(Ctrl+Alt+H)`，全局唯一，不依赖前台是不是宿主；
//!   · 手写窗：UI 进程创建，生命周期与宿主无关；
//!   · 上屏：UI 进程把文字通过 `WM_COPYDATA` 发给「当前前台宿主」的 TSF 线程消息窗
//!     （类名 `DadaTranslateMessageWindow`，见 box_translate.rs），由该宿主走原有
//!     `commit_text` 路径（composition 替换 / 选区兜底一字不改）；
//!     找不到宿主（或宿主没处理）时退回 `SendInput(KEYEVENTF_UNICODE)` 直接打字。

/// 单例互斥体名（`Local\` = 按登录会话隔离，多用户/远程桌面互不干扰）。
pub const UI_MUTEX_NAME: &str = "Local\\DadaImeUiSingleton";

/// 手写窗窗口类名（v386 起只在 dada_ui.exe 里注册；换名字避免和旧版 DLL 宿主里
/// 残留的手写窗撞类）。
pub const HW_WINDOW_CLASS: &str = "DadaHwWindowClassV386";

/// 宿主进程 TSF 线程消息窗口类名（box_translate.rs 创建）。
pub const HOST_MSG_WINDOW_CLASS: &str = "DadaTranslateMessageWindow";

/// `WM_COPYDATA.dwData` 魔数："DDCT" —— 手写上屏文字（UTF-8）。
pub const COPYDATA_COMMIT_MAGIC: usize = 0x4444_4354;

// 手写窗候选点击后，宿主通过 WM_COPYDATA 上屏失败时，UI 进程退回 SendInput 注入（实现位于 hw_window.rs）。
