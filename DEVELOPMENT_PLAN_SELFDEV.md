# 哒哒输入法 · 自研替代开发计划（去 GPL 化）

> 目标：彻底移除商用阻碍协议组件（Weasel GPLv3、rime-ice GPL-3.0/CC BY-NC-SA），
> 全栈替换为自研 + 宽松许可（MIT/Apache-2.0/BSD/CC0）组件，支撑闭源商用。
> 技术栈偏好：Rust（引擎/TSF 前端/词库管线）+ React（设置 UI）。

## 现状盘点

| 层 | 当前实现 | 协议 | 处置 |
|---|---|---|---|
| Windows TSF 前端 | weaselx64.dll（Weasel） | GPL-3.0 ❌ | 替换为 dada-tsf（Rust，已有雏形） |
| 候选窗渲染 | DadaPanel（GDI+，在 Weasel 内） | GPL-3.0 ❌ | 迁入 dada-tsf 自绘 |
| 输入法服务器 | WeaselServer.exe | GPL-3.0 ❌ | 功能并入 ime-core daemon |
| 解码引擎 | ime-core（Rust 自研） | 自有 ✅ | 保留 |
| 词库/方案配置 | rime-ice | GPL-3.0 ❌ | 替换为 clean-room 生成词库 |
| 设置程序 | ime_settings.exe（WTL） | WTL=Public Domain ✅ | 重写为 Tauri+React |
| Android 前端 | 自研 dadaime-sdk 前端 | AGPL-3.0 ✅ | 保留 |
| Rust crates | tokio/reqwest/serde 等 | MIT/Apache ✅ | 保留 |

## Phase 0 · 基线备份（立即）

- git 提交当前全部改动为基线；打 tag `pre-selfdev-baseline`。
- 每完成一个 Phase 提交并打 tag，保证任意阶段可回退。
- 完成标准：`git log` 有基线提交与 tag；工作区干净。

## Phase 1 · 修稳 dada-tsf（关键阻塞）

dada_tsf.dll 在宿主进程（记事本等）反复 c0000005 闪退（崩溃偏移 0x490b6），
是当前无法转正的唯一阻塞。

任务：
1. 带符号构建（Release + pdb），用 WER dump / WinDbg 定位 0x490b6 对应函数。
2. 重点排查方向：
   - 候选窗线程与 DLL unload 竞态（bg_threads::shutdown_all 仅轮询 2s 不 Join）；
   - CandidateWindow::Drop 在 TSF Deactivate 线程销毁窗口，但 wnd_proc 可能仍在消息循环；
   - DllMain 内 loader lock 下等待线程（PostThreadMessage 目标线程可能已死）。
3. 修复后压测：记事本/QQ/Chrome/Trae 各开关输入法 100 次无闪退；任务管理器无孤儿线程。
4. 版本化免重启部署管线（deploy_tsf.py）继续作为发布通道。
5. 性能指标（Phase 1 达标线，打字路径全程自研栈 dada_tsf → TCP 5557 → dada_engine）：
   - 引擎启动（含词库加载）< 200ms；
   - 首字出候选 < 50ms；
   - 稳态每键处理 < 5ms（TSF 侧 request 往返计时，>50ms 已有 dlog 告警）。

已完成（2026-09-22）：组词提交生命周期修复——daemon KeyUp 返回真实会话状态、
commit 后清理移入编辑会话内（TF_ES_ASYNC 闭包异步执行语义）、光标塌缩到
上屏文本末尾；候选窗紧凑化（13px）。拼音泄漏/光标插队 bug 全部关闭。

完成标准：连续 48h 日常使用零崩溃；事件日志无 dada_tsf 模块错误；上述性能指标达标。

## Phase 2 · Clean-room 词库管线（Rust）

弃用 rime-ice 全部内容，自建「词+拼音+词频」：

数据源（全部宽松许可）：
- 词表：jieba 词典（MIT，词+词频）∪ THUOCL（官网明示可商用，邮件备案留痕）。
- 注音：pypinyin（MIT）+ phrase-pinyin-data（MIT，47 万词组）批量生成拼音。
- 单字校验：Unihan 数据库（Unicode License，免费含商用，保留声明）。
- 词频校准：自采公有领域语料统计 + 现网词频表（Leipzig CC-BY 4.0，随产品附署名文件）。

