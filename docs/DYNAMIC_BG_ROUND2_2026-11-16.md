# 动态背景第二轮（v313 → v316）：流光 / 星点 / 候选窗圆角与内边距

日期：2026-11-16 夜
涉及文件：`dada-tsf/src/theme.rs`（`paint_surface()` 分支 2 流光 / 分支 3 星点）、`dada-tsf/src/cand_window.rs`（显示分支圆角、`make_layout()` 内边距）

## 1. 为什么第一版"效果不好"——两条真实的观感原因

| 现象 | 根因 | 数据 |
| --- | --- | --- |
| 流光只有一条极淡亮带 | 纵向衰减半径只有 `h*0.55`，40px 高的候选条上离中线 ~10px 就衰减到 0；同时混合上限 0.78、权重系数 0.86，峰值又低 | 光斑实际只覆盖中间一条 ~6px 带 |
| 星点几乎看不见 / 像脏点 | 密度 `(w*h)/700` 在 700×40 上只有 36 颗（被 clamp 到 36），尺寸 1–2px，亮度下限 0.30 | 全条 36 点，肉眼等同噪点 |

## 2. 改法（最终参数）

### 流光（bg_style = 2）
- 底色不变：`base = blend(bg, -16)`，12 条横向色带 + ±3 级明度呼吸。
- 光斑改为**双层叠加**（这是本轮的关键改动）：
  - 宽柔光晕：`glow_rx = max(w*0.26, 72)`，纵向半径 `max(h*0.78, 10)`，权重 `wx²·wy²·0.55`；
  - 窄亮核：`core_rx = max(w*0.045, 18)`，纵向半径 `max(h*0.9, 12)`，权重 `wc·wyc·0.95`；
  - 合成 `1-(1-halo)(1-core)`，上限 0.78；光色 `light = mix(accent, white, 0.72)`。
- 只调单层混合比例的历史教训：比例一抬高整块发白压字，一压低又看不见；拆两层后"氛围靠柔光、辨识度靠亮核"，两者解耦。
- 周期 5200ms，从左侧画外扫到右侧画外；网格 6×4 px 逼近柔边（GDI 无 alpha）。

### 星点（bg_style = 3）
- 密度 `(w*h)/260`，clamp 80–320（40px 高的条上约 100 颗）。
- 尺寸：`h3%17==0 → 3px`、`h3%3==0 → 2px`、其余 1px。
- 亮度 `0.45 + 0.55*tw`（`tw` 为 0.8–1.8Hz 正弦闪烁），混合上限 0.92。
- 星色 `mix(fg, accent, 0.30)`：不再是死白点，带一点主题色，避免"坏点感"。
- 光晕：**所有 ≥2px 的星**都给 4 向淡十字（mix 0.32），1px 星只在 `h3%7==0 && bright>0.60` 时给。
- 视差上浮 0.02–0.08 px/ms，屏幕坐标确定性伪随机（同帧不抖动）。

### 候选窗圆角 + 内边距（cand_window.rs）
- 显示分支新增窗口区域裁切：
  ```rust
  let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, 14, 14);
  if !rgn.is_invalid() { if SetWindowRgn(hwnd, Some(rgn), true) == 0 { DeleteObject(HGDIOBJ(rgn.0)); } }
  ```
  每次显示按当前宽高重建；`SetWindowRgn` 成功后系统接管 region 所有权，失败才回收，避免句柄泄漏。
- `make_layout()`：`pad_x 10 → 12`、`pad_y 6 → 7`，高亮块不再贴左边缘。

## 3. 验收证据（Edge 新建标签页实拍）

| 文件 | 内容 |
| --- | --- |
| `v313_round_zoom.png` | 400,76,380×42 放大 5×：窗口左侧圆角清晰，高亮块为圆角胶囊，左侧留白 ≈12px |
| `v315_lg_*.png` / `v314_liuguang_12.png` | 流光连拍：亮核自左向右扫过，候选项 2→6 依次被照亮 |
| `v316_star2.png` / `v316_star2_zoom.png` | 星点：1–3px 白/暖点铺满候选条，最大星带淡十字光晕 |

## 4. 仍然没解决（本轮实测发现的新证据）

在 Edge 里连打 `nihao` 停手后，候选窗约 0.5–1s 消失，之后按键变成裸拉丁字母。`data/dada_tsf.log` 同一时刻记录：

