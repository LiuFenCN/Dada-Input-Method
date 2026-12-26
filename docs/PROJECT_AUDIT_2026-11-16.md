# 哒哒输入法（DadaIME）· 项目审查报告

- 审查日期：2026-11-16
- 审查对象：`F:\work\vswin\dadashurufa`（Windows TSF + Android 双端单仓，Rust 约 5.8 万行 / 102 个文件）
- 审查环境：Windows，cargo 1.98.1 + clippy 1.98，Node 22.23.2，Python 3（**本机未安装 git 客户端**）
- 审查方式：全量编译 / 类型检查 / clippy / 单元测试 / 静态模式扫描（unwrap、unsafe、panic、zeroed）/ 逐文件读关键路径

---

## 一、结论速览

| 维度 | 审查前 | 审查后 |
|---|---|---|
| `cargo check -p ime-core --all-targets` | **EXIT 101**（`diag_poly_check`、`diag_phrase_digit` 编不过） | **EXIT 0** |
| `cargo check --workspace --all-targets` | **EXIT 101**（另有 `tests/sentence_flow_test.rs`、`dada_engine` 测试 4 处错误） | **EXIT 0** |
| `cargo clippy -p ime-core --lib` | **EXIT 101**（2 条 deny 级 lint：`approx_constant`、`reversed_empty_ranges`） | **EXIT 0**（余 141 条风格建议） |
| ime-core 编译警告 | 22 条 | **10 条**（剩 dead_code 一类） |
| `tsc -b` / `npm run build` | 通过 | 通过（dist 已重新生成） |
| 密码保险箱条目详情 | **浏览器端必报 TypeError，详情永远打不开** | query 参数链路打通 |
| 本地 HTTP 接口 | 任意网页可跨源读写（含保险箱明文） | 跨源请求一律 403（3 个单测覆盖） |
| 仓库根磁盘垃圾 | 111 个 CEF 配置目录等，**3.79 GB** | 清理脚本已就绪（默认预览） |

**一句话结论**：代码本体质量不差（自研解码核结构清晰、注释到位、命名规范），问题集中在三类——**编译链已经悄悄断掉没人发现**、**端到端接口有一处硬伤（GET 带 body）**、**本地 API 的信任边界写错了**。这三类现在都已修好并验证。

---

## 二、已修复问题（附验证方式）

### P0-1 诊断二进制与单元测试长期编译不过

`DesktopSession.dec` 从 `DecoderSession` 改成 `Arc<Mutex<DecoderSession>>`（多会话共享词库，见 `tsf_proto.rs:331` 注释）后，仍有 4 处按旧字段访问：

| 文件 | 原写法 | 现写法 |
|---|---|---|
| `src/bin/diag_poly_check.rs:145` | `&sess.dec.dict` | 取锁后借用 `g.dict` |
| `src/bin/diag_phrase_digit.rs:23` | `s.dec.dict.word_by_code` | 取锁后读 `g.dict` |
| `tests/sentence_flow_test.rs:74/124` | `sess.dec.dict...` | 取锁后读 |
| `src/bin/dada_engine.rs`（2 处测试） | `engine.lock().unwrap()...dec.load_user_dict()` | clone Arc → 取锁 → 调方法 |

另外 `sentence_flush()` / `sentence_tick()` 已改为需要传入 `&mut DecoderSession`，测试没跟上；已补 `flush()` / `tick()` 两个辅助函数（先 clone `Arc` 再取锁，避免 `&mut sess` 借用冲突）。

> **为什么这件事重要**：`--all-targets` 失败意味着 `cargo test` 整体不可用、CI 无法建门禁。任何一个"顺手重构"都可能让测试悄悄失去编译能力，正是这次的情况。

### P0-2 密码保险箱条目详情端到端不可用（功能硬伤）

- 前端 `api.ts` 的 `vaultGetEntry` 原本是 `fetch(..., { method: "GET", body: JSON... })`。
- **Fetch 规范禁止 GET/HEAD 携带 body**，浏览器直接抛 `TypeError: Request with GET/HEAD method cannot have body`；`VaultPage.tsx` 的 `openDetail` 把这个异常 catch 成错误提示，结果是**点条目永远只看到报错**。
- 而后端两跳（`ime-settings/src/httpd.rs` → `src/http_server.rs`）都只从 body 取参数，query 被直接丢弃。

修复链路（不破坏既有 body 调用方，安卓/脚本仍可用）：

1. `src/httpd.rs`：新增 `url_decode` / `hex_val` / `query_param`（百分号解码按 UTF-8，`+`→空格）；新增 `proxy_vault_raw(method, path, body)`，`proxy_vault` 退化为"读 body 再转调"。
2. `src/httpd.rs:734`：`GET /api/vault/entry` 从 query 取 `group_path`（JSON 数组字符串）与 `title`，**重新序列化**后再转发，保证转给 ime-core 的一定是合法 JSON。
3. `frontend/src/lib/api.ts`：改为 `?group_path=<encodeURIComponent(JSON)>&title=<encodeURIComponent(title)>`，并在注释里写明"GET 不能带 body"的原因，防止下次又改回去。

### P1-1 前端 `request()` 对非 JSON 响应直接炸

原实现 `await res.json()`：后端返回空 body、404 页面、代理超时时会抛 `Unexpected end of JSON input` —— 用户看到的是一句无意义的英文。改为先 `res.text()`，再在 try/catch 里 `JSON.parse`，失败时给 `后端返回异常（HTTP <code>）`。同时保留 `{ok, data, error}` 的判定逻辑。

### P1-2 「跟随系统」主题切换不即时生效

`AppearancePage` 调 `onThemeChange(m)` 只做了 CSS class 切换，`App` 里的 `state.theme_mode` 仍是旧值，导致监听 `prefers-color-scheme` 的 effect 判断失准（要重开设置页才生效）。已改为 `setState(s => ({...s, theme_mode: m}))`。

### P1-3 本地 HTTP 接口的信任边界写错了（安全）

**证据**：`src/http_server.rs` 绑 `0.0.0.0`，响应头固定 `Access-Control-Allow-Origin: *`；`is_local` 只判断 `src_ip`。

**问题**：浏览器访问 `127.0.0.1` 时 `src_ip` 也是 `127.0.0.1`，所以"仅本机可用"这层保护对网页**完全无效**；再叠加 `ACAO: *`，任意网页都能**读取**响应。可达端点里包括：

- `GET /vault/entries`、`POST /vault/unlock` —— 保险箱条目标题枚举 + 在线口令爆破（错误信息可区分）
- `POST /config` —— 改写 RIME 配置并触发重新部署
- `GET /config` —— 泄漏本机配置与数据目录

**修复**：在 `handle_request` 最前面加 Origin 闸门（`origin_is_local`）。浏览器发起跨源请求必带 `Origin`，而原生调用方（curl / 设置程序代理 / Linux 面板 / 安卓 JNI）都不带，因此**只拦网页、不误伤任何现有客户端**。`Origin: null`（file:// 页面、沙箱 iframe）一并拒绝；host 必须**整体等于** `127.0.0.1` / `localhost` / `[::1]`，`127.0.0.1.evil.com` 这类前缀伪装过不去。

**验证**（`cargo test -p ime-core --lib origin_guard`）：

```
test http_server::origin_guard_tests::missing_origin_is_allowed ... ok
test http_server::origin_guard_tests::local_origins_are_allowed ... ok
test http_server::origin_guard_tests::foreign_origins_are_rejected ... ok
test result: ok. 3 passed; 0 failed
```

> 引擎侧（`src/decoder/*`）不受影响：该服务只承载同步/配置/保险箱/重排接口，正文路径不碰它。

### P2-1 一次 panic 就能把输入法永久打死

**证据**：全仓 139 处 `.lock().unwrap()`（`ime-win/src/lib.rs` 31、`ime-android/src/decoder_jni.rs` 33、`ime-linux/src/lib.rs` 31、`sync.rs` 22 等）。

**机理**：任何持锁 panic → Mutex 进入 poison → 之后**每一次按键**都在 `lock().unwrap()` 处 panic → 输入法假死，只能结束宿主进程。对一个要挂进所有应用的 TSF DLL 来说，这是最不该有的失败模式。

**修复**：统一改为 `.lock().unwrap_or_else(|e| e.into_inner())`（139 处，按字节替换、保留原编码与行尾），poison 后降级继续工作。

> 取舍说明：`into_inner()` 拿到的是"可能半更新"的状态，但对输入法而言"还能打字"优于"彻底不动"。真正该做的是 P0-A 的 panic 边界（下一节）。

### P3-1 clippy 两条 deny 级 lint（顺手清掉，让 clippy 可做门禁）

| 位置 | 问题 | 处理 |
|---|---|---|
| `src/decoder/handwriting.rs:421` | `const D2: f32 = 1.414_213_5;` 命中 `approx_constant`（deny） | 改 `std::f32::consts::SQRT_2`（数值等价） |
| `src/decoder/handwriting.rs:566` | `for _ in 0..GRAD_BLUR`（当前常量 0）命中 `reversed_empty_ranges`（deny） | 加 `#[allow]` + 注释说明这是**离线调参开关的刻意早退**，不是笔误 |

### P3-2 其他小项

- `src/ffi.rs`：删除 `impl Default for RimeApi { mem::zeroed() }` —— 结构体全是 `extern "C" fn` 指针，函数指针**不允许零值**，这是明确的 UB（rustc `invalid_value` 警告的根因）。该 `Default` 全仓无调用方，删除并留注释说明正确做法（用 `RimeApi` 真实表或 `Option<RimeApi>`）。
- `src/ai.rs`：`let request = request.clone();` 对 `&T` 调用 `clone` 只复制引用（no-op），已删并注释。
- `cargo fix` 清掉 12 条机械警告（unused mut / unused var），ime-core lib 警告 22 → 10。

---

## 三、待决策问题（按优先级，含证据与建议做法）

### P0-A `extern "C"` 边界没有任何 panic 防护（**本次审查最大的残留风险**）

- 证据：`ime-win/src/lib.rs` 613 行、32 个 `.unwrap()`、33 处 `unsafe`，`#[no_mangle] pub extern "C" fn` 直接暴露给 `DadaWithWeasel` C++ 桥；全仓仅 4 个文件用到 `catch_unwind`，**`ime-win` / `ime-android` / `ime-linux` 的导出层一个都没有**。
- 后果：Rust 在 `extern "C"` 边界上遇到 unwind 会**直接 abort 宿主进程**。解码核里有大量切片索引与 `unwrap`，一次越界就不是"输入法出错"，而是**正在打字的那个程序整个崩掉**。
- 建议做法（不改 ABI）：

