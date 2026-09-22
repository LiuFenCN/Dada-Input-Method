//! TSF ↔ DadaEngine 本地协议（127.0.0.1 TCP，长度前缀二进制）
//!
//! 设计：dada_tsf.dll 注入所有进程，词库/解码集中在 DadaEngine daemon（单进程持有，
//! 避免每进程加载 54 万词 × 300MB）。TSF 每键 → 管道请求 → 解码响应 → 组词渲染。
//! 用二进制而非 JSON：按键路径延迟敏感（目标 <1ms），长度前缀帧 + serde 手写编解码。

use serde::{Deserialize, Serialize};

/// 协议魔数 + 版本
pub const PROTO_MAGIC: u32 = 0x44414441; // "DADA"
pub const PROTO_VERSION: u32 = 1;

/// TSF → daemon 请求
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum TsfRequest {
    /// 心跳/连通性
    Ping,
    /// 创建输入会话，返回 sid
    CreateSession,
    /// 销毁会话
    DestroySession { sid: u64 },
    /// 按键事件（按下）。handled=false 时调用方交还系统。
    KeyDown {
        sid: u64,
        vkey: u32,
        ch: char,
        ctrl: bool,
        shift: bool,
        alt: bool,
    },
    /// 按键抬起（目前仅用于长按 Shift 上屏英文等场景）
    KeyUp { sid: u64, vkey: u32 },
    /// 选择候选（数字键/点击）
    SelectCandidate { sid: u64, index: u32 },
    /// 翻页（+1 下一页 / -1 上一页）
    PageUp { sid: u64 },
    PageDown { sid: u64 },
    /// 清除组词
    Reset { sid: u64 },
    /// 强制上屏（Enter/标点）
    Commit { sid: u64 },
    /// 切换中/英
    SetAsciiMode { sid: u64, ascii: bool },
    /// 获取当前状态（重连后恢复 UI）
    GetState { sid: u64 },
}

/// daemon → TSF 响应
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TsfResponse {
    /// 按键是否被输入法消费（true=吞键）
    pub handled: bool,
    /// 需要上屏的文本（组词提交/标点/常用语）
    pub commit_text: String,
    /// 组词显示文本（拼音音节分词，如 "ni hao"）
    pub preedit: String,
    /// 候选词（与注释同序）
    pub candidates: Vec<String>,
    /// 候选词拼音注释（与候选同序，可为空）
    pub comments: Vec<String>,
    /// preedit 中光标位置（字符索引）
    pub caret: usize,
    /// 是否需要显示候选窗
    pub show_candidates: bool,
    /// 候选窗翻页位置（当前页起始索引）
    pub page_start: usize,
    /// 会话是否在中文模式
    pub ascii_mode: bool,
    /// 组词是否激活（候选窗/预编辑显示控制）
    pub composing: bool,
}

impl Default for TsfResponse {
    fn default() -> Self {
        Self {
            handled: false,
            commit_text: String::new(),
            preedit: String::new(),
            candidates: Vec::new(),
            comments: Vec::new(),
            caret: 0,
            show_candidates: false,
            page_start: 0,
            ascii_mode: false,
            composing: false,
        }
    }
}

/// 编码请求为帧（magic + version + len + json）
pub fn encode_request(req: &TsfRequest) -> Vec<u8> {
    let body = serde_json::to_vec(req).unwrap_or_default();
    let mut buf = Vec::with_capacity(12 + body.len());
    buf.extend_from_slice(&PROTO_MAGIC.to_le_bytes());
    buf.extend_from_slice(&PROTO_VERSION.to_le_bytes());
    buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
    buf.extend_from_slice(&body);
    buf
}

/// 解码响应帧（从缓冲中取一帧；不足返回 None）
pub fn decode_response(buf: &[u8]) -> Option<(TsfResponse, usize)> {
    if buf.len() < 12 {
        return None;
    }
    let magic = u32::from_le_bytes(buf[0..4].try_into().ok()?);
    if magic != PROTO_MAGIC {
        return None;
    }
    let len = u32::from_le_bytes(buf[8..12].try_into().ok()?) as usize;
    if buf.len() < 12 + len {
        return None;
    }
    let resp: TsfResponse = serde_json::from_slice(&buf[12..12 + len]).ok()?;
    Some((resp, 12 + len))
}