```
[…1784] pid=32980 edit session pooled live=5 tid=57224
[…1784] pid=32980 DllMain DETACH (process unload)
[cand thread pid=32980] WM_DESTROY hwnd=0x204be closing_by_drop=true
```

另一进程则是：

```
OnCompositionTerminated fired (app killed composition) comp="ni hao" prev="ni hao" is_pinyin=true
terminated -> host killed composition, keep pinyin for later verify&shrink
```

即：Chromium 空闲约 400ms 强杀组词（已在 `tsf.rs:3735` 注释里记录），并且**宿主进程把本 DLL 卸载掉**（`DllMain DETACH`），动手的是宿主而不是 pin 逻辑——`pin_self_module ok` 只在新起的 pid 里出现。窗口随 DLL 卸载一起销毁，所以"打字时留不住、按 `-` 才回来"。

下一步要查的方向（已查，见 §5）：

## 5. 【v317】候选窗"留不住"的真因：DllMain 把 THREAD_DETACH 当成进程卸载

### 错误

`register.rs` 的 `DllMain` 里写的是：

```rust
if reason == 3 {                 // 注释写的是"PROCESS_DETACH"
    dlog("DllMain DETACH (process unload)");
    bg_threads::shutdown_all();  // 停掉候选窗线程 / 游戏检测线程
}
```

Windows 的实际常量是 **`DLL_PROCESS_ATTACH = 1`、`DLL_THREAD_ATTACH = 2`、
`DLL_THREAD_DETACH = 3`、`DLL_PROCESS_DETACH = 0`**。所以 `reason == 3` 是
**线程退出**，不是进程卸载。

后果：宿主进程里**任意一个线程结束**（Chromium 每按一次键就回收一个 pooled 编辑
线程，我们自己的临时线程也会结束）都会触发 `shutdown_all()`：给候选窗线程和自己的
消息循环 `PostThreadMessage(WM_QUIT)`，窗口被 `DestroyWindow`。日志里就表现为：

```
[1794844716] pid=32980 DllMain DETACH (process unload)   ← 其实是 THREAD_DETACH
[cand thread pid=32980] WM_DESTROY hwnd=0x204be
[1794845455] pid=67044 cand window dead -> rebuild (hwnd-destroyed raw=0x5909bc)
```

窗口被拆掉 → 用户看到候选窗消失；下一次按键重新建窗，所以"按一下 `-` 又回来"。
`bg_threads.rs` 的头注释写的就是 `DllMain(PROCESS_DETACH)`，实现却挂在了 3 上。

### 修法

```rust
if reason == 0 {   // DLL_PROCESS_DETACH
    dlog(&format!("DllMain PROCESS_DETACH ver={} module=0x{:x}", DLL_VERSION, module as usize));
    bg_threads::shutdown_all();
}
```

线程退出分支不做任何事（常驻线程的生命周期跟模块/进程走，不跟线程走）。
同时把 `DLL_VERSION` 从停在 `v286 2026-11-14 …` 的旧串更新为 v317，日志/语言栏
tooltip 才能区分到底是哪一版在跑（此前 v286…v316 全打同一个版本串，误导排查）。

### 验收

- Edge 里打 `nihao`，停手后 **4s / 10s 两次截图候选窗仍在**（`v317_k0.png`、
  `v317_k4s.png`、`v317_k10s.png`），不再有 `WM_DESTROY / rebuild`。
- 按 `1` 上屏，剪贴板取回的是 `你好`（`v317_commit2.png`），没有重复上屏。
- 日志按 pid 核对：v317 的两个进程（65956 / 59292）`oldDETACH=0`、
  `PROCESS_DETACH=0`；仍有 116 条旧 `DllMain DETACH` 来自 **旧版 DLL 的进程**
  （HKLM 仍指向 v286，微信/QQ/explorer 等各自加载旧版），换掉 HKLM 后归零。

## 6. 部署状态

- 安装目录现为 `dada_tsf_v317.dll`（HKCU CLSID 指向它），`dada_tsf.dll` 仍被运行中的宿主占用（多轮复制均失败），微信 / QQ / 豆包 / Qoder / LM Studio / Steam / 资源管理器各自缓存旧 DLL（v286/v312 等），因此这些进程里仍是旧行为，重开或重启后才会拿到 v317。
- 测试期间临时改过的注册表已还原：`BgStyle=0`（纯色·标准），`CandidateIdleHideMs` 已删除（回落默认 2000ms）。
- `data/dada_tsf.log` 被运行中的宿主以追加方式长期持有，无法清空；排查时按时间戳/pid 过滤。
