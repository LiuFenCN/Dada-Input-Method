# 哒哒输入法（DadaIME）

一款**自研解码核**的跨平台中文输入法，覆盖 **Windows** 与 **Android** 双端。

哒哒输入法为 **Windows TSF + 自研 Rust 解码核**（`ime-core` / `dada_tsf` / `dada_engine`）实现的离线拼音输入法。词库由宽松许可数据（MIT 的 THUOCL / jieba 词频 / pinyin-data 等）经 `tools/dictgen` 自建生成。功能设计参考公开实现，**代码为自研，不包含 GPL 组件的发行**。

> 全离线运行：输入数据不采集、不记录、不上传云端，只为输入而存在。

---

## ✨ 核心特性

### 🎯 常用语 · 触发文本
不再纠结"编码"概念——输入**触发文本**即出候选词条，**一个触发文本可对应多条常用语，一条常用语也可绑定多个触发文本**：

| 触发文本 | 候选词条 |
|---|---|
| `@` | `qq.com`、`163.com`、`gmail.com`… |
| `em`（或 `@`） | `邮箱地址`、`工作邮箱`… |
| `qq` | `QQ号`、`qq.com`… |
| `addr` | `收货地址`、`公司地址`… |

- 触发文本支持任意符号（`@`、`#` 等），支持**全角/半角归一化**（中文态输入 `@` 存成全角也能命中）
- 设置界面内置「**添加预置**」，一键填充常用模板，随时修改
- 输入触发文本后，候选窗即时列出全部词条，点选即上屏（Win 端与 Android 端均支持）

### 🎨 配色方案 · 整体换肤
配色是一个**整体主题**，同步作用于**候选窗、组字区、设置界面**等全部界面：

- 内置 40+ 套预设方案（搜狗风格、微信风格、暗黑、治愈喵岛、动森、终末地、液态玻璃等），一键切换
- **真实颜色预览**：方案卡片直接渲染该主题的真实色板（背景/高亮/候选/注释色条），选择即见效果
- 方案列表**限高滚动**，大量方案也不撑爆页面
- **自由编辑**：16 个色彩通道（背景/候选/高亮/序号/注释等）支持取色器与 HEX 精确调色，自定义方案

### 📋 跨设备剪贴板 & 文件接收
- **跨设备剪贴板同步**：同一局域网内多设备文本互通
- **文件/图片接收目录**（Win 端）：可在设置中指定接收目录，从其他设备直接传输图片与文件到指定文件夹，彻底解决"图片/文件粘贴不进文件夹"的痛点
- Android 端：接收的图片保存至相册、文件保存至下载目录

### ⌨️ 快捷键体系
| 功能 | 快捷键 |
|---|---|
| 中英文切换 | `Ctrl+Space`（系统级输入法开关，始终启用） |
| 中英文标点切换 | `Shift`（快速按一下；中文态生效）或 `Ctrl+.`，切换时候选窗显示「中文标点 / 英文标点」提示 |
| 繁体输出 | `Ctrl+Shift+F`，切换时显示「繁体输出 / 简体输出」提示 |
| 全角/半角 | `Shift+Space`（系统级，全角字符占两个英文字符宽度） |
| 候选翻页 | `PageUp`/`PageDown`/方向键/`-`/`=`/`+` |

> 模式切换（中英/标点/繁体）均带**候选窗提示**，不再"切了没反馈"。

### 🖱️ 按键可视化（内置 Keyviz 风格）
在屏幕角落实时显示你按下的按键，适合教学、演示、直播场景：

- **多按键历史**：连续按键**从左到右**依次显示多个键帽（最多 5 个），不再是只闪最新一个
- **键帽皮肤**：极简 / 笔记本 / 超薄 / PBT 四种键帽样式可切换（Keyviz 同款皮肤）
- **鼠标跟踪**：光标旁显示鼠标图形——左/右键点击、滚轮滚动实时高亮（官方复刻样式，无背景无边框）
- **鼠标常驻跟随**：指示器一直跟随光标移动，停止移动后自动淡出；指示器大小可调
- 全局键盘钩子 + 半透明气泡，**纯 Rust 实现**（`keyviz-rust/`，手写 Win32 FFI，零第三方依赖）
- 设置「按键提示」页签完整管理：位置 / 停留时长 / 透明度 / 键帽皮肤 / 字号 / 颜色 / 鼠标跟踪 / 动画 / 输入滤波