/// 编码响应帧
pub fn encode_response(resp: &TsfResponse) -> Vec<u8> {
    let body = serde_json::to_vec(resp).unwrap_or_default();
    let mut buf = Vec::with_capacity(12 + body.len());
    buf.extend_from_slice(&PROTO_MAGIC.to_le_bytes());
    buf.extend_from_slice(&PROTO_VERSION.to_le_bytes());
    buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
    buf.extend_from_slice(&body);
    buf
}

/// 解码请求帧
pub fn decode_request(buf: &[u8]) -> Option<(TsfRequest, usize)> {
    if buf.len() < 12 {
        return None;
    }
    let magic = u32::from_le_bytes(buf[0..4].try_into().ok()?);
    if magic != PROTO_MAGIC {
        return None;
    }
    let len = u32::from_le_bytes(buf[8..12].try_into().ok()?) as usize;
    if buf.len() < 12 + len {
        return None;
    }
    let req: TsfRequest = serde_json::from_slice(&buf[12..12 + len]).ok()?;
    Some((req, 12 + len))
}

/// 桌面会话：把 DecoderSession 的整串拼音模型包装成逐键状态机
pub struct DesktopSession {
    pub dec: crate::decoder::session::DecoderSession,
    /// 拼音缓冲（逐键累积）
    pub pinyin: String,
    /// 中文/英文模式
    pub ascii_mode: bool,
    /// 常用语触发中（已输入触发词但未选择）
    pub phrase_active: bool,
    /// 当前解码的候选+注释缓存
    pub candidates: Vec<(String, String)>,
    /// 候选翻页偏移
    pub page_offset: usize,
    /// 上次按键是否有处理
    pub last_handled: bool,
    /// 待上屏文本（选择候选/提交后暂存，由下一次响应带出）
    pub pending_commit: Option<String>,
    /// 上次落盘个人词库的时间戳（ms）：选词即时生效走内存 apply_entry，磁盘写
    /// 限频 3s，避免每次选词都在 daemon 全局锁内同步写 300KB 拖慢下一次按键。
    pub last_save_ms: u64,
    /// 自学习有未落盘变更
    pub user_dict_dirty: bool,
}

impl DesktopSession {
    pub fn new(dec: crate::decoder::session::DecoderSession) -> Self {
        Self {
            dec,
            pinyin: String::new(),
            ascii_mode: false,
            phrase_active: false,
            candidates: Vec::new(),
            page_offset: 0,
            last_handled: false,
            pending_commit: None,
            last_save_ms: 0,
            user_dict_dirty: false,
        }
    }

    /// 若有未落盘的自学习变更则写盘（组词结束 / 会话销毁时调用，保证不丢词）。
    pub fn flush_user_dict(&mut self) {
        if self.user_dict_dirty {
            self.dec.save_user_dict();
            self.user_dict_dirty = false;
        }
    }

    /// 重新解码当前拼音缓冲，刷新候选缓存
    fn redecode(&mut self) {
        if self.pinyin.is_empty() {
            self.candidates.clear();
            self.page_offset = 0;
            self.phrase_active = false;
            return;
        }
        self.dec.input_pinyin(&self.pinyin);
        self.candidates = self.dec.pinyin_candidates_with_comments();
        self.page_offset = 0;
        self.phrase_active = false;
    }