```rust
#[no_mangle]
pub extern "C" fn dada_input_pinyin(s: *const c_char) -> *mut c_char {
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // 原函数体
    }));
    match r {
        Ok(v) => v,
        Err(_) => {
            log::error!("[dada-win] panic in dada_input_pinyin");
            std::ptr::null_mut() // 返回值类型对应的空值
        }
    }
}
```

  工作量：约 30 个导出函数，机械改造，建议**单独一个提交**，改完在实机跑一轮打字冒烟（含越界/空指针等异常输入）。

### P1-B `cargo test -p ime-core --lib`：134 通过 / **17 失败**

- 证据：`test_decode_english_from_dict` 等用例固定写死 `dadaime/dadaime-sdk/src/main/assets/decoder`，而该目录里是 `.dict` 二进制产物（`core.dict`、`tech.dict`…），`Dict::from_rime_dict_dir` 读的是 `*.dict.yaml` 源词库 → 词库近乎空，`decode_english("hel")` 只出 `["hel"]`，断言失败。
- 判断：**不是本次改动引入**（我没碰这些模块的逻辑，只改了 `SQRT_2` 等价常量与一条 `allow`）。属"测试夹具漂移"。
- 建议：把夹具路径统一到一个 helper（优先 `tools/dictgen/out`，缺失则 `eprintln!("skip")` 并返回），或改用内联小词库。**注意**：改完后这些用例的排序断言仍需按真实词库重新校准，不适合盲改。

### P2-C 仓库根 3.79 GB 运行期垃圾

- 证据：`_cef_profile_*` 111 个（约 1.8 GB）+ `_cef_junk_20261102` **1.98 GB** + `.tmp_extract` 111 MB + 根目录 `*.log/*.out/*.err`。这些都是设置程序每次启动生成的 WebView/CEF 用户目录，**不清理只增不减**。
- 已提供 `scripts/clean_workspace.ps1`（白名单式，保护 `models/`、`_dict_backup/`、`data/`，默认**只预览**）。预览结果：**210 项 / 可回收 3.79 GB**。
- 执行：`pwsh scripts/clean_workspace.ps1 -Apply`
- 另 `target/` 15 GB 属增量编译缓存，未列入脚本，需要时 `cargo clean`（之后首次编译较慢）。

### P1-D 本机没有 git 客户端

- 证据：`C:\Program Files\Git` 不存在、PATH 无 `git.exe`、无 GitHubDesktop、无 WSL；但仓库有 `.git/index`。
- 后果：**本次所有改动都未提交**，也无法 `git diff` 核对。建议先装 Git for Windows，`git status` 复核后提交；本次不建议 `git add -A`（根目录仍有大量历史遗留脚本）。

### P3-E dead_code 残留（10 条），建议逐个确认后删

`sync.rs` 的 `SelfRef` + `wrap`（自引用包装，疑似某次"信标线程持有 SyncService"方案的残留）、`device_info`、`ai.rs` 的 `bigram_score`/`word_freq_score`、`dict.rs` 的 `SUBSTR_PER_KEY`、`engine.rs` 的 `wlen`/`is_ascii_short_token`、`session.rs` 的 `word_t9_matches`/`ASSOC_NEXT_TOP`、`user_dict.rs` 的 `word_t9_digits`。
其中 `word_t9_*` / `ASSOC_NEXT_TOP` 看起来是九键联想未接线的半成品，**建议保留并加 `#[allow(dead_code)]` + 说明**，其余可删。

### P3-F 文档漂移

- README:65 写"内置默认机械键音（`data/key_tick.wav`）"，但 `data/` 里只有 3 个 `user_dict.backup*.yaml`；实际 wav 在仓库根（`key_tick.wav`，3130 B），部署时由 `packaging-win/staging/data/key_tick.wav` 提供。且 `.gitignore` 有 `/data/` 整目录忽略 —— **若哪天把产品资源放进 `data/`，会静默丢失**（与 `*.bin` 那条注释里踩过的坑是同一类）。
- 建议：把产品资源与用户数据分目录（如 `assets/sounds/`），README 同步路径。

### P3-G 巨型文件（维护性）

`src/decoder/engine.rs` **5666 行**、`tsf_proto.rs` 2908 行、`session.rs` 2517 行、`sync.rs` 1377 行。单文件承担"引擎 + 打分 + 切分 + 联想"多职责，重构风险高但收益也高。建议**不整体重构**，只在下次改相关功能时按职责顺手拆（先拆纯函数与测试）。

### P4-H 前端单包 297 KB（gzip 89.7 KB）

8 个页签全部打进首屏 bundle。本地 `rust_embed` 加载，影响很小；若要优化，按页 `React.lazy` + 动态 import 即可，属可选。

---

## 四、变更清单（共 15 个文件）

| 文件 | 变更 | 需重新构建 |
|---|---|---|
| `src/bin/diag_poly_check.rs` | 旧字段访问 → 取锁 | cargo |
| `src/bin/diag_phrase_digit.rs` | 同上 | cargo |
| `src/bin/dada_engine.rs` | 2 处测试用例取锁加载用户词库 | cargo |
| `tests/sentence_flow_test.rs` | 补 `flush()`/`tick()` 辅助，3 处旧 API 调用 | cargo |
| `src/http_server.rs` | Origin 跨站闸门 + 3 个单测 | cargo |
| `src/ffi.rs` | 删除 UB 的 `Default` 实现 | cargo |
| `src/ai.rs` | 去掉 no-op clone | cargo |
| `src/decoder/handwriting.rs` | `SQRT_2` + 调参开关 `allow` | cargo |
| `src/sync.rs`、`src/main.rs`、`src/bin/dada_engine.rs` | `.lock().unwrap()` → poison 安全（139 处） | cargo |
| `ime-win/src/lib.rs`、`ime-linux/src/lib.rs`、`ime-android/src/decoder_jni.rs`、`ime-android/src/lib.rs` | 同上 | cargo |
| `ime-settings/src/httpd.rs` | `url_decode`/`query_param`/`proxy_vault_raw` + 保险箱 GET 路由 | cargo |
| `ime-settings/frontend/src/lib/api.ts` | `request()` 容错 + `vaultGetEntry` 走 query | `npm run build`（已执行） |
| `ime-settings/frontend/src/App.tsx` | 主题 mode 回写 state | `npm run build`（已执行） |
| `.gitignore` | 根目录非下划线遗留物点名忽略 | — |
| `scripts/clean_workspace.ps1` | **新增**，磁盘清理（默认预览） | — |

> `ime-settings` 的 `dist/` 已重新构建（`index-CJn6hAKG.js` 297 KB）。要把它打进 exe，需再执行 `cargo build --release --manifest-path ime-settings\Cargo.toml`。

---

## 五、回归验证（建议按序执行）

```powershell
$env:PATH = "$env:USERPROFILE\.cargo\bin;$env:PATH"   # 本机 cargo 不在 PATH

# 1) 全量类型检查（含所有诊断 bin 与测试）
cargo check --workspace --all-targets               # 期望 EXIT 0

# 2) lint 门禁（现在是 0 条 deny 级错误）
cargo clippy -p ime-core --lib                      # 期望 EXIT 0

# 3) 本次新增的安全单测
cargo test -p ime-core --lib origin_guard           # 期望 3 passed

# 4) 设置程序（含前端嵌入）
cd ime-settings\frontend; npm run build
cd ..; cargo check --manifest-path Cargo.toml

# 5) 磁盘清理预览
pwsh scripts\clean_workspace.ps1
```

**手工冒烟（这次没法替你做，必须在实机做）**

1. Windows：装 DLL 后在记事本/浏览器/VS Code 各打一段中文，重点验**多窗口同时输入**（`dec` 改共享 Mutex 后最怕的串扰）。
2. 设置程序：外观页切"跟随系统"→ 改系统深色模式，确认立即生效（本次修的就是这里）。
3. 密码保险箱：解锁 → 点条目 → **详情能正常打开**（本次修的硬伤，之前必报错）。
4. 保险箱安全回归：在浏览器控制台对 `http://127.0.0.1:<core_port>/vault/status` 发 `fetch`，应被 403（跨源）；设置界面自身功能不受影响。
5. Android：九键/双拼打几个常用词，确认 poison 改造没影响按键路径。

---

## 六、本次没有做的事（明确的边界）

- **没有在实机跑通 TSF / 安卓真机**：本机是开发机，所有结论来自编译、静态分析、单元测试与源码推演；P0-A（FFI panic 防护）与手工冒烟项留给你在执行真实构建后验证。
- **没有删除磁盘上的 3.79 GB 垃圾**：只给了白名单脚本 + 预览结果。删除不可逆，留一键给你确认。
- **没有提交**：本机无 git 客户端，改动全部留在工作区（详见 P1-D）。
- **没有处理 141 条 clippy 风格建议**（`sort_by_key`、显式闭包 clone、复杂类型等）：大面积改法会淹没有意义的 diff，建议单独一个"纯风格"提交，与功能改动分开。
- **没有改那 17 个失败单测的断言**：它们依赖真实词库产物的排序，需要按新词库重新校准，盲改等于把测试改成"永远通过"。

---

## 七、第二轮修复（同日追加）

### 7.1 P0 FFI panic 边界 —— 已落地

| 目标 | 导出函数数 | 结果 |
|---|---|---|
| `ime-win/src/lib.rs` | **44** 个 `extern "C"` | 全部包 `ffi_guard!` |
| `ime-android/src/decoder_jni.rs` | **50** 个 JNI `extern "system"` | 全部包 `ffi_guard!` |
| `ime-linux/src/lib.rs` | **44** 个 `extern "C"` | 全部包 `ffi_guard!` |

实现要点：

- 每个文件顶部加一个 `ffi_guard!(默认值, { 函数体 })` 宏：内部 `catch_unwind(AssertUnwindSafe(...))`，panic 时 `log::error!` 记录并用**类型安全默认值**返回（`*mut c_char`→`null_mut()`、`jstring`/`jarray`→`null_mut()`、`i32`→`0`、`()`）。
- 138 个函数体是**脚本化括号配对包装**的（不是手改），避免漏项；改完逐个 crate 编译验证。
- 已核对全部 `Cargo.toml`：**没有 `panic = "abort"`**，因此 `catch_unwind` 真实有效（若是 abort profile，这些防护会变成空操作）。

验证：`cargo check -p ime-win` / `-p ime-android` / `-p ime-linux` 均 **EXIT 0**，`cargo check --workspace --all-targets` 亦为 0。

> 行为变化：失败时返回空串/null 而不是崩溃。C++（Weasel 桥）与 Java 侧本来就把 null/空串当作"无候选"处理，属兼容降级。

