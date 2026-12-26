/// 与 Rust 后端约定一致的 API 客户端（相对路径 fetch，走本地 HTTP）
import type {
  AppState,
  ColorScheme,
  CustomDict,
  DictBrowse,
  PairStatus,
  Phrase,
  StatsSnapshot,
  VaultStatus,
  VaultEntryInfo,
  VaultEntryFull,
  VaultGroup,
  VaultEntryReq,
} from "../types";

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(path, {
    headers: { "Content-Type": "application/json" },
    ...init,
  });
  // 后端异常时可能返回空 body 或非 JSON（404 页面、代理超时等），
  // 直接 res.json() 会抛出 "Unexpected end of JSON input" 这种对用户毫无意义的报错。
  const text = await res.text();
  let body: { ok?: boolean; data?: T; error?: string };
  try {
    body = text ? JSON.parse(text) : {};
  } catch {
    throw new Error(`后端返回异常（HTTP ${res.status}）`);
  }
  if (!body.ok) {
    throw new Error(body.error || `请求失败 ${res.status}`);
  }
  return body.data as T;
}

export const api = {
  health: () =>
    request<{ ok: boolean; app: string; version: string }>("/api/health"),
  state: () => request<AppState>("/api/state"),
  geolocate: () => request<{ lat: string; lng: string }>("/api/geolocate"),

  // 外观
  appearance: (a: {
    page_size?: number;
    color_scheme?: string;
    horizontal?: boolean;
    font_face?: string;
    font_point?: number;
  }) =>
    request<void>("/api/appearance", {
      method: "PUT",
      body: JSON.stringify(a),
    }),
  comments: (c: {
    show?: boolean;
    comment_on_top?: boolean;
    comment_position?: number;
  }) =>
    request<void>("/api/comments", { method: "PUT", body: JSON.stringify(c) }),
  theme: (mode: number, auto_switch?: boolean) =>
    request<void>("/api/theme", {
      method: "PUT",
      body: JSON.stringify({ mode, auto_switch }),
    }),
  bgStyle: (bg_style: number) =>
    request<void>("/api/bgstyle", { method: "PUT", body: JSON.stringify({ bg_style }) }),
  /** 【v293】毛玻璃浓度：与候选窗共用同一个注册表值 */
  glassAlpha: (glass_alpha: number) =>
    request<void>("/api/glassalpha", { method: "PUT", body: JSON.stringify({ glass_alpha }) }),
  schema: (double_pinyin_scheme: number) =>
    request<void>("/api/schema", {
      method: "PUT",
      body: JSON.stringify({ double_pinyin_scheme }),
    }),
  /// 【v382】切方案大类：0 全拼 / 1 双拼 / 2 五笔86
  schemaMode: (schema: number) =>
    request<void>("/api/schema", {
      method: "PUT",
      body: JSON.stringify({ schema }),
    }),
  /// 【v400】轻量方案状态（设置页轮询用：语言栏右键切方案后实时同步，不用重开设置）
  schemaState: () =>
    request<{ schema: number; double_pinyin_scheme: number }>("/api/schema_state"),
  extra: (x: {
    enter_selects?: boolean;
    /** 上屏后联想（v249，默认开） */
    association?: boolean;
    fuzzy_bits?: number;
    trad_mode?: boolean;
    quick_translate?: boolean;
    english_candidate?: boolean;
    pinyin_in_candidate?: boolean;
    /** 中英之间自动补空格（默认关） */
    cn_en_space?: boolean;
    custom_background?: string;
    corner_image?: string;
    corner_position?: number;
    sound_enabled?: boolean;
    sound_wav?: string;
    keyviz_enabled?: boolean;
    theme_auto_switch?: boolean;
    day_scheme?: string;
    night_scheme?: string;
    location_lat?: string;
    location_lng?: string;
    candidate_follow?: number;
    translate_src_lang?: string;
    translate_tgt_lang?: string;
    input_lang?: string;
    game_mode?: boolean;
    game_process_list?: string;
    sensitive_input_protect?: boolean;
  }) =>
    request<void>("/api/extra", { method: "PUT", body: JSON.stringify(x) }),
  keyviz: (k: {
    keyviz_enabled?: boolean;
    keyviz_position?: number;
    keyviz_duration_ms?: number;
    keyviz_opacity?: number;
    keyviz_font_size?: number;
    keyviz_bg?: number;
    keyviz_text?: number;
    keyviz_mouse_track?: number;
    keyviz_anim?: number;
    keyviz_filter?: number;
    keyviz_filter_mode?: number;
  }) =>
    request<void>("/api/keyviz", { method: "PUT", body: JSON.stringify(k) }),

  // 常用语
  phrases: (phrases: Phrase[]) =>
    request<void>("/api/phrases", {
      method: "PUT",
      body: JSON.stringify({ phrases }),
    }),

  // 快捷键
  shortcuts: (s: {
    cn_en?: boolean;
    full_half?: boolean;
    punct?: boolean;
    page?: boolean;
    remember_window_mode?: boolean;
    backspace_undo_commit?: boolean;
  }) =>
    request<void>("/api/shortcuts", { method: "PUT", body: JSON.stringify(s) }),

  // 系统已安装字体
  fonts: () => request<string[]>("/api/fonts"),

  // 配色方案
  schemes: () => request<ColorScheme[]>("/api/schemes"),
  saveScheme: (id: string, colors: Record<string, string>) =>
    request<void>("/api/schemes", {
      method: "PUT",
      body: JSON.stringify({ id, colors }),
    }),
  createScheme: (name: string, colors: Record<string, string>) =>
    request<{ id: string }>("/api/schemes", {
      method: "POST",
      body: JSON.stringify({ name, colors }),
    }),

  // 剪贴板
  clipboard: (c: { enabled?: boolean; port?: number; receive_dir?: string }) =>
    request<void>("/api/clipboard", { method: "PUT", body: JSON.stringify(c) }),

  // 词库
  dictBrowse: (browseId: string) =>
    request<DictBrowse>(
      `/api/dict/browse?browse_id=${encodeURIComponent(browseId)}`,
    ),
  /** 删除词条。entry 用于后端**按内容删除**（避免快照索引错位删错词，
   *  也避免抹掉 daemon 在快照之后新学的条目）；不传时后端回退按索引删。 */
  dictEntryDelete: (
    browseId: string,
    index: number,
    entry?: { mode: string; key: string; word: string },
  ) =>
    request<void>("/api/dict/entry_delete", {
      method: "POST",
      body: JSON.stringify({
        browse_id: browseId,
        index,
        mode: entry?.mode,
        key: entry?.key,
        word: entry?.word,
      }),
    }),
  /** 【v195】切换生僻字词库（会重启解码引擎，约 3 秒内生效） */
  dictRare: (enabled: boolean) =>
    request<void>("/api/dict/rare", {
      method: "PUT",
      body: JSON.stringify({ enabled }),
    }),
  dictClear: () =>
    request<void>("/api/dict/clear", { method: "POST", body: "{}" }),
  /** 【v399】合并重复词条：同字叠词归一 + 唯一长句前缀链并到最长词条 */
  dictCompact: () =>
    request<void>("/api/dict/compact", { method: "POST", body: "{}" }),
  dictImport: (name: string, content: string) =>
    request<void>("/api/dict/import", {
      method: "POST",
      body: JSON.stringify({ name, content }),
    }),
  dictRemove: (id: string) =>
    request<void>("/api/dict/remove", {
      method: "POST",
      body: JSON.stringify({ id }),
    }),
  dictEnabled: (ids: string) =>
    request<void>("/api/dict/enabled", {
      method: "PUT",
      body: JSON.stringify({ ids }),
    }),
  dictCustom: (dicts: CustomDict[]) =>
    request<void>("/api/dict/custom", {
      method: "PUT",
      body: JSON.stringify({ dicts }),
    }),

  // 设备配对（代理 ime-core）
  pairStatus: () => request<PairStatus>("/api/pair/status"),
  pairAction: (a: {
    action: string;
    addr?: string;
    port?: number;
    code?: string;
    device_id?: string;
    name?: string;
    master?: boolean;
    pairing?: boolean;
  }) =>
    request<Record<string, unknown>>("/api/pair/action", {
      method: "POST",
      body: JSON.stringify(a),
    }),

  // 密码保险箱（代理 ime-core /vault/*）
  vaultStatus: () => request<VaultStatus>("/api/vault/status"),
  vaultCreate: (password: string) =>
    request<void>("/api/vault/create", {
      method: "POST",
      body: JSON.stringify({ password }),
    }),
  vaultUnlock: (password: string) =>
    request<void>("/api/vault/unlock", {
      method: "POST",
      body: JSON.stringify({ password }),
    }),
  vaultLock: () =>
    request<void>("/api/vault/lock", { method: "POST", body: "{}" }),
  vaultEntries: () => request<VaultEntryInfo[]>("/api/vault/entries"),
  /** 取单个条目详情。【注意】必须走 query：浏览器 fetch 禁止 GET 携带 body，
   *  用 { method:"GET", body } 会直接抛 TypeError，详情页永远打不开。 */
  vaultGetEntry: (group_path: string[], title: string) =>
    request<VaultEntryFull>(
      `/api/vault/entry?group_path=${encodeURIComponent(
        JSON.stringify(group_path),
      )}&title=${encodeURIComponent(title)}`,
    ),
  vaultAddEntry: (e: VaultEntryReq) =>
    request<void>("/api/vault/entry", {
      method: "POST",
      body: JSON.stringify(e),
    }),
  vaultUpdateEntry: (e: VaultEntryReq) =>
    request<void>("/api/vault/entry", {
      method: "PUT",
      body: JSON.stringify(e),
    }),
  vaultDeleteEntry: (group_path: string[], title: string) =>
    request<void>("/api/vault/entry", {
      method: "DELETE",
      body: JSON.stringify({ group_path, title }),
    }),
  vaultGroups: () => request<VaultGroup[]>("/api/vault/groups"),
  vaultAddGroup: (parent: string[], name: string) =>
    request<void>("/api/vault/group", {
      method: "POST",
      body: JSON.stringify({ parent, name }),
    }),
  vaultDeleteGroup: (path: string[]) =>
    request<void>("/api/vault/group", {
      method: "DELETE",
      body: JSON.stringify({ path }),
    }),
  vaultSave: () =>
    request<void>("/api/vault/save", { method: "POST", body: "{}" }),

  // 数字身份（DAA）联动：把保险箱条目导出到 DAA 加密库，或从 DAA 导入
  vaultDaaStatus: () =>
    request<{ available: boolean; default_path: string; exists: boolean }>(
      "/api/vault/daa/status",
    ),
  vaultDaaExport: (path: string, password: string) =>
    request<{ path: string; added: number; updated: number; total: number }>(
      "/api/vault/daa/export",
      { method: "POST", body: JSON.stringify({ path, password }) },
    ),
  vaultDaaImport: (path: string, password: string) =>
    request<{
      path: string;
      added: number;
      updated: number;
      skipped: number;
      total: number;
    }>("/api/vault/daa/import", {
      method: "POST",
      body: JSON.stringify({ path, password }),
    }),
  vaultDaaRequest: (hint: string) =>
    request<{
      request_id: string;
      id: string;
      username: string | null;
      password: string | null;
      totp_secret: string | null;
    }>("/api/vault/daa/request", {
      method: "POST",
      body: JSON.stringify({ hint }),
    }),

  // 凭据专用剪贴板：不进 Win+V 历史、不上云、不参与局域网同步，45 秒自动清空
  copySensitive: (text: string) =>
    request<{ ok: boolean; auto_clear_seconds: number }>("/api/clipboard/sensitive", {
      method: "POST",
      body: JSON.stringify({ text }),
    }),
  clearSensitiveClipboard: () =>
    request<{ ok: boolean }>("/api/clipboard/clear", {
      method: "POST",
      body: "{}",
    }),

  // 输入统计（只读本机数据；引擎 5558 提供实时速度）
  stats: () => request<StatsSnapshot>("/api/stats"),
  statsEnabled: (enabled: boolean) =>
    request<{ enabled: boolean }>("/api/stats/enabled", {
      method: "PUT",
      body: JSON.stringify({ enabled }),
    }),
  statsClear: () =>
    request<{ cleared: boolean }>("/api/stats/clear", {
      method: "POST",
      body: "{}",
    }),
};