    /// 生成当前响应（组词中状态）
    pub fn build_response(&mut self) -> TsfResponse {
        let mut resp = TsfResponse {
            handled: self.last_handled,
            preedit: self.dec.pinyin_preedit(),
            caret: self.pinyin.len(),
            ascii_mode: self.ascii_mode,
            composing: !self.pinyin.is_empty() || self.phrase_active,
            ..Default::default()
        };
        if !self.candidates.is_empty() {
            resp.show_candidates = true;
            resp.page_start = self.page_offset;
            let page: Vec<(String, String)> = self
                .candidates
                .iter()
                .skip(self.page_offset)
                .take(10)
                .cloned()
                .collect();
            resp.candidates = page.iter().map(|(w, _)| w.clone()).collect();
            resp.comments = page.iter().map(|(_, c)| c.clone()).collect();
        }
        // 带上待上屏文本（选词/提交结果）
        let commit = self.take_pending_commit();
        if !commit.is_empty() {
            resp.commit_text = commit;
            resp.handled = true;
        }
        resp
    }

    /// 处理按键
    pub fn handle_key(&mut self, vkey: u32, ch: char, ctrl: bool, shift: bool, alt: bool) -> TsfResponse {
        self.last_handled = false;
        let _ = (ctrl, alt);
        // 英文模式：全部直通
        if self.ascii_mode {
            return self.build_response();
        }
        // 常用语触发中的特殊处理（触发词本身是符号/字母，正常走拼音逻辑）
        // Ctrl/Alt 组合键不处理
        if ctrl || alt {
            return self.build_response();
        }
        // 字母：追加拼音
        if ch.is_ascii_alphabetic() {
            if shift {
                // Shift+字母：英文模式直通（中文模式正常拼音）
            }
            self.pinyin.push(ch.to_ascii_lowercase());
            self.redecode();
            self.last_handled = true;
            return self.build_response();
        }
        // 组词中按符号键：一次性提交「首选词+标点」并吞键。
        // 若放行给应用：符号按应用光标插入，与异步的组词提交会话竞态 →
        // 插错位；且拼音缓冲残留导致后续状态错乱（乱码累积根因之一）。
        // '-'/'=' 是翻页键，交给下面 vkey 分支。
        if !self.pinyin.is_empty() && ch.is_ascii_punctuation() && ch != '-' && ch != '=' {
            let mapped = match ch {
                ',' => '，',
                '.' => '。',
                '?' => '？',
                '!' => '！',
                ';' => '；',
                ':' => '：',
                '(' => '（',
                ')' => '）',
                '~' => '…',
                _ => ch,
            };
            let word = if !self.candidates.is_empty() {
                self.candidates[0].0.clone()
            } else if self.pinyin.chars().count() >= 5 {
                // 【v51 乱码】无候选 + 长串 = 乱码：只上屏标点，丢弃乱码缓冲
                String::new()
            } else {
                self.pinyin.clone()
            };
            self.pinyin.clear();
            self.dec.reset();
            self.candidates.clear();
            self.page_offset = 0;
            self.pending_commit = Some(format!("{}{}", word, mapped));
            self.last_handled = true;
            return self.build_response();
        }
        match vkey {
            // 空格：候选选择（无候选则上屏拼音）
            0x20 => {
                if self.pinyin.is_empty() && !self.phrase_active {
                    return self.build_response();
                }
                if !self.candidates.is_empty() {
                    self.select_candidate(self.page_offset);
                    self.build_response()
                } else if self.pinyin.chars().count() >= 5 {
                    // 【v51 乱码】无候选 + 长串 = v50 乱码清理判定（整串切不出音节）。
                    // 旧版把乱码原文整个上屏 = "下一次打字出现一堆英文"（实测
                    // commit="gjangjgangjgajgjagajgjag"）。改为丢弃缓冲并吞掉空格，
                    // 乱按后回到干净状态；短串（w/zh 等英文输入场景）仍走原文上屏。
                    self.pinyin.clear();
                    self.dec.reset();
                    self.last_handled = true;
                    self.build_response()
                } else {
                    // 无候选：提交拼音原文
                    let text = std::mem::take(&mut self.pinyin);
                    self.dec.reset();
                    self.pending_commit = Some(text);
                    self.last_handled = true;
                    self.build_response()
                }
            }
            // Backspace
            0x08 => {
                if self.pinyin.is_empty() {
                    return self.build_response();
                }
                self.pinyin.pop();
                self.redecode();
                self.last_handled = true;
                self.build_response()
            }
            // Enter：提交拼音原文（不参与候选选择）
            0x0D => {
                if self.pinyin.is_empty() && !self.phrase_active {
                    return self.build_response();
                }
                if self.candidates.is_empty() && self.pinyin.chars().count() >= 5 {
                    // 【v51 乱码】无候选 + 长串 = 乱码：丢弃缓冲（吞 Enter），不上屏英文
                    self.pinyin.clear();
                    self.dec.reset();
                    self.last_handled = true;
                    return self.build_response();
                }
                let text = std::mem::take(&mut self.pinyin);
                self.dec.reset();
                self.pending_commit = Some(text);
                self.last_handled = true;
                self.build_response()
            }
            // Esc：清除组词
            0x1B => {
                if self.pinyin.is_empty() {
                    return self.build_response();
                }
                self.pinyin.clear();
                self.dec.reset();
                self.redecode();
                self.last_handled = true;
                self.build_response()
            }
            // 数字：候选选择
            0x30..=0x39 => {
                if self.pinyin.is_empty() {
                    return self.build_response();
                }
                let idx = (vkey - 0x30) as usize;
                if idx == 0 {
                    // 数字 0：不选（直通）
                    return self.build_response();
                }
                self.select_candidate(self.page_offset + idx - 1);
                self.build_response()
            }
            // 翻页：- 上一页 / = 下一页
            0xBD => {
                if self.pinyin.is_empty() {
                    return self.build_response();
                }
                self.page_offset = self.page_offset.saturating_sub(10);
                self.last_handled = true;
                self.build_response()
            }
            0xBB => {
                if self.pinyin.is_empty() {
                    return self.build_response();
                }
                if self.page_offset + 10 < self.candidates.len() {
                    self.page_offset += 10;
                }
                self.last_handled = true;
                self.build_response()
            }
            _ => self.build_response(),
        }
    }