### 7.2 PC 端「中文模式开 CapsLock 打不出大写英文」—— 已改代码，待你实测

**根因**（`dada-tsf/src/tsf.rs` 的 `caps_lock_on()`）：原先只读 `CAPS_LOCAL_TOGGLE` —— 一个由低级键盘钩子翻转的**按键计数奇偶开关**。钩子被系统静默摘掉（回调超过 `LowLevelHooksTimeout`）、安装失败、或 TSF 事件流与钩子双写抵消，计数就**永久失步**；失步后 `caps_lock_on()` 恒为 `false`，字母全部走组词路径，用户看到的就是"开了大写键却一个英文都打不出来"。

**修复**：改为直接读 `GetAsyncKeyState(VK_CAPITAL)` 的**最低位**——CapsLock 的全局锁存位，任何线程可读，是绝对状态而非累计量，不存在失步；同时把本地 toggle 校准回真实状态（仅作日志/兜底）。注意仍**不能**用 `GetKeyboardState`（回调线程快照陈旧，v187 已踩过）。

### 7.3 安卓端「英文自动首字母大写」—— 已改代码，待你实测

**复现（真机 2106118C，默认输入法 `com.dadashurufa.ime`）**：英文键盘输入小写 `hello`，组字串显示 `Hello`；按空格上屏，落字也是 `Hello`；换 `help` 同样得到 `Help` —— 说明不是词库数据，而是**大小写变换本身**。

**根因**（`InputModeSwitcher.resetCharCase()`）：只重置了 `mToggleStates.modifiers` 与键帽状态，**没有同步给引擎**。引擎另有一份 `DecoderEngine.charCase`（由 `Kernel.setCharCase` 写入），它只增不减 —— 用户哪怕只点过一次 Shift，这份状态就永久停在 `META_SHIFT_ON`，之后 `applyCase()` 每次都对候选与组字串走 `titlecase` 分支，表现就是"每个英文词首字母都被自动大写，且关不掉"。

**修复**：`resetCharCase()` 里补 `Kernel.setCharCase(MASK_CASE_LOWER)`。Shift 的即时大写不受影响 —— 软键事件的 `metaState` 在 `responseKeyEvent` 构造 `KeyEvent` 时就已带上，`unicodeChar` 仍是 `A`。

### 7.4 磁盘回收 —— 已执行

```
pwsh scripts\clean_workspace.ps1 -Apply
→ 共 210 项，已删除 210 项，回收约 3884.6 MB
```

含 `_cef_junk_20261102`（1.98 GB）、111 个 `_cef_profile_*`（单目录 20–41 MB）、`.tmp_extract`（111 MB）等。`models/`、`_dict_backup/`、`data/` 全程未动。

### 7.5 git 可用性 —— 已确认

- 真正可执行的 git 在 `D:\Program Files\Git\mingw64\share\git\bin\git.exe`（**git 2.55.0.windows.3**）。Start Menu 快捷方式指向的 `git-bash.exe` / `git-cmd.exe` 是这棵"嵌套式"安装的启动器，`D:\Program Files\Git\{cmd,bin}\git.exe` 这些常规路径确实不存在。
- 工作区当前还混有**作者历史未提交改动**（`dada-tsf/*`、`Cargo.toml`、`ime-settings/src/config.rs` 等），本次修复**未提交**，建议按主题分批提交，不要 `git add -A`。

### 7.6 本轮未做

- 安卓 Kotlin 侧改动**未编译验证**（本机无 JDK/Gradle），只做了逻辑核对。
- 自动化 UI 测试按要求中止（真机已复现并定位到根因，不再跑点击流程）。
- `ime-linux` 的 `extern "C"` 防护已加，但 Linux 侧同样没有实机回归。


---

## 八、第三轮：联想交互重做 + 安卓自动大写开关 + 多端重编译（v285 / 已部署 v287）

### 8.1 PC 联想：从"独立联想窗"改为"内联进主候选"

用户反馈："联想一直占着候选 UI"，要求"取消联想单独候选窗，打开联想后打字直接在默认候选里给部分联想词，上屏后候选窗立即消失"。

改法（`src/tsf_proto.rs`，引擎侧，不动 UI 层）：

| 项 | 旧（v249 方案） | 新（v285） |
| --- | --- | --- |
| 联想时机 | 上屏后立刻算，把联想词灌进 `candidates` 并置 `association_active=true` | 组词中才算，`append_inline_association()` 追加到候选**尾部** |
| 条数 | `ASSOC_WINDOW = 12`，占满一窗 | `ASSOC_INLINE = 3`，只给几条 |
| 上屏后 | 候选窗留着，用户按 Ctrl 或等 2 秒才收 | 两处上屏分支都 `candidates.clear()` + `association_active=false`，DLL 侧 `keep_assoc = !resp.candidates.is_empty()` 自然为 false → 立刻收窗 |
| 标记 | `"联"`（选中即追加） | 沿用 `"联"`，语义不变（不重算拼音、不进自学习） |

细节：

- 联想结果按"上一段上屏文本"缓存（`inline_assoc_for` / `inline_assoc_list`），键入期间不重复做全词库扫描，避免热路径变慢。
- 只在中文拼音态给联想（`schema ∈ {0,1}` 且 `input_lang == "zh"`），英文/多语言直输不会被塞中文词。
- `refill_association()` 保留并标 `#[allow(dead_code)]`，需要时能一键切回旧方案。
- 验证：`cargo check -p ime-core --lib` EXIT 0；`cargo build --release -p ime-win -p dada-tsf` EXIT 0。

### 8.2 安卓：英文首字母自动大写 → 功能开关（默认关）

- `dadaime-sdk/src/main/res/values/strings.xml`：新增 `abc_auto_capitalize`「英文首字母自动大写」。
- `prefs/AppPrefs.kt`：新增 `abcAutoCapitalize = switch(R.string.abc_auto_capitalize, "abc_auto_capitalize_enable", false)`（**默认 false**），落在「英文输入」分类下，设置页由 AppPrefs 自动生成，无需手写布局。
- `DecoderEngine.applyCase()`：先算 `autoCap`（英文模式 + 有 enBuffer + 开关为真），开关关闭时 `charCase==0` 保持原样输出（全小写）；开启时复用 titlecase 分支。`isAutoCapEnabled()` 用 `runCatching{...}.getOrDefault(false)`，读不到一律按关闭。
- 编译验证：`:app:assembleDebug` BUILD SUCCESSFUL（Kotlin 全量编译通过）。

### 8.3 多端重编译与生效

Windows：

```
cargo build --release -p ime-win -p dada-tsf          EXIT 0
cargo build --release --manifest-path ime-settings\Cargo.toml   EXIT 0
```

- `target\release\dada_tsf.dll`（4.06 MB）→ 部署为 `D:\Program Files\DadaIME\dada_tsf_v287.dll`。
- 注册表 `HKCU\Software\Classes\CLSID\{F9A5D8C2-...}\InprocServer32` 已指向 v287（per-user classes 优先于机器级）。`HKLM` 同一项仍是 v286 —— 写它需要管理员权限，本轮**未改**，不影响生效。
- 重启 explorer 后实测加载：`explorer.exe` 模块列表里已是 `dada_tsf_v287.dll`。

Android（原生库是**预编译提交在仓库里**的，Gradle 不会自动跑 cargo，必须先换 .so）：

```
$env:CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER = <NDK28>\...\aarch64-linux-android23-clang.cmd
cargo build --release -p ime-android --target aarch64-linux-android     EXIT 0
→ 覆盖 dadaime\app\src\main\jniLibs\arm64-v8a\libime_android.so（9.60 MB）
```

- 只打包 `arm64-v8a`（`abiFilters 'arm64-v8a'`，minSdk 23），`.cargo/config.toml` 已有 16KB page 对齐的 rustflags。
- Gradle 构建踩坑：`dadaime-sdk` 的 build 脚本会调用 `git` 取版本号，`git` 不在 PATH 时报 `Cannot run program "git": CreateProcess error=2`，整包构建直接失败。把 `D:\Program Files\Git\mingw64\share\git\bin` 加进 PATH 即可。
- 产物：`dadaime\app\build\outputs\apk\debug\dadashurufa-ime_11160801_debug.apk`（26.88 MB），`BUILD SUCCESSFUL in 1m 45s`。
- 已 `adb install -r` 到设备 `21828095`（Xiaomi 2106118C）：`Success`。

### 8.4 本轮未做 / 边界

- 未做真机交互验收（用户明确表示"你只需要修复，我来测试"）：联想新交互、安卓开关的实际手感由用户确认。
- 旧的 17 个失败单测断言未改（夹具漂移，需先修测试夹具）。
- `HKLM` 的 InprocServer32 仍指 v286；若要机器级全用户生效，需以管理员执行一次注册。
- 安卓只出了 `arm64-v8a`；`armv7/x86_64` 的 .so 本仓库本来就没有（设备与分发目标都是 arm64）。
### 8.5 修正记录（用户反馈"仍有单独联想候选 UI"之后）

两处真问题，都是 8.1 那版没落到位的原因：

1. **只换了 TSF 壳，没换引擎进程。** 候选/联想的逻辑跑在 `dada_engine.exe`（TSF 用 TCP 5557 请求它），`cargo build -p ime-win -p dada-tsf` 不含引擎。部署 v287 DLL 时，`D:\Program Files\DadaIME\dada_engine.exe` 仍是 **11/13 的旧版**（进程 PID 30276 / 启动 11-13 02:36），所以旧联想行为原样保留。
   → 已 `cargo build --release --bin dada_engine`，停旧进程、替换 exe、用计划任务 `DadaIME Engine` 重启（08:17:25 启动）。

2. **联想词追加在候选列表"最末尾"，超出回传窗口。** `build_response_inner` 只回传 `page_size * 5` 条（PageSize=9 → 45 条），而单字母候选常有 45 条 —— 追加到末尾的联想词落在窗口外，DLL 收不到，表现就是"联想开着却一个联想词也没有"。
   → 改为插在**第 1 页最后一行**：`insert_at = page_size - ASSOC_INLINE`（9-3=6），代价只是把第 1 页末三位的低概率候选顺延到第 2 页。

协议级实测（自写 TCP 客户端走 `0x44414441` 帧，sid 非 0）：

```
COMMIT=显示 candAfterCommit=0 assoc=False        ← 上屏后候选为空，窗立即收起
AFTER_TYPING_X cand=45
  [6] 了   [7] 位置   [8] 删除                   ← 联想词已并入第 1 页末三位
```