任务：
1. `tools/dictgen`（Rust）：拉取→合并去重→注音→多音字处理→词频归一→输出自有 `.dict` 格式（引擎直接加载，不再走 Rime yaml）。
2. 引擎 dict.rs 适配自有格式；保留 custom_*.dict.yaml 导入通道（用户文件不受上游协议约束）。
3. 质量验收：抽样 500 词人工核对拼音正确率 ≥99%；输入 beijing/yixinyiyi/neijuan 等回归用例全命中；与 rime-ice 对比候选覆盖率 ≥95%（按高频 5 万词表测）。
4. 简繁映射：OpenCC（Apache-2.0）继续用，无风险。

完成标准：安装包内不再含任何 rime-ice 文件；词库管线可一键重跑。

## Phase 3 · 候选窗与服务器并入 Rust（去 Weasel 化）

1. 把 DadaPanel 的候选窗绘制在 dada-tsf 内用 Direct2D/DirectWrite 重写
   （自研矢量圆角路径，彻底解决四角不一致；支持背景图/角落装饰/音效等现有特性）。
2. WeaselServer 的 IPC 职责并入 ime-core daemon（TCP 5557 协议已有）。
3. 安装脚本（NSI）移除 weaselx64.dll/WeaselServer.exe，仅注册 dada_tsf.dll。
4. 回归：Windows 端全部既有特性清单逐项验证（分页展开、9 候选、翻译候选第 2 位、
   三空格翻译、选区翻译、简繁、深色、词库管理等）。

完成标准：发布包 0 个 GPL 二进制；feature parity 清单全绿。

## Phase 4 · Tauri + React 设置中心

1. Tauri 2.x（MIT/Apache-2.0）壳 + React（MIT）前端，替换 WTL 版 ime_settings.exe。
2. 后端直接 FFI/TCP 调 ime-core（读写注册表、词库管理、主题、配对、剪贴板）。
3. 迁移页面：外观/词库管理/常用语/剪贴板/设备配对/高级设置。
4. 单实例守卫、安装即更新版本号与构建日期（沿用现有约束）。

完成标准：功能对齐旧设置程序；包体 <15MB；双端（Win/Android）视觉语言统一。

## Phase 5 · 发布与合规收尾

- LICENSES 目录：列明全部第三方组件及许可证原文（MIT/Apache/BSD 要求保留声明）。
- 自研代码加版权头：Copyright (c) 2026 LiuFenCN，闭源专有。
- 安装包扫描：确认无 GPL 文件残留（脚本校验文件名+哈希）。
- Android 端采用自研 dadaime-sdk 前端。

## 风险与对策

| 风险 | 对策 |
|---|---|
| dada-tsf 崩溃根因隐蔽 | 保留 weaselx64 为回退通道，注册表一键切换 |
| 词库质量不及 rime-ice | 自学习引擎（字间关联）本就持续补偿；灰度对比测试 |
| D2D 渲染性能/兼容 | 保留 GDI 回退路径；Direct2D 1.1 全量可用 |
| 工期长 | 每 Phase 独立可交付，过渡期 GPL 组件仅内部使用不外发 |

## 备份纪律（贯穿全程）

- 每 Phase 开始：`git tag phase-N-start`；结束：`git tag phase-N-done`。
- 分支纪律：master 始终可编译、可安装、可日常使用；UI/渲染层大改（候选窗、
  布局、管线）一律在独立分支开发，实测通过后才合入——严禁在 master 累积
  大量未实测提交后一次性编译部署（2026-09-22 卡顿事故教训：60 个未测 UI
  提交一次带入 = 全系统窗口未响应，回退成本极高）。
- 每次部署前 `git log 对比上次部署点→HEAD`，超过个位数提交就分批部署或先全量回归。
- 远端：origin = github-ssh（SSH over 443 通道，见 liu-fen 约定），每 Phase 推送备份。
