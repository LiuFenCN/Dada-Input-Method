/// 与 Rust config.rs 的 AppState 对齐的类型

export interface Phrase {
  code: string;
  text: string;
}

export interface UserDictEntry {
  mode: string;
  key: string;
  word: string;
  count: string;
  /** 第 5 列带空格拼音（仅 P 行可能有，daemon 的 pinyin_spaced）。可选。 */
  pinyin?: string;
}

export interface CustomDict {
  id: string;
  name: string;
  enabled: boolean;
}

export interface DictBrowse {
  entries: UserDictEntry[];
  readonly: boolean;
  path: string;
  name: string;
}

export interface ColorScheme {
  id: string;
  name: string;
  colors: Record<string, string>;
}

export interface PairStatus {
  my_pairing_code: string;
  in_pairing_mode: boolean;
  device_name: string;
  is_master: boolean;
  paired: {
    device_name: string;
    device_id: string;
    device_type: string;
    pairing_code: string;
  }[];
  devices: {
    device_name: string;
    device_id: string;
    device_type: string;
    addr: string;
    port: number;
  }[];
  pending_requests: {
    device_id: string;
    device_name: string;
    code: string;
  }[];
  last_pair_result?: {
    device_name: string;
    accepted: boolean;
    at?: number;
  };
  last_user_dict_sync_at?: number;
}

export interface AppState {
  // 候选框
  page_size: number;
  color_scheme: string;
  color_schemes: string[];
  color_scheme_names: string[];
  horizontal: boolean;
  font_face: string;
  font_point: number;
  enter_selects: boolean;
  /** 上屏后联想（v249） */
  association: boolean;
  fuzzy_bits: number;
  fuzzy_names: string[];
  candidate_follow: number; // 候选窗位置：0=跟随输入光标 1=跟随鼠标光标
  bg_style: number; // 0 纯色 1 毛玻璃 2 流光 3 星点
  /** 【v293】毛玻璃浓度 120~255（候选窗与设置程序共用的同一个值） */
  glass_alpha: number;
  double_pinyin_scheme: number; // 0-6 双拼方案
  schema: number; // 【v382】0 全拼 1 双拼 2 五笔86
  // 拼音注释
  show_comments: boolean;
  comment_on_top: boolean;
  comment_position: number; // 0=下 1=上 2=右 3=左
  // 外观增强
  theme_mode: number; // 0=浅色 1=深色 2=跟随系统
  // 日间/夜间自动切换（日出日落）
  theme_auto_switch: boolean;
  day_scheme: string;
  night_scheme: string;
  location_lat: string;
  location_lng: string;
  trad_mode: boolean;
  quick_translate: boolean;
  /** 英文补全候选（默认开）：空格提交原样字母，数字选候选 */
  english_candidate: boolean;
  /** 中文拼音显示在候选窗（默认关＝输入框） */
  pinyin_in_candidate: boolean;
  /** 中英之间自动补空格（默认关） */
  cn_en_space: boolean;
  // 翻译多语言（源自动检测 + 目标语言）
  translate_src_lang: string;
  translate_tgt_lang: string;
  // 输入语言（词库输入方案）
  input_lang: string;
  // 候选窗自定义
  custom_background: string;
  corner_image: string;
  corner_position: number;
  sound_enabled: boolean;
  // 游戏模式（游戏画面按键直通，输入框正常输入）
  game_mode: boolean;
  game_process_list: string;
  /** 密码/支付/验证码框直通英文，不弹候选、不学习、不统计（默认开） */
  sensitive_input_protect: boolean;
  sound_wav: string;
  keyviz_enabled: boolean;
  keyviz_position: number; // 0=底部居中 1=顶部居中 2=左下 3=右下 4=左上 5=右上
  keyviz_duration_ms: number; // 无按键后停留时长
  keyviz_opacity: number; // 气泡透明度 0-255
  keyviz_font_size: number; // 字号 px
  keyviz_bg: number; // 0=深色 1=浅色
  keyviz_text: number; // 0=白色 1=黑色
  keyviz_mouse_track: number; // 0=关 1=开（鼠标点击/滚轮可视化）
  keyviz_anim: number; // 0=无 1=淡入淡出
  keyviz_filter: number; // 0=关 1=开（输入滤波）
  keyviz_filter_mode: number; // 0=全部 1=仅组合键 2=忽略功能键
  keyviz_keycap: number; // 0=minimal 1=laptop 2=lowprofile 3=pbt
  keyviz_mouse_follow: number; // 0=关 1=开（鼠标常驻跟随）
  keyviz_indicator_size: number; // 鼠标指示器尺寸
  // 常用语
  phrases: Phrase[];
  // 快捷键
  shortcut_cn_en: boolean;
  shortcut_full_half: boolean;
  shortcut_punct: boolean;
  shortcut_page: boolean;
  remember_window_mode: boolean;
  backspace_undo_commit: boolean;
  // 剪贴板
  clipboard_enabled: boolean;
  clipboard_port: number;
  clipboard_receive_dir: string;
  // 词库
  user_dict: UserDictEntry[];
  user_dict_path: string;
  enabled_dicts: string;
  dict_opt_ids: string[];
  dict_opt_names: string[];
  custom_dicts: CustomDict[];
  dict_counts: number[];
  /** 【v195】生僻字词库是否启用（对应注册表 LoadRareDict） */
  rare_dict_enabled: boolean;
  dict_dir: string;
  dict_prompt_template: string;
  // 路径
  data_dir: string;
}