注：DLL 侧 `comments` 只透传「译」标记，所以「联」标记不上屏（不影响选择语义 —— 选中带「联」标记的项走"追加不重算"分支）。若之后想让联想词在 UI 上有区分度，需要单独放行「联」标记。

另：`sid=0` 是游戏通道，`association_enabled` 恒为 false（v229 定案），用 sid=0 探测联想会一直看到空，属正常。
---

## 九、第四轮：联想带上文词 + CapsLock 强制英文 + 液态玻璃统一 UI（v287）

### 9.1 联想候选带「上文词」前缀（PC）

用户原话：*"联想词前边应该增加上（刚才）输入的词，比如打了 wo，联想词应该类似 我知道、我希望"*。

- `append_inline_association` 生成显示串时拼上 `last_commit_text`：`我` + `知道` → 候选显示 `我知道`；若联想词本身已以上文词开头（学到了整串），不再叠加。
- 选择时**只上屏后缀**：`select_candidate_inner` 的「联」分支先 `strip_prefix(last_commit_text)`，避免正文变成「我我知道」。
- 协议实测：

```
选「显示」上屏 → COMMIT=显示 candAfter=0
接着打 x → [6] 显示了  [7] 显示位置  [8] 显示删除
选第 6 项 → commit=了   （只追加后缀，正文不会重复「显示」）
```

### 9.2 CapsLock：强制英文态 + 立即收候选窗（PC）

- 原有 CapsLock 分支是"直通系统"，**不发请求给引擎** ⇒ 引擎不回 `candidates=[]`，窗口收不到隐藏指令，于是"开了大写键、停手之后旧联想窗还挂着"。
- 现在该分支里：清组词 → `force_hide_cand()`（新增，调 `CandidateWindow::hide_now()`）→ `Reset` 让引擎丢掉残留候选，字母仍直通系统输出**大写英文**。
- 判定仍用 `GetAsyncKeyState(VK_CAPITAL)`（v286 修的根因，不看本地奇偶计数），所以"持续保持大写状态"不依赖钩子是否存活。

### 9.3 液态玻璃/毛玻璃 UI

**PC 候选窗**（`dada-tsf/src/theme.rs`）：

- 背景样式 1（毛玻璃）重写为"液态玻璃"：26 条横向色带做竖向柔光渐变（顶部 +46 → 底部 +8，二次曲线），顶部 1px 折光高光、底部 1px 暗边压形；不再是一块硬边灰矩形。
- 默认 `BgStyle` 由 0（纯色）改为 1；同时把用户注册表 `HKCU\...\DadaIME\BgStyle` 置 1，装完即生效。
- 设置程序本来就是同一套液态玻璃令牌（`frontend/src/index.css` 的 `--glass-*`），无需重做。

**安卓**（`dadaime-sdk`）：

- 新增 `ThemePreset.LiquidGlassDark`（浅色玻璃的深色版，同一套令牌只换透黑），并注册进 `ThemeManager.BuiltinThemes`。
- `DefaultTheme` 改为 `LiquidGlass`；`ThemePrefs` 的日夜默认主题改为 `LiquidGlass` / `LiquidGlassDark`（只改默认值，用户已选过的主题不受影响）。
- `ImeService.applyGlassWindow()`：API 31+ 给键盘窗口开 `FLAG_BLUR_BEHIND` + `blurBehindRadius=24dp`（真毛玻璃）；非玻璃主题清零，避免实色主题被抹成雾。主题切换时同步刷新。
- 顺手修掉一个隐藏 bug：`this.window as Window` 强转必然 ClassCastException（`InputMethodService.window` 是 `SoftInputWindow`，要再取一层 `.window`），一直被 `catch` 吞掉 —— 也就是说 `FLAG_NOT_TOUCH_MODAL` **从来没生效过**。现在改成 `this.window?.window`。

### 9.4 安卓设置项重新归类

- 「键盘」分组由 14 项平铺改为三组：**键盘外观**（候选字号、按键气泡）/ **按键行为**（长按、双击输入、助记符、空格滑动光标、单手模式、半角符号、锁定英文）/ **实体键盘**（数字行、lx17 前缀、外接键盘时显示软键盘）。
- 「翻页键（实体键盘）」从「符号」分类移回「中文输入」—— 它管的是候选翻页，和符号无关。

### 9.5 构建与部署

```
cargo build --release -p dada-tsf           EXIT 0   → dada_tsf_v288.dll（HKCU 已切、explorer 已加载）
cargo build --release --bin dada_engine     EXIT 0   → 覆盖安装目录，计划任务重启
cargo build --release -p ime-android --target aarch64-linux-android   EXIT 0
gradlew :app:assembleDebug                  BUILD SUCCESSFUL → dadashurufa-ime_11160844_debug.apk（26.89 MB）
adb install -r                              Success
```

设备侧确认：`abc_auto_capitalize_enable=false`（上一轮加的开关默认关，符合"默认关闭"），主题相关键未写入 → 走新默认 `LiquidGlass/LiquidGlassDark`。

### 9.6 本轮未做 / 待用户验收

- 联想前缀、CapsLock、玻璃观感都需要**真机/实机肉眼验收**（本轮只做了协议级与编译级验证）。
- 跨窗模糊依赖 ROM 支持：部分机型关闭了系统级 blur，此时 `blurBehindRadius` 被静默忽略，观感退化为半透明色块（不会报错）。
- 设置程序与 PC 候选窗已统一到玻璃语言，但**配色令牌仍各管一套**（PC 走注册表 ColorData，安卓走 ThemePreset），未做跨端同色。
---

## 十、第五轮：按真机截图定位根因（v289）

用户的四张截图 + 协议实测、API 实测把上一轮"看起来没生效"的三处全部翻了出来。**这一轮是根因修复，不是调参。**

### 10.1 CapsLock：`GetAsyncKeyState` 最低位根本不是锁定态

上一轮 `caps_lock_on()` 用 `GetAsyncKeyState(VK_CAPITAL) & 0x0001` 当 CapsLock 开关。本机实测（PowerShell + P/Invoke）：

```
before=False --按一次 CapsLock--> after=True --再按一次--> restored=**True**
```

最低位是「**自上次调用以来这个键有没有被按过**」的一次性锁存，读一次就清。所以：

- 第一键读 true → 字母直通，输出大写 `N`（用户截图里的首字母大写）；
- 第二键读 false → 后续字母全部落回组词路径（截图里 `N` 后面跟着拼音候选）。

用户报障「开了大写键只有首字母大写」= 这条锁存语义的直接结果，与钩子、TSF 事件流都无关。

修法：`CAPS_HOOK_OK` 为真时**只信 `CAPS_LOCAL_TOGGLE`**（钩子每次 CapsLock 按下翻一次，单调、不会被读取清掉）；钩子缺失时才用 `GetKeyState(VK_CAPITAL) & 1` 兜底。彻底不再碰 `GetAsyncKeyState` 的最低位。

### 10.2 删掉拼音后候选窗残留：`hide()` 的"组词中不收"策略

`clear_composition()` 里调的是 `CandidateWindow::hide()`，而 v251 给 `hide()` 加了一条策略：**`state.composing == true` 时保留窗口**（为了兼容微信/Electron 每敲一段就 EndComposition）。退格删空拼音正好走 `clear_composition`，此时窗口状态还停在上一键（`preedit="n"`、`composing=true`）→ 判定"组词中，不收" → 一屏 `n` 的候选（你/呢/能/那/年…）僵在原地，正文里已经没有拼音。截图 2 就是这个状态。

修法：`clear_composition` 改用**硬隐藏**——先把窗口状态里的 `composing`/`candidates`/`visible` 清掉，再 `hide_now()`。

引擎侧复测（协议直连，sid 非 0）：

```
n  -> composing=true  preedit="n"  cand=48
i  -> composing=true  preedit="ni" cand=48
BS -> composing=true  preedit="n"  cand=48
BS -> composing=false preedit=""   cand=0  show=false   ← 正确收窗
```

### 10.3 联想拆成「两段来源」

用户原话："我们要联想的是两部分，一部分是当前输入框中已经输入部分的后续延伸，还有一部分是当前输入的延伸"。

上一版只有前者（`associate(last_commit)`），所以打 `ni` 时尾部挂的是「了但是/了吗/了啊」，全是上文「了」的延续 —— 和正在打的 `ni` 无关。

新增 `DecoderSession::words_starting_with(head, limit)`：以当前候选首字开头、2~4 字、词频 ≥800 的**整词**（复用 `assoc_prefix_words` 的字典序索引二分，零额外内存）。插入第 1 页尾部，标记 `"延"`，选中走**整词上屏**（不是剥前缀补后缀）。

实测（sid=980，打 `ni`）：

```
0 你   1 拟   2 腻   3 尼
4 你好       ← 当前输入的延伸
5 你可以     ← 当前输入的延伸
6 泥   7 逆   8 暱 …
```

第 1 页共 48 条（page_size 9 × 5），延伸词占 4~5 位，上文联想占 6~8 位。

### 10.4 PC 候选窗：改成真·半透明（不再自绘假玻璃）

用户："候选 ui 的背景看起来有问题，不像玻璃，感觉和背面的窗口内容无关" —— 说对了：之前只是把底色画成渐变，窗口本身仍是不透明窗口，背后内容一点透不出来。

改法：窗口加 `WS_EX_LAYERED`，每次显示时按 `bg_style` 设 `SetLayeredWindowAttributes(LWA_ALPHA)`：毛玻璃 ≈82% 不透明（背后窗口内容能透出来），其余样式保持 255。

**未做**：真正的模糊（DWM acrylic / `SetWindowCompositionAttribute`）需要把整套 GDI 绘制换成 32bpp DIB + `UpdateLayeredWindow` 逐像素 alpha，风险远大于这一轮的收益，留待单独一轮处理。

### 10.5 安卓：模糊打在了全屏 IME 窗口上

用户："键盘本身看起来并没有玻璃样式，但是输入法展开后，我的手机屏幕界面变成了毛玻璃"。

根因：`FLAG_BLUR_BEHIND` 是加在 `SoftInputWindow` 上的，而它是**整屏高**的窗口（为全屏候选/提取模式准备），系统模糊的是整个窗口矩形背后的画面 = 整块屏幕；键盘只占底部一条，所以观感是"屏幕毛了、键盘没玻璃"。

修法（`ImeService.applyGlassWindow`）：
- `window.setLayout(MATCH_PARENT, WRAP_CONTENT)` —— 窗口收成键盘高度，模糊范围自然收窄到键盘背后；
- 玻璃主题把窗口底设成 `transparent`，否则主题色把模糊层盖死。

### 10.6 设置界面玻璃化（本轮的边界）

