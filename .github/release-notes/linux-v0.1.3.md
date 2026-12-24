## 哒哒输入法 Linux 0.1.3（Fedora 44 x86_64 · KDE Plasma Wayland / IBus）

### 安装

```bash
sudo dnf install ./dadashurufa-0.1.3-1.fc44.x86_64.rpm
# 或
sudo rpm -Uvh dadashurufa-0.1.3-1.fc44.x86_64.rpm
```

装完重启 IBus 或注销重登生效（`%post` 会自动把哒哒登记进 KWin 虚拟键盘与 IBus 切换列表）。

### 本版更新

- **同步 v382–v389 共享引擎**：五笔 86（Shift 循环 全拼 → 双拼 → 五笔 → 英文）、网络热词词库、标点智能（配对/包裹/半角）、候选固定首位、误选降权。
- **新增 `dada-keyviz` 按键显示**进 RPM（此前只在开发路径里）。
- 修正按键状态机：Shift+字母 / Shift+数字只在「中文且无组词」时切模式，英文模式大写输入不再被吞；英文直输补 CapsLock 强制大写；`Ctrl+Space` 任意模式循环切换。
- 词库随包新增 `wubi86.dict.yaml`、`net.dict.yaml`（GPL 黑名单照旧排除）。
- 发布二进制移除了构建机本机路径（`--remap-path-prefix`）。

### 适用

- Fedora 44 x86_64，KDE Plasma Wayland（IBus 1.5.34+）
- 许可证：AGPL-3.0-only AND MIT，源码见本仓库