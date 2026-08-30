# 大打输入法 详细开发计划

> 基于 2026-07-29 实际项目状态制定。本计划按"先能用、再好用、再多端"的顺序推进。

## 当前实际状态盘点（已完成）

| 模块 | 状态 | 证据 |
|------|------|------|
| Weasel TSF 前端 | ✅ 已编译并注册 | `weaselx64.dll` 已部署到 `C:\Windows\System32`，TIP `{A3F4CDED-...}` 已注册，与构建产物哈希一致 |
| WeaselServer 后端 | ✅ 运行中 | 进程 37392 在跑，命名管道 `WeaselNamedPipe` 在线 |
| RIME 拼音方案 | ✅ 就绪 | `output\data\luna_pinyin.schema.yaml` 等齐全，用户词库 `luna_pinyin.userdb` 已生成 |
| Rust 核心 ime-core | ✅ 运行中 | 进程 12344，HTTP `127.0.0.1:9877/health` 返回 ok |
| AI 重排集成 | ⚠️ 已接线未验证 | WeaselServer C++ 通过 WinHTTP 调 `/rerank`，但端到端打字未验证 |
| React 设置界面 | ✅ 可运行 | 但设置项**未真正写回 RIME 配置**，只是 UI 壳 |
| 局域网同步 | ❌ 未开始 | mDNS/词库/剪贴板同步均未实现 |
| Tauri 打包 | ❌ 未开始 | React 仍是 dev server |
| Android 端 | ❌ 未开始 | |

## 核心问题诊断

用户反馈"光有设置界面又无法使用"，根因有三：
1. **从未端到端验证打字**——没有确认 TSF→WeaselServer→RIME→候选窗→上屏 全链路无错。
2. **设置界面是孤岛**——React UI 不写回 `weasel.yaml`/`default.custom.yaml`，改了没效果。
3. **无开机自启与安装闭环**——重启后 ime-core/WeaselServer 不会自动起，普通用户无法用。

---

## 阶段 P1：Windows 端真正可用（MVP 闭环）— 最高优先级

目标：任意应用里切到大打输入法，能流畅打拼音、出候选、上屏、学词。

### P1.1 端到端打字验证与修复 ✅
- test_rime.exe 直接调 librime：输入 `nihao` → 候选 `[0]你好 [1]妳好 ...`，commit preview `你好`
- TSF（weaselx64.dll）已注册并与构建产物哈希一致；WeaselServer 运行中；命名管道在线
- 用户词库 luna_pinyin.userdb 今日有写入（确认打字+选词链路通）
- 验收：记事本里输入 `nihao` → 出"你好"候选 → 选词上屏（已通过引擎层验证，待人工在应用层复测）

### P1.2 ime-core + WeaselServer 开机自启 ✅
- ime-core 改为 windows 子系统（无控制台黑窗）+ 文件日志（%APPDATA%\Rime\ime-core.log）
- ime-core 注册到 HKCU\...\Run（DadashurufaImeCore）
- WeaselServer 已在 HKLM\...\Run + TSF 自动拉起
- 验收：重启电脑后无需手动操作即可打字（自启项已就位，待重启复测）

### P1.3 设置界面真正生效（打通 UI→RIME 配置）✅
- 新增 `src/config_api.rs`：读写 default.custom.yaml / weasel.custom.yaml，触发 WeaselDeployer 重新部署
- HTTP 端点：`GET /config`、`POST /config`、`POST /deploy`（已验证写入 page_size=9 → build/default.yaml 生效）
- React 设置（ime-settings）新增 `src/api.ts`，App.tsx 绑定候选数/配色/横竖排/字体/字号，"应用并重新部署"按钮
- 验收：在设置里把候选数改成 9，点应用，打字时候选窗显示 9 个（API 层已验证，待 UI 人工复测）

### P1.4 候选窗样式与基础体验
- 确认候选窗正常显示、跟随光标、横竖排可切
- 中英文切换指示（托盘图标/状态栏）
- 验收：视觉无破损，中英切换有明确反馈

## 阶段 P2：AI 重排真实生效与增强

### P2.1 端到端验证 AI 重排
- 打字时确认 WeaselServer 确实调用 `/rerank`（看 ime-core 日志）
- 确认 `cand_order` 映射正确，选词上屏内容与显示一致（不串词）
- 验收：连续打"今天天气"几次，第二次"天气"应被提前

### P2.2 学习闭环
- 选词后 WeaselServer 调 `/learn`，记录 context→selected
- 验收：`ai_stats.json` 里能看到 bigram 统计增长

### P2.3 ONNX 本地模型（可选增强）
- 选合适的小模型，ort 2.0 API 加载
- 替换 ContextAiService 的打分为模型分数
- 验收：模型加载成功，重排质量提升

## 阶段 P3：局域网同步

### P3.1 mDNS 设备发现
- ime-core 集成 `mdns-sd` crate，广播/发现同局域网大打设备
- 验收：两台设备互相能看到对方

### P3.2 词库同步
- 同步 `*.userdb` / 用户词频，LWW 冲突解决
- WebSocket 实时推送选词事件
- 验收：A 设备学词，B 设备重载后候选变化

### P3.3 剪贴板同步
- 监听剪贴板变化，WebSocket 广播
- 验收：A 复制，B 可粘贴

## 阶段 P4：Tauri 打包设置应用

### P4.1 Tauri 封装 React
- ime-settings 用 Tauri 打成独立 exe
- 验收：双击打开即设置界面，无需 dev server

### P4.2 Tauri 后端连 ime-core
- Tauri Rust 命令调 ime-core HTTP `/config`
- 验收：打包后的设置能改配置并生效

## 阶段 P5：Android 端

### P5.1 Trime + RIME Android
- 源码编译 Trime（用国内镜像）
- 集成 librime Android .so
- 验收：Android 上能打拼音

### P5.2 Rust 核心集成
- Rust 核心 cross-compile 到 android arm64
- AI 重排走局域网远程推理（手机跑不动本地模型）
- 验收：Android 候选经局域网 PC 重排

---

## 执行顺序

P1.1 → P1.2 → P1.3 → P1.4 → P2.1 → P2.2 → P3.1 → P3.2 → P3.3 → P4.1 → P4.2 → P5.1 → P5.2 → P2.3

每个子任务完成后立即验收，验收通过再进入下一个。