`SettingsActivity.applyGlassChrome()`：窗口底换 `bg_glass`（浅色/深色两套，跟系统日夜）、API31+ 开窗口模糊、工具栏去阴影。

**明确未做**：设置页里各个 Preference 卡片仍是 Material 默认的不透明 surface —— 那一层要逐页改 item 背景与分隔线，属于设计重构，不是这一轮能顺带的量。当前效果是"设置窗口的底色/顶栏/模糊与键盘同一套语言，卡片仍是卡片"。

### 10.7 部署

```
cargo build --release --bin dada_engine   EXIT 0 → 覆盖安装目录，计划任务重启（PID 64768）
cargo build --release -p dada-tsf         EXIT 0 → dada_tsf_v289.dll，HKCU InprocServer32 已指向它
gradlew :app:assembleDebug                BUILD SUCCESSFUL → dadashurufa-ime_11160914_debug.apk（26.89MB）
adb install -r                            Success
```

**关键提醒**：TSF DLL 是**按进程**加载的。部署前已经打开的记事本/浏览器仍持有旧 DLL —— 这就是前几轮"改完看着没变"的第二个原因。验收必须**新开一个窗口**。
---

## 十一、v290：联想一致性 + 安卓模糊范围 + 主题可编辑范围盘点

### 11.1 联想"显示≠上屏"的不一致（已修）

用户报障："打了 wo，没有空格上屏，直接按数字选了联想词，上屏后发现不一致"。

根因是 v287 那个"显示加前缀、上屏只补后缀"的设计本身：

| 候选显示 | 实际上屏 | 结果 |
|---|---|---|
| `我希望`（我=上文词，希望=联想后缀） | `希望` | 正文里已回显"我我希望"？不会 —— 但**用户看到的是"我希望"，得到的只是"希望"，视觉上就是少了一半**；而一旦上文词已经不在正文末尾（退格过、切过窗口），补出来的就是实打实的错字 |

这个前缀戏法只在**已经取消的独立联想窗**里讲得通（那时前缀本来就躺在正文里）。联想并进组词中的主候选后，候选列表里同时存在"整词"和"后缀"两种语义，用户无法区分。

v290：**组词中的联想一律显示后缀原文，显示即上屏**（`append_inline_association` 的 `prefix` 置空）。两段来源仍然保留：

- 「当前输入的延伸」→ 整词（`你好` / `你可以`），选中整词上屏；
- 「上文延伸」→ 后缀（`希望` / `但是`），选中把后缀追加上屏。

### 11.2 安卓模糊范围仍然整屏（二次修复）

v289 在 `onCreate` 里把窗口 layout 设成 `MATCH_PARENT × WRAP_CONTENT` —— 无效。原因：`InputMethodService` **每次展示窗口都会按系统策略重设一次** Window 的 layout，`onCreate` 里设的值被覆盖回去，`FLAG_BLUR_BEHIND` 依旧作用在整屏高的窗口上。

v290 改成在 `onWindowShown()` 与 `onStartInputView()` 末尾各补一次 `applyGlassWindow()`，让收缩发生在系统重设之后。

> 仍未验证：真机观感。若某些 ROM 的 IME 窗口强制全屏（`SoftInputWindow` 的 LayoutParams 由系统侧决定），窗口级模糊就无法只覆盖键盘 —— 那种机型只能退回"键盘自身半透明、不做背景模糊"。这一点需要真机确认后决定是否加开关。

### 11.3 主题可编辑范围盘点（回应"主题中心要管整个应用的 UI"）

现状是**四套 token 各自为政**，这是"改了键盘、设置页没变"的根本原因：

| 端 / 界面 | 主题来源 | 可控 token | 未接入（缺口） |
|---|---|---|---|
| PC 候选窗（`dada-tsf/src/theme.rs`） | `HKCU\...\DadaIME` 的 `ColorScheme` + `BgStyle` 等 | 文字色、高亮底色/文字色、背景样式 4 档（0 纯色/1 毛玻璃/2 流光/3 星点）、圆角、边框、阴影、字号、每页候选数、横/竖排、玻璃整体不透明度（v289 新增） | 无模糊半径 token；不读设置程序的 `--glass-*` 变量 |
| PC 设置程序（`ime-settings/frontend`） | CSS 变量 `--glass-tint / --glass-a-top / --glass-edge / --glass-blur` + 配色预设 | 玻璃色、光斑、描边、模糊强度、强调色 | 与候选窗不共享同一份色值（各写一份） |
| 安卓键盘（`ThemePreset` / `ThemeManager`） | `light_mode_theme` / `dark_mode_theme`（跟随系统日夜） | `barColor`、`keyboardColor`、`keyBackgroundColor`、`keyTextColor`、`accentKeyBackgroundColor`、`accentKeyTextColor`、`keyPressHighlightColor`、`popupBackgroundColor`、`functionKeyBackgroundColor`、`functionKeyPressHighlightColor`、`isDark` | 无"模糊半径/玻璃浓度"字段，玻璃与否靠**主题名是否以 LiquidGlass 开头**判断（约定，不是 token） |
| 安卓设置页（`SettingsActivity`） | **v290 起**跟随当前键盘主题 | 窗口/根布局底色 = 主题 `keyboardColor` 上下偏移组成的渐变；顶栏透明；API31+ 窗口模糊 | Preference 卡片、分隔线、图标色、开关/标题文字色仍是 Material 默认 |

**结论（设计口径）**：主题中心应当是**单一数据源**，四端都从它取色；当前只做到"安卓设置页跟主题走、PC 两端各自成体系"。要真正"主题中心管所有 UI"，下一步该做的是：

1. 抽一层 **主题 spec 文件**（YAML/JSON），字段 = 上表 token 的超集（含 `glass: {enabled, tint, alpha, blurRadius}`）；
2. PC 候选窗与设置程序都从这份 spec 生成（设置程序读注册表里的 spec 路径）；
3. 安卓 `ThemePreset` 增加 `glass` 字段，`applyGlassWindow` 不再看主题名，而是读 `theme.glass.enabled/radius`；
4. 安卓设置页把 `Material` 的 `colorSurface / colorSurfaceVariant / colorPrimary` 映射到主题 token，卡片才真正玻璃化。

本轮把 (2)(3)(4) 的前置条件（token 清单 + 设置页跟主题）落地了，spec 文件本身未做。
### 11.4 v291：安卓模糊"彻底解决"= 不再申请窗口模糊

用户第三次实测："点击输入框后下方弹出输入法，但是输入法上方区域整个都模糊了"。

结论：**这不是参数没调对，是这条路不支持**。API 31 的 `FLAG_BLUR_BEHIND` 是**窗口级**模糊 —— 半径为整个窗口矩形。IME 的软键盘窗口（`SoftInputWindow`）由系统按整屏创建，无论 `setLayout(WRAP_CONTENT)`、无论把上方背景设置成透明，模糊都会盖满整屏：透明区域露出的是"被系统模糊过的背后画面"，看起来就是"键盘上方的屏幕毛了、键盘本身没玻璃"。

v291 的彻底方案：

1. **移除 IME 窗口的 `FLAG_BLUR_BEHIND`**（同时把 `blurBehindRadius` 归零，清掉从 v289/v290 升级来的残留）；
2. 玻璃观感全部交给**主题 token**：键盘底、键帽、候选条本身就是半透明色 —— 透出身后的应用内容，范围就是键盘自己那块；
3. 窗口底设 transparent，避免系统窗口底色盖住主题色。

代价说清楚：这样是"半透明玻璃"而不是"模糊玻璃"。安卓的输入法窗口拿不到键盘区域的背后画面（要做到真模糊只能上 `MediaProjection` 截屏，需要录屏授权，对输入法不可接受）。

### 11.5 v291：玻璃参数进主题框架

| 改动 | 位置 | 说明 |
|---|---|---|
| `Theme.glass` / `Theme.glassAlpha` | 安卓 `data/theme/Theme.kt` | 「是否玻璃」不再看主题名（v289/v290 是 `name.startsWith("LiquidGlass")`，纯约定），改为**从主题自己的 token 推导**：键盘底色 alpha < 0xE0 即玻璃。自定义主题只要把底色设成半透明就自动获得玻璃行为 |
| `GlassAlpha` 注册表项 | PC `dada-tsf/src/config.rs` | 毛玻璃浓度（120~255，默认 210）从注册表/主题配置读，**不再是 `cand_window.rs` 里的字面量 210** |
| `applyGlassWindow()` | 安卓 `ImeService.kt` | 只做"清模糊 + 按 `theme.glass` 设窗口底"，不再猜窗口尺寸 |

这两个值就是"主题中心"的统一入口：设置程序改 `GlassAlpha`/`ColorData`，候选窗立即跟着变；安卓换主题，键盘与窗口行为一起变。
### 11.6 v292：设置页偏好行纳入主题（"设置界面也算可编辑 UI"）

v290/v291 只换了设置页外壳，卡片还是 Material 的不透明白块 —— 用户看到的仍是"外壳变了、内容没变"。

v292 的做法（安卓）：

- `SettingsActivity` 注册 `FragmentManager.FragmentLifecycleCallbacks`（递归子 Fragment），等每个 `PreferenceFragmentCompat` 的 `RecyclerView` 出来，调 `hookList()`；
- `hookList()`：列表自身底透明（否则盖住窗口玻璃）；给 `addOnChildAttachStateChangeListener` 挂行级样式，**复用时新挂上来的行也会重刷**，不会出现"滚一下玻璃没了"；
- `styleRow()`：行卡 = `GradientDrawable`（圆角 16dp + 1dp 描边 + alpha 0x42 的半透明底），颜色 **全部取自当前主题** `keyboardColor` / `keyTextColor`，不取 Material 默认色；标题/摘要文字色也跟主题走；
- 换主题 → `ThemeManager` 回调里 `refreshGlass()` 重铺窗口底并逐行重刷。

实色主题下不铺玻璃卡（`theme.glass == false` 时清背景，交回 Material），避免把实色主题也弄成半透明。

实测（真机 21828095）：一级设置页与「输入设置」子页的行都变成了半透明圆角卡，开关/图标/文字正常，导航与滚动正常。
### 11.7 v293：PC 设置程序并入主题中心（同一份 token，不再是两套）

问题不在"设置程序没玻璃"（它有 CSS 玻璃），而在**它的玻璃参数是写死在 `index.css` 里的**：
`--glass-tint / --glass-a-top / --glass-a-bot / --glass-blur` 全是常量，而候选窗读的是注册表
`ColorData` + `BgStyle` + `GlassAlpha` —— 同一个主题，两套数据源。

**做法**

