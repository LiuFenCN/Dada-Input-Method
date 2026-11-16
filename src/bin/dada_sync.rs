//! 哒哒输入法 · 同步与保险箱守护进程入口。
//! 只跑局域网同步（配对/剪贴板/词库/保险箱），不初始化 RIME 引擎。

#![windows_subsystem = "windows"]

fn main() {
    ime_core::syncd::run();
}