export type NavKey =
  | "stats"
  | "appearance"
  | "phrases"
  | "shortcuts"
  | "keyviz"
  | "clipboard"
  | "pair"
  | "userdict"
  | "vault";

// ============ 输入统计（/api/stats） ============

export interface StatsDay {
  date: string;
  chars: number;
  commits: number;
  keys: number;
  selections: number;
  /** 准确率（20261227）：有效选词 / 首选命中 / 自学习词命中 / 误选纠正 / 重排触发 / 重排采纳 */
  picks?: number;
  top_picks?: number;
  learned_picks?: number;
  misselects?: number;
  rerank_triggers?: number;
  rerank_hits?: number;
  peak_cpm: number;
  /** 0-23 点字数 */
  hours: number[];
  /** 该日是按历史词库推算补出来的（不是真实逐键记录），UI 必须区别显示 */
  estimated?: boolean;
}

export interface StatsLive {
  enabled: boolean;
  seq: number;
  /** 60 秒窗口速度（字/分钟） */
  cpm: number;
  chars_last_60s: number;
  session_chars: number;
  session_ms: number;
  last_commit_ms: number;
  today_chars: number;
  today_peak_cpm: number;
  total_chars: number;
}

export interface StatsSnapshot {
  version: number;
  enabled: boolean;
  total_chars: number;
  total_commits: number;
  total_keys: number;
  total_selections: number;
  /** 准确率累计（口径同 StatsDay） */
  total_picks?: number;
  total_top_picks?: number;
  total_learned_picks?: number;
  total_misselects?: number;
  total_rerank_triggers?: number;
  total_rerank_hits?: number;
  /** 统计来源平台；rerank_supported 表示是否接入了 P1 语言模型重排（目前仅 Windows） */
  platform?: string;
  rerank_supported?: boolean;
  first_ms: number;
  updated_ms: number;
  span_days: number;
  /** 其中按历史词库推算的天数（estimated=true 的天条数） */
  estimated_days?: number;
  streak: number;  today: StatsDay;
  days: StatsDay[];
  words: { word: string; count: number }[];
  live: StatsLive;
}


// ============ 密码保险箱（/vault/*） ============

export interface VaultStatus {
  exists: boolean;
  unlocked: boolean;
  entry_count: number;
  group_count: number;
  path: string;
}

export interface VaultEntryInfo {
  title: string;
  username: string;
  url: string;
  group_path: string[];
}

export interface VaultEntryFull {
  title: string;
  username: string;
  password: string;
  url: string;
  notes: string;
  group_path: string[];
}

export interface VaultGroup {
  name: string;
  path: string[];
  entry_count: number;
}

export interface VaultEntryReq {
  group_path: string[];
  title: string;
  username: string;
  password: string;
  url: string;
  notes: string;
}