1. 后端（`ime-settings/src/config.rs`）新增 `theme_tokens()`：
   - 底色/文字色/强调色 **直接解析注册表 `ColorData`**（`key=0xAARRGGBB;…`，取后 6 位 RGB）——
     这份就是候选窗 `dada-tsf` 解析的同一份，不再从 `weasel.yaml` 的预设里取（本机 yaml 里没有可用方案，取到的是空值，实测 `{"colors":{}}`，所以这条必须走 ColorData）；
   - `bg_style` / `glass_alpha` 也一并导出；
   - `bg_style()` 的默认值从 0 改成 1，与候选窗一致（同一个注册表值两套默认 = 双源）。
2. 新增 `GET /api/theme` 导出 token；`PUT /api/glassalpha` 让**玻璃浓度可编辑**（写 `GlassAlpha`）。
3. 前端 `lib/themeTokens.ts`：启动时拉一次，把值灌进 `:root` 的 CSS 变量（`--glass-tint`、
   `--glass-a-top/bot`、`--glass-blur`、`--glass-edge`、`--primary`）；主题/背景样式变化时重拉。
4. 设置页「候选窗背景样式」卡片里加**玻璃浓度滑块**（120~255），拖动即时预览、松手落盘。

**踩到的坑（重要）**：第一版把候选窗的**深色**方案底色直接灌进**浅色**设置页，实测发灰发绿、字看不清。
原因是"设置程序明暗（浅色/深色/跟随系统）"和"候选窗配色方案"是两条独立的轴。
最终规则：**明暗一致时共享色相；不一致时只共享玻璃的物理参数（浓度/模糊）**，底色交回本页自己的明暗规范。

**验证**

- `GET /api/theme` → `{"scheme":"dada_wechat","bg_style":1,"glass_alpha":210,"back":"#1A1D24","text":"#C8CCD4","accent":"#F28C28","colors":{…16 项}}`（走了真实 ColorData，不再是空 map）；
- `PUT /api/glassalpha {"glass_alpha":180}` → 注册表 `GlassAlpha` 读回 180，`/api/state` 读回 180，恢复 210 正常；
- 截图确认设置窗口布局与玻璃正常（浅色模式下未串入深色主题色）。
### 11.8 v294：配色方案列表消失 / 品牌方案点不动

用户报障："纯色主题之前的那些主题样式怎么都不见了"（截图里只剩 纯色/毛玻璃/流光/星点 四个按钮，下面的「配色方案」列表整块没了）。

**根因**：设置程序的配色方案列表来自 `<安装目录>\data\weasel.yaml` 的 `preset_color_schemes`。
该文件在本次部署里被覆盖掉了（`D:\Program Files\DadaIME\data` 目录被整体替换，`weasel.yaml` 不在新目录里），
于是 `color_scheme_data()` 解析出 0 条 → 列表空 → 界面不渲染。`/api/schemes` 当时实测 `COUNT=0`。

**修法**

1. **恢复数据**：从 git 历史（`f9f3b30^:rime-ice/weasel.yaml`）取回该文件，放回 `data\weasel.yaml`（27 KB，38 套方案：远山/Nord、碧水/Aqua、墨池/Ink…）。
2. **自愈兜底**（代码）：yaml 缺失或当前方案 id 不存在时，用注册表 `ColorData` 合成一条「当前配色（本机）」，列表不会再整块消失。
3. **补品牌内置配色**：`color_schemes()` 一直把 `dada_sougou / dada_wechat / dada_dark` 排在列表最前，但 `resolve_color_data()` 只读 yaml、yaml 里没有这三个 id → **选中它们是空数据、点了没反应**（历史遗留死项）。现在代码里内置了这三套真实 16 色配色（`builtin_scheme()`）：`dada_wechat` 用注册表现有值（#1A1D24 / #C8CCD4 / 高亮 #F28C28），另两套是浅色品牌风与极夜深色风。

**验证**

- `/api/schemes`：`COUNT=41`，前三为 `dada_sougou(#F7F8FA 浅色) / dada_wechat(#1A1D24) / dada_dark`，其后是 38 套 yaml 方案；
- `/api/state`：`CUR=dada_wechat`（不再回退成 dada_local）；
- `PUT /api/appearance {"color_scheme":"dada_dark"}` → 注册表 `ColorData` 立即变成 `text_color=0xffE4E6EB;…`，`ColorScheme=dada_dark`；再切回 `dada_wechat` 正常。

**遗留提醒（许可）**：`weasel.yaml` 属于此前被 `f9f3b30`（"把 weasel/ 与 rime-ice/ 的 GPL 对照源从仓库彻底删除"）移除的 GPL 来源。本次只把它放回**安装目录的运行数据**、没有重新纳入仓库。若产品层面也不想分发它，需要改用自研预设集（品牌三套已在代码里，可再补若干），届时列表只剩内置方案。
### 11.9 v295→v301：对照源彻底删除 + 自研预设集 + 流光/星点真正做出来

**一、GPL 对照源彻底删除（按用户决定）**

- 删除 `D:\Program Files\DadaIME\data\weasel.yaml`（27022B，38 套来自 rime-ice 的方案）。产品不再分发、不再依赖这份 GPL 对照源。
- 代码里保留了"读 yaml"的分支（只是为了兼容老用户手里可能还有的文件），但**没有 yaml 也能正常工作**：配色列表改由自研预设集提供。
- 自研预设集扩到 7 套（全部硬编码在 `ime-settings/src/config.rs` 的 `builtin_scheme()`，随程序分发）：

  | id | 名称 | 底色 | 高亮 |
  |---|---|---|---|
  | `dada_wechat` | 哒哒·微信风 | #1A1D24（深） | #F28C28 |
  | `dada_sougou` | 哒哒·搜狗风 | #F7F8FA（浅） | #2F7CF6 |
  | `dada_light` | 哒哒·晴空 | #F4F6F9（浅） | #7FB2FF |
  | `dada_warm` | 哒哒·暖沙 | #F6EEE1（浅暖） | #C98A3C |
  | `dada_sakura` | 哒哒·樱粉 | #FBF0F3（浅粉） | #E86A93 |
  | `dada_dark` | 哒哒·极夜 | #101114（极深） | #5B8CFF |
  | `dada_ink` | 哒哒·墨玉 | #191E21（墨绿黑） | #3FB6A8 |

- 顺序走 `BUILTIN_SCHEME_IDS`，`color_scheme_names()` 也从代码定义取名字（不再显示成 id）。
- 实测（yaml 已删除）：`/api/state` 的 `color_schemes` = 7，`color_scheme_names` = 哒哒·微信风/搜狗风/晴空/暖沙/樱粉/极夜/墨玉；
  `PUT /api/appearance {"color_scheme":"dada_ink"}` 正确落盘 `ColorData`（`back_color=#191E21`）。

**二、流光/星点重做（原来"效果不好"的两个真正原因）**

1. **没有动画节拍**：`paint_surface` 每帧都按 `now_ms()` 算位置，但窗口只在内容变化时才重绘 → 画面永远停在进入那一刻，看起来就是"一块静止的色斑"。
   修法：`cand_window.rs` 新增 `ANIM_TIMER(0x5ADC)` + `ANIM_MS=33`（30fps），`WM_UPDATE` 里按 `bg_style∈{2,3}` 启动/停掉；`WM_TIMER` 的 ANIM 分支只投 `InvalidateRect`；窗口不可见时自停（不空转烧 CPU）。
2. **画法太糙**：流光原来是一条 36px 硬边矩形横移，星点是 16 个 3×3 实心方块。
   - 流光改成"一盏光在窗面上滑过"：底色竖向渐变 + 极慢明暗呼吸（±3 级、4.8s），光斑用 **6×4px 网格**铺，横向 cos 衰减 × 纵向 cos 衰减，两个方向都收到 0 → 边缘是糊的；光色取主题高亮色再往白提 82%（纯用高亮色在深底上混出来是脏褐色）；周期 5.2s 扫一遍。
   - 星点改成：深空渐变底 + 按面积定量（每 700px² 一颗，36~200 颗）的星，每颗有确定性伪随机的相位/频率（`hash32`）独立闪烁，`h3%5==0` 的画 2px，亮星补 4 方向十字光晕，整体按不同速度缓慢上浮（视差）。
3. **双缓冲**：动画要 30fps 重绘，直接画到窗口 DC 会闪。`WM_PAINT` 改为内存位图（`CreateCompatibleDC` + `CreateCompatibleBitmap`）+ 整块 `BitBlt`，`paint()` 的入参改成 client 整块矩形（原来传 `rcPaint`）。

**实测验收（pip 虚拟桌面 + 记事本，逐键按 n/i 触发候选窗）**

- 日志 `anim timer on style=2` → `anim tick first` 出现，说明节拍在跑；
- 连拍 3 帧（间隔 0.5s）像素逐点采样：光斑位置确实在移动，且从"硬边矩形"变成"中心亮、四周渐隐"的软光斑；
- 切 `BgStyle=3` 后同样连拍：星点数量、位置不变、亮度随帧变化（闪烁），不再是灰纸屑。

**关键运维事实（踩过的坑）**：本项目 TSF 实际跑在 **ctfmon / TextInputHost** 里，不是每个应用进程各自加载 DLL。
所以改完 DLL 只替换文件 + 改 CLSID 是**不生效**的（文件还被占用、旧代码还在内存里）。正确流程：先杀掉该会话的
`ctfmon` 与 `TextInputHost`（系统会自动重启它们），再复制 `dada_tsf_vNNN.dll` 并指向新的文件。本次每轮迭代都这么做，"换 DLL 没反应"的问题就是它。
### 11.10 v302：背景样式改成「三家族 + 子样式」

用户要求：候选窗背景样式只显示**三个按钮**——纯色 / 动态 / 毛玻璃；其中纯色和动态各自还有自己的具体样式。

**样式空间（注册表 BgStyle，向后兼容）**

| 值 | 家族 | 具体样式 |
|---|---|---|
| 0 | 纯色 | 标准（平涂） |
| 4 | 纯色 | 渐变（上亮下暗，无动画） |
| 2 | 动态 | 流光（30fps 光斑扫过） |
| 3 | 动态 | 星点（30fps 闪烁星空） |
| 1 | 毛玻璃 | 单款 + 玻璃浓度滑块 |

旧值 0/1/2/3 语义全部保留，所以老用户升级后看到的效果不变；只是 2/3 现在挂在"动态"下面。

**改动点**