    /// 选择候选：整词上屏或选词续打
    pub fn select_candidate(&mut self, index: usize) {
        let Some((word, _)) = self.candidates.get(index) else {
            return;
        };
        let word = word.clone();
        // 【v53 自学习】记录用户选词到个人词库并落盘。桌面路径此前从未调用
        // record_user_choice（只有 Android JNI / 测试调用），导致 user_dict.yaml
        // 根本不生成、自学习全部丢失（用户："连之前自学习的词库都丢失了"）。
        // key 传当前完整输入缓冲，canonical_pinyin_key 会按词反推规范读音
        // （单字 你→ni、多字 你好→nihao），部分选词也能正确归位。
        let full_input = self.pinyin.clone();
        if !word.is_empty() && !full_input.is_empty() {
            self.dec.record_user_choice(0, &full_input, &word, "");
            // 内存即时生效（record_user_choice 内已 apply_entry），磁盘写限频 3s。
            self.user_dict_dirty = true;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            if now.saturating_sub(self.last_save_ms) > 3000 {
                self.dec.save_user_dict();
                self.last_save_ms = now;
                self.user_dict_dirty = false;
            }
        }
        // 判断剩余拼音（选词续打）
        let remaining = self.dec.pinyin_input_remaining(&word);
        if remaining.is_empty() {
            // 整词结束：整体上屏
            let commit = word;
            self.pinyin.clear();
            self.candidates.clear();
            self.dec.reset();
            self.last_handled = true;
            // 注意：commit 文本通过 build_response 返回——需要特殊通道
            self.pending_commit = Some(commit);
        } else {
            // 续打剩余拼音
            self.pinyin = remaining;
            self.dec.input_pinyin(&self.pinyin);
            self.candidates = self.dec.pinyin_candidates_with_comments();
            self.page_offset = 0;
            self.last_handled = true;
            self.pending_commit = Some(word);
        }
    }

    /// 取并清除待上屏文本
    pub fn take_pending_commit(&mut self) -> String {
        self.pending_commit.take().unwrap_or_default()
    }
}
