# 手写输入（桌面端）

## 现状

| 端 | 状态 |
|----|------|
| 安卓 | ✅ 已有，自研 `handwriting.rs` + `hw_nn.rs`，键盘内置手写板 |
| Windows | ✅ **v383 落地**：`Ctrl+Alt+H` 唤起悬浮小窗，鼠标/触控笔写字，点候选上屏 |
| Linux | ⏳ 未做（画板窗 + 笔迹采集 + IBus 上屏通道都还没有） |

## Windows 用法

1. 在任意可输入位置按 **`Ctrl+Alt+H`** —— 光标上方弹出一块 320×366 的悬浮窗（不抢焦点）。
2. 在白色画板里写字，**松手立刻识别**，下方 8 格出现候选。
3. 点某一格 → 该字上屏，窗口自动关。点错位置就重写：再次落笔会自动清掉上一字。
4. **右键**清空；再按一次 `Ctrl+Alt+H` 关窗。

### 设计约束（重要）

- 窗口是 `WS_EX_NOACTIVATE`：**绝不抢焦点**。抢焦会让宿主文档丢选区，`commit_text` 拿不到
  range 就走 `commit_lost`，汉字凭空消失。代价是收不到键盘事件 —— 所以这里只用鼠标选候选。
- 识别在后台线程跑，模型首用加载（约 4.4 MB、几十毫秒），之后常驻。
- 上屏走 `tsf::commit_external_text()`，就是候选选词那条 `commit_text` 路径，没有另起一套。

### 依赖文件

```
<安装目录>/models/
  hw_mbv2_int8.json               11 KB    网络结构
  hw_mbv2_int8.bin               4.29 MB   int8 权重
  handwritten-ncnn/charset.json   123 KB   字集（类别数必须与权重一致）
```

探测顺序：`$DADA_MODELS_DIR` → `<DLL 目录>/models` → 开发机仓库路径（兜底）。
缺任一文件时窗口照常弹，只是识别返回空（日志里有一行 `hw: 读不到 …`）。

## 关键实现位置

- `dada-tsf/src/hw_window.rs` —— 窗口、GDI 绘制、笔迹采集、后台识别、点选上屏
- `dada-tsf/src/tsf.rs` —— `Ctrl+Alt+H` 钩子（`HW_HOOK_DOWN` 防连开）与 `commit_external_text`
- `ime_core::decoder::hw_nn::HwNet` —— 纯 Rust 前向（`new(json, bin, charset)` / `recognize(strokes, top_k)`）
- `dada-tsf/src/bin/hw_demo.rs` —— 自测：合成笔迹跑识别 + 起窗看外观

```powershell
# 只看识别（合成「一/十/口/三」四组笔迹）
$env:DADA_MODELS_DIR="F:\work\vswin\dadashurufa\models"
cargo run -p dada-tsf --bin hw_demo
```

实测输出（v383，`hw_mbv2_int8`）：

```
一      -> [一二人十八山心六]  (1 个笔画)
十      -> [十卜小一士干千斗]  (2 个笔画)
口      -> [口门巳乙心丁七汀]  (1 个笔画)
三      -> [三兰二乏王之亡气]  (3 个笔画)
```

四个字的首选全部正确。

## 已知限制 / 待办

- **Linux 端未做**：`dada-panel` 已有建窗与事件处理能力（设置窗就是第二扇窗），
  但要在面板与 `dada-ibus` 之间传"上屏文本"，得走 D-Bus 或共享内存；IBus 的 `CommitText`
  是引擎信号，只有引擎自己能发。
- **不吃触控笔压感**：只按鼠标事件采点（笔的坐标精度够用，压感/倾斜没用上）。
- **单字识别**：一次一个字；连续书写要自己点候选，不做整句识别。
- 窗口的浅色/深色未跟主题走（固定浅卡片）。主题接入要等 `theme::Tokens` 暴露给手写窗。