- `ime-settings/src/config.rs`：`bg_style()` 合法区间扩到 `0..=4`，`apply_bg_style()` clamp 到 `0..=4`。
- `dada-tsf/src/config.rs`：`reg_dword("BgStyle",1) % 5`（原来是 %4，值 4 会被折回 0）。
- `dada-tsf/src/theme.rs`：新增 `4 =>` 分支（纯色·渐变，14 条横向色带，`blend(bg, -6 + 22k)`）。
- `ime-settings/frontend/src/pages/AppearancePage.tsx`：卡片 desc 改「纯色 / 动态 / 毛玻璃」；三个家族按钮常驻（点击未选中的家族会切到该家族默认样式：纯色→0、动态→2、毛玻璃→1）；选中纯色时展开「标准 / 渐变」两颗小胶囊，选中动态时展开「流光 / 星点」；玻璃浓度滑块仍然只在毛玻璃下出现。

**验证**

- `/api/bgstyle` 依次写 0/4/2/3/1 → `/api/state` 的 `bg_style` 与注册表 `BgStyle` 同步变化（0/4/2/3/1 全部接受，不再被 clamp 成 3）。
- 候选窗实拍：`BgStyle=0` 为纯平涂（无渐变无动画）、`BgStyle=4` 为上亮下暗的单向渐变、`BgStyle=3` 为星点闪烁、`BgStyle=2` 为流光扫过；四种画面互不混淆。
### 11.11 v303：安卓设置页从"一行一张卡"改成"一组一张卡"

用户附截图批评："安卓端的设置页很难看啊，卡片分离严重"。

**根因（代码层）**：`SettingsActivity.styleRow()` 给**每一行**套了一层
`InsetDrawable(16dp 圆角卡, 10dp, 3dp, 10dp, 3dp)`：
每行左右各缩 10dp、上下各缩 3dp，行与行之间因此有 6dp 空隙，圆角又各自独立——
屏幕上就散成一堆互不相连的小方块；组标题行也被同样套了卡，看起来像"另一个条目"。
再加上 Material 自带的通栏分割线，整页被切成几十段。

**改法**

- 删掉行级卡片，新增 `GroupCardDecoration`（`RecyclerView.ItemDecoration`）：
  按"分组"画**一张连续玻璃卡**（左右 8dp、16dp 圆角、主题取色），组内相邻行之间画 1dp 细线。
- 分组判定**按行序**扫描 adapter：遇到 `PreferenceCategory` 就开新组。
  不能按 `Preference.parent` 判——本项目设置页把标题和条目**平铺**在同一屏
  （`ManagedPreferenceCategory.createUi` 逐条 `addPreference`），parent 全是同一个
  `PreferenceScreen`，按 parent 会把整页并成一张卡。
- 关掉 Material 的列表分割线（`f.setDivider(null)` + `dividerHeight=0`），
  否则一条通栏线会把卡从中间切断。
- 文字色仍由 `styleRow()` 按主题写入；主题切换时 `refreshGlass()` 让列表 `invalidate()` 重绘卡。

**验证**：真机截图（`v303_c.png`、`v303_input.png`）——一级页三组各一张卡，
"输入设置"子页四组（中文输入/英文输入/表情输入/符号输入）各一张卡，组标题是纯文字，
组内行连续排列，不再有独立小卡与大片留白。

### 11.11b v303：PC 设置程序对齐同一套视觉规范

- `ime-settings/frontend/src/index.css`：`.glass-card` 圆角从 `--radius-xl`(24px) 改成
  `--radius-lg`(16px)，与安卓分组卡、候选窗的 16px 一致。
- 各页容器 `space-y-6`(24px) → `space-y-4`(16px)（外观/词库/按键可视化/密码保险箱），
  卡片间距与安卓分组间距同量级，一屏不再只有两三张卡。

### 11.12 自学习词库审计（`data/user_dict.yaml` 实数据）

统计口径：按 mode 分类计数（P=全拼词条、T=九键、A=字间关联、S=跨片段搭配）。

| 表 | 条目 | 总选择次数 | 中位数 | 最大 | 只出现 1 次 | ≤2 次 | ≥10 次 |
|---|---|---|---|---|---|---|---|
| P 全拼 | 11,147 | 73,022 | 2 | 595 | 4,062 (36%) | 7,369 | 1,313 |
| T 九键 | 4,206 | 10,476 | 2 | 161 | 1,890 (45%) | 3,441 | 125 |
| A 字间关联 | 12,484 | 98,433 | 2 | 858 | 3,775 (30%) | 7,740 | 1,698 |
| S 跨片段搭配 | 5,410 | 6,067 | 1 | 18 | 5,024 (93%) | 5,301 | 7 |

其他发现：P 有 725 个键下挂了多个词（如 `youde`→有的47/又得3/宥德2/有得2/有德1，
`dada`→嗒嗒13/哒哒10/大大4/打打2），同键内排序本身是按次数降序的，这部分没问题；
另有 984 条 P 词条的词长明显超过输入音节数（`aaaa`→啊啊啊啊 这类拟声词），属于无害噪声。

**发现的两个真问题**

1. **字间关联度没有频率分辨力**。`apply_assoc_to` 原先把每条关联写成
   `USER_TIER(1e9) + count*1000`；1e9 远大于任何静态字对（词频求和，量级 1e7），
   于是"只拼过一次的偶然组合"和"用过几百次的固定搭配"得分几乎相同
   （ln 之后差 0.0003），组句打分（`engine` 里对 `dict.assoc_score` 取 ln）实际上
   分辨不出哪个组合更常用。这正是用户要的"使用频率最高的组合"的反面。
2. **联想搭配 93% 是一次性数据**。`seq` 5,410 条里 5,024 条只出现 1 次，
   按次数排序时高频前缀（我/你/的）会被一次性相邻项挤占，联想容易变成复读最近一句话。

**已实施**

- `user_dict::assoc_weight(count) = min(1e12, count² × 1e6)`：
  1 次=1e6（弱证据，低于常见静态字对，不会凭一次误拼改写组句）、
  2 次=4e6、5 次=2.5e7（与常见字对同量级）、10 次=1e8（稳定压过静态）。
  平方增长是为了在 `ln` 打分空间里仍保持可分辨差距。
- `seq_follow`：重复出现 ≥2 次的搭配先出，一次性的排后面补位。
- 单测：`test_assoc_weight_reflects_usage_count`、`test_seq_follow_prefers_repeated_pairs`
  新增；`test_apply_assoc_idempotent_on_reapply` 改为按新公式断言。
  `cargo test --release --lib user_dict` → 10 passed。

**未做（有意）**：没有按"时间衰减"改存储格式——那要给每条记录加时间戳并改同步协议，
活数据（生产用词库）迁移风险高，收益不确定；也没有删用户词条，只在排序与权重上做校正。
### 11.13 v304–v312：PC 候选窗"打字时留不住，按 - 才出现"

**现象**（用户 2026-11-16 报）：PC 端候选 UI 打字时经常不保持显示，要按一下翻页的
`-`/`=` 才出现。实测复现：Edge 地址栏打 `nihao`，拼音进了文档、引擎每键都返回 9 条
候选、日志 `cand update n=9` 正常，但屏幕上**一个候选窗都看不到**；按 `=` 走
"窗口隐藏 → 重画第一页"分支后才出现。

**日志实证（`data\dada_tsf.log`）**：
- 每次按键都有 `cand update n=9` + `caret pos (x,y) was (...)`，说明内容与定位都算出来了；
- 但窗口线程反复 `[cand thread] msg loop got WM_QUIT ... stop=true` +
  `Drop CandidateWindow hwnd=0x...` + `cand window dead -> rebuild (hwnd-destroyed)`：
  **候选窗对象被 Drop，窗口线程被 `WM_CLOSE` 杀掉**，然后下一键再重建一个。
- Chromium 系宿主（Edge/微信/CEF）每次焦点/线程切换都会让 TSF 实例
  Deactivate → Com 释放 → 实例字段里的 `CandidateWindow` 被 Drop → 窗口销毁。
  重建有 500ms 冷却，冷却期内的按键写进 state 但没有窗口可投递 → 用户看到的就是
  "打半天没有候选，按 - 才叫回来"。

**三个根因与对应修复**

1. **窗口生命周期绑在 TSF 实例上**（主因）
   `DadaTsf.cand: Mutex<Option<CandidateWindow>>` 是实例字段，宿主一 Deactivate、
   COM 一释放就 Drop → 窗口线程收到 `WM_CLOSE` 退出。
   改成**进程级单例**：`cand_window::slot()` 返回 `static Mutex<Option<CandidateWindow>>`，
   实例字段变成 `&'static` 引用。窗口从此只随 DLL 卸载消亡，与焦点切换、COM 实例生灭无关。
2. **重绘合并标志可能永久卡死**
   `update()` 先 `UPDATE_PENDING.swap(true)` 再 `PostMessageW`；若投递失败
   （hwnd 刚好销毁/队列异常），标志永远为 true，之后每次更新都只写 state 就返回，
   窗口再也不重画。加 `UPDATE_PENDING_MS` 时间戳：超过 200ms 仍 pending 视为丢消息，
   清位重投；`PostMessageW` 失败时立即清位。窗口重建发布后同步 `WM_UPDATE` 并清位。
3. **"宽限"分支会把已隐藏的窗口继续留在隐身状态**
   `WM_UPDATE` 里 `!visible && 有候选 && 非组词/非展开 && 宽限未到` 时直接 `return`，
   若窗口早先被宿主隐藏，就一直看不见。现在该分支先查 `IsWindowVisible`：
   真在屏上才保持，否则立即画回去；显示路径末尾再加一次
   `if !IsWindowVisible → ShowWindow(SW_SHOWNOACTIVATE)` 兜底。

**附带修复**：Chromium 的组词 preedit 有时由宿主托管，`resp.preedit` 短暂为空，
导致窗口把"正在组词"误判成"没在打字"，2 秒无操作计时器把正在选字的窗口收走
（实测 Edge 打完停 3 秒窗口消失）。`composing` 判据补上
`self.composition.lock().is_some()`（真有 ITfComposition 对象），组词中不再设收窗计时。

**验证（pip 虚拟桌面 · Edge 地址栏，Chromium TSF 路径）**
- `nihao`：每键候选窗持续显示，首位「你好」，停 3.4 秒仍在（`pc_idle_after3s.png`）；
- `jintiantianqi`：中途停顿 1.4 秒两次，窗口不消失，末位「今天天气」居首（`pc_stay_end.png`）；
- `woshizaiceshi` 13 键、间隔 0.45 秒：三个检查点窗口都在（`pc_keep_12.png`）；
- 上屏（按 1）后按设计收窗，再打新键立即重新出现，无需 `-`/`=`。
- 测试期间日志无 `dead -> rebuild` / `Drop CandidateWindow`（窗口不再被反复销毁）。