### 🔢 候选布局
候选数量、候选行距、序号等均可调，支持 9 候选等更多候选数，翻页不漂移。

### 🎧 打字音效
内置默认机械键音（`data/key_tick.wav`），也可指定任意 WAV 文件。

### 🗂️ 词库管理
- 每个词库（自学习/雾凇拼音/可选分类/自定义）显示**具体词条数**
- 支持导入 .dict.yaml 词库、浏览/删除词条、启用/禁用、自定义词库删除

### 🎛️ 设置界面
- 所有设置卡片支持**点击折叠**，长设置页不再需要疯狂滚动
- 设置保存后即时生效（无需重启输入法）

---

## 🖥️ Windows 端

- **架构**：自研 TSF 壳（`dada_tsf`）+ 自研 Rust 解码核（`ime_core` / `dada_engine`）+ 设置程序（`ime-settings`）
- **输入方案**：全拼 / 双拼（小鹤、自然码、ABC、微软、搜狗、紫光等）/ 英文 / 笔画 / 五笔
- **设置程序**：现代化 Web 界面（WebView2），涵盖外观配色、常用语、剪贴板、快捷键、词库、输入方案等
- **隐藏窗口**：后端服务以隐藏窗口运行，打开设置不再弹出 cmd 黑框

## 📱 Android 端

- **架构**：自研 Rust 解码核（JNI）+ YuyanIME 框架
- **输入方案**：全拼 / 双拼 / 九键（T9）/ 笔画 / 英文 / 乱序
- **特色**：九键整词自学习、逐字组词、左侧拼音选音、常用语触发、Emoji 快捷、跨设备传送（同 Wi-Fi 互传文本/图片/文件）

---

## 🧱 项目结构

```
dadashurufa/
├── src/                  # ime-core：双端共用 Rust 解码核（候选/常用语/剪贴板服务）
├── ime-win/              # Windows DLL 导出（JNI/FFI 双端共用入口）
├── ime-android/          # Android JNI 解码器
├── ime-settings/         # Windows 设置程序（Rust + tao/wry WebView2 + 内嵌前端）
│   └── frontend/         # 设置程序前端（React + Vite）
├── dada-tsf/             # 自研 Windows TSF 壳（发行组件）
├── yuyanime/             # Android 应用（app + yuyansdk）
│   └── yuyansdk/         # Android 输入法 SDK
└── tools/dictgen/        # 词库生成（MIT 数据源，发行词库来源）
```

---

## 🔧 构建

### Windows

```bat
REM 1) 构建 Rust 解码核（ime_core.dll / ime-core.exe）
cargo build --release -p ime-core

REM 2) 构建 TSF 输入法（WeaselServer.exe / weaselx64.dll）
build_weasel_x64.bat

REM 3) 构建设置程序（前端 + Rust）
cd ime-settings\frontend && npm run build
cd .. && cargo build --release
```

### Android

```bat
cd yuyanime
REM 交叉编译 Rust 解码核到 Android（JNI）
REM 然后 Gradle 构建 APK
gradlew assembleRelease
```

---

## 📄 协议与致谢

- **主许可证**：仓库根目录 [`LICENSE`](LICENSE)（个人/非商业免费，**商用需书面授权**）。
- **发行组件**（`dada-tsf` / `dada_engine` / `ime_core` 解码核 / 自建词库）适用上述许可证。
- 词库生成数据源：THUOCL（MIT）、jieba（MIT）、pinyin-data / phrase-pinyin-data（MIT）等，详见 `docs/THIRD_PARTY.md`。
- Android 参考 [YuyanIME](https://github.com/gurecn/YuyanIme)（BSD 3-Clause）。
- 仓库内 `weasel/`、`rime-ice/`、`_keyviz_ref*/` 等为**开发对照用 GPL 资料，不得随产品分发**；打包请用 `scripts/package_exclude_gpl.ps1`。
