//! dada-tsf: 哒哒输入法 TSF 文本服务（全 Rust 实现）
//!
//! 蓝图：weasel/WeaselTSF（C++ TSF 实现，10 个 COM 接口），全 Rust 重写。
//! 目标：候选 UI 真实光标定位（GetTextExt）、游戏模式（前台检测+角落悬浮）、
//! 更新免重启（版本化 DLL + 动态注册），并移除 WeaselServer 服务进程。

#![allow(clippy::too_many_arguments)]

// windows 0.61 的 implement 宏展开代码直接引用 `windows_core::`，
// 需要显式声明该 crate 进入 extern prelude。
extern crate windows_core;

pub mod tsf;
pub mod register;
pub mod theme;
pub mod cand_window;
pub mod menu_window;
// hw_window（v386）：手写窗已搬到单例 UI 进程 dada_ui.exe，见 ime_core::hw_window
pub mod bg_threads;
pub mod lang_bar;
pub mod config;
pub mod box_translate;