**部署**：`dada_tsf_v306.dll`（4,266,496 B），CLSID
`{F9A5D8C2-E8B3-4D71-9F2A-1C6B5E4D3F2A}\InprocServer32` 已指向它；两个会话的
`ctfmon`/`TextInputHost` 已重启以加载新 DLL。
### 11.13a v307–v312：真正的第一因是"一机多版本 DLL"

上节把结论停在"候选窗被 Deactivate 时 Drop"。继续迭代后拿到了完整因果链，
结论要订正：**候选窗代码本身的三处修复是必要的，但用户实际感受到的
"打半天没候选、按 - 才出来"，第一因是部署层的版本分裂。**

**证据链（`D:\Program Files\DadaIME\data\dada_tsf.log`）**

1. v307 之后仍周期性出现 `[cand thread] msg loop got WM_QUIT ... stop=true`
   与 `cand window dead -> rebuild (hwnd-destroyed raw=0x…)`，约每 9–10 秒一次。
2. v308 加 `WM_DESTROY closing_by_drop=` 诊断，结果是 `closing_by_drop=false`
   ＋`stop=true` 的组合：这说明**线程不是被我们 Drop 掉的，而是被人从
   DLL 入口 `DllMain(PROCESS_DETACH)` 里统一 `shutdown_all` 杀掉的**。
3. v311 在 `DllMain` 里直接记 `DllMain DETACH (process unload)`，同一宿主
   pid 内可连续出现 4 次 detach —— 该进程确实反复卸载/加载 TSF DLL。
4. v312 修正 `pin_self_module()`：原先用函数地址做 `FROM_ADDRESS` 锚点，
   开 LTO 后可能落在跳转桩上导致 PIN 失败；改成用 `DllMain` 的**模块基址**。
   日志开始出现 `pin_self_module ok h=0x7ff…`。
5. 关键旁证：枚举 `D:\Program Files\DadaIME` 的注册信息，同一 CLSID 指向三个
   不同文件 ——
   - `HKCU\Software\Classes\CLSID\{F9A5…}\InprocServer32` → 最新版（v306/v312）
   - `HKLM\SOFTWARE\Classes\CLSID\{F9A5…}\InprocServer32` → `dada_tsf_v286.dll`
   - `HKLM\SOFTWARE\WOW6432Node\…\CLSID\{F9A5…}` → `dada_tsf_v218.dll`
6. 再用 `Get-Process … Modules` 扫描全机，**每个长驻应用加载的是不同的历史版本**：

   | 进程 | 加载的 DLL |
   |---|---|
   | Doubao / LM Studio / Qoder / SearchHost / msedgewebview2 | `dada_tsf_v286.dll` |
   | explorer(66220) / msedgewebview2 ×2 | `dada_tsf_v302.dll` |
   | explorer(57548) | `dada_tsf_v288.dll` |
   | Weixin / WeChatAppEx / QQ / NVIDIA Overlay / MiPcContinuity / msedgewebview2 | `dada_tsf_v281.dll` |
   | steam / steamwebhelper | `dada_tsf_v284.dll` |

   这些进程都在启动时按当时注册表里的路径加载一次、然后持有到退出。旧版本
   没有 2026-11 这几轮候选窗修复，所以**同一个 bug 在微信/豆包/Qoder 里必然复现，
   而在刚重启的 Edge 里已经完全正常** —— 这正是用户"有时好有时坏"的来源。

**代码侧修复（v307–v312，逐版累积，均在 `cand_window.rs` / `tsf.rs` / `register.rs`）**

| 版本 | 改动 | 解决的问题 |
|---|---|---|
| v307 | `CandidateWindow.done` 参与 `is_alive()`；`update/refresh_paint/hide/hide_now` 全部加 `done` 守卫 | 窗口销毁后 Windows 复用 hwnd 值，旧代码把它当"还活着"→ 永不重建 |
| v309 | 重建冷却 500ms→120ms | 窗口判死后，用户下一个键落在冷却期里就被吞，观感仍是"要按 -" |
| v310 | `update()` / `refresh_paint()` 在投递 WM_UPDATE 后从 TSF 线程直接 `IsWindowVisible`→`ShowWindow(SW_SHOWNOACTIVATE)` | 宿主在显示前又藏一次窗口时，同步兜底保证按键即出窗 |
| v311 | `DllMain` 记录 `DETACH` | 把"谁在杀线程"从猜测变成日志事实 |
| v312 | `pin_self_module(module_base)`，日志确认 `pin ok` | 防止宿主 `FreeLibrary` 把本 DLL 卸掉（卸载会连带杀掉窗口线程） |

**验证（pip 虚拟桌面 · 全新 Edge 进程，加载 v312）**

- `woshizaiceshiwomen` 共 15 键、间隔 0.7 秒，每 2 键截图一次（`clean_k0…k14.png`），
  **8 个检查点候选窗全部在场**，包括此前最容易丢窗的第 6–8 键；
- 无窗口线程被杀记录（新进程内不再出现 `closing_by_drop=false` 的 detach 链）；
- 停手 2 秒后按设计 idle 收窗，再按键立即重出（`v307_wait4.png` → `v307_more.png` 系列）。

**部署层修复（`tools/deploy_tsf_unify.ps1`，需管理员跑一次）**

1. 把统一版 DLL 复制成所有历史文件名（v281/v284/v286/v288/v302…），
   让任何仍指向旧文件名的注册表项都加载到同一份修复代码；
2. HKCU 与 HKLM 两处 `InprocServer32` 统一指向不带版本号的 `dada_tsf.dll`；
3. 重启 `ctfmon` / `TextInputHost`。

本次已在安装目录写入规范名 `dada_tsf.dll`（= v312，4,267,520 B），
`HKCU` 指向 `dada_tsf_v312.dll`；但 **HKLM 的写入需要管理员权限，当前会话被拒绝**
（`Requested registry access is not allowed`），且 `v281/v284/v286/v288/v302`
被正在运行的进程锁定、连 `MoveFileEx(DELAY_UNTIL_REBOOT)` 也因需要写
`HKLM\SYSTEM\PendingFileRenameOperations` 而被拒。所以：

> **待用户执行**：以管理员身份运行 `tools/deploy_tsf_unify.ps1`，然后重启一次电脑。
> 重启后所有应用（微信、豆包、Qoder、LM Studio、Steam、QQ…）才会统一加载修复版；
> 在那之前，它们内存里的旧 DLL 不会热替换，旧版行为仍会复现。

**残留与未决**

- `WOW6432Node` 下仍是 `dada_tsf_v218.dll`（32 位宿主专用）。当前没有 32 位交叉
  编译产物，本次未替换；64 位 DLL 不能给 32 位进程加载，脚本里已明确提示。
- 日志里保留了诊断行（`cand update enter …`、`grace window hidden -> reshow`、
  `DllMain DETACH`、`pin_self_module ok`、`WM_DESTROY closing_by_drop=`）。
  确认稳定后可降级为仅在异常时输出，避免 `dada_tsf.log` 持续增长（目前无轮转）。
- `CandidateIdleHideMs` 默认 2000ms 未改：宿主结束 composition 后 2 秒收窗属预期行为，
  用户按任意键立刻恢复；是否放宽留给用户决定。
### 11.13b 部署脚本 v2：v1 为什么"执行了却什么都没变"

用户反馈 `tools/deploy_tsf_unify.ps1` 执行有问题。复核 v1 代码后确认是四个实打实的缺陷，
不是环境问题：

1. **非管理员直接 throw**：`Assert-Admin` 抛异常，若用"使用 PowerShell 运行"启动，
   窗口一闪就关，用户只看到"执行了但没结果"；
2. **被占用的旧 DLL 只打 Warning 就跳过**：正在运行的微信/豆包/Qoder 锁着 v281/v284/v286，
   于是一个文件都没换，脚本却继续往下走；
3. **`Get-PeMachine` 读不到被独占锁定的文件 → 返回 unknown → 直接 skip**，
   等于把"锁住的老文件"永久排除在统一范围外（这条是新脚本自测时发现的）；
4. **校验阶段 `Get-FileHash` 没兜异常**：遇到锁定文件脚本中途崩溃。

v2 的修法：

| 项 | 做法 |
|---|---|
| 权限 | 非管理员时用 `Start-Process -Verb RunAs` 重新拉起自己（保留参数），失败才提示手动提权 |
| 占用文件 | 复制失败时把统一版复制成 `_pending_<name>.dll`，再 `MoveFileEx(REPLACE_EXISTING|DELAY_UNTIL_REBOOT)` 登记，下次开机由系统在加载任何进程前替换 |
| 位数识别 | 自己解析 PE 头（0x8664=x64 / 0x014C=x86 / 0xAA64=arm64）；读不到（被锁）按 x64 处理并尝试统一，不再静默跳过 |
| 校验 | SHA256 逐个比对，读不到就标"占用"而不崩溃；结论分 PASS/未统一/占用 |
| 可观测 | 全程写 `<InstallDir>\deploy_tsf_unify.log`，结束打印 PASS/FAIL 汇总并停窗（`-NoPause` 可关） |
| 启动方式 | 新增 `deploy_tsf_unify.cmd` 双击入口：自己找 pwsh/Windows PowerShell，带 `-ExecutionPolicy Bypass`，避免"脚本被策略拦住" |

**顺带纠正一个历史误判**：`HKLM\SOFTWARE\WOW6432Node\...\InprocServer32` 指向的
`dada_tsf_v218.dll` 用 PE 头核实是 **x64**（不是 32 位），也就是说这条"32 位宿主"注册项
本身就是历史错配、任何 32 位宿主都加载不了它。v2 因此把这处也统一指向规范名，
而不是继续留一个假的 32 位入口。

**自测记录**（临时目录演练，不碰真实注册表）：

- `-DryRun`：正确列出 60+ 个待统一文件与注册表目标；
- 真跑（`-NoElevate -SkipRegistry`）：正常文件覆盖；独占锁定的文件走"复制临时副本 + 登记重启替换"，
  非管理员下登记失败被如实报成 `FAIL ... err=5`（管理员下才会成功）；
- 校验表输出 `PASS / 占用`，不再因锁定文件崩溃；
- `deploy_tsf_unify.cmd -DryRun` 能正常拉起脚本（修掉了 batch 里中文括号被当成代码块、
  以及 `chcp`/`powershell` 不在受限 PATH 时找不到的问题）。

**仍然需要用户做的一步**：以管理员身份双击 `deploy_tsf_unify.cmd`（或在管理员终端跑 ps1），
然后重启一次电脑。管理员会话在当前环境拿不到（`admin=False`，HKLM 写入被拒），所以
这一步无法由 agent 代做。