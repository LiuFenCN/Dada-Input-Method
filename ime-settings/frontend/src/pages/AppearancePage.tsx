import { useEffect, useState } from "react";
import { CardContent, CollapsibleCard } from "@/components/ui/card";
import { FontPicker } from "@/components/ui/font-picker";
import { Switch } from "@/components/ui/switch";
import { Slider } from "@/components/ui/slider";
import { Select } from "@/components/ui/select";
import { Input } from "@/components/ui/input";
import SchemeEditor from "@/components/SchemeEditor";
import { api } from "@/lib/api";
import type { AppState } from "@/types";
import { cn } from "@/lib/utils";

const THEME_MODES = [
  { value: 0, label: "浅色" },
  { value: 1, label: "深色" },
  { value: 2, label: "跟随系统" },
];

const CORNER_POS = [
  { value: 0, label: "左上" },
  { value: 1, label: "右上" },
  { value: 2, label: "左下" },
  { value: 3, label: "右下" },
];

const FONT_FACES = [
  "微软雅黑",
  "Microsoft YaHei UI",
  "宋体",
  "黑体",
  "楷体",
  "仿宋",
  "等线",
  "Consolas",
  "Arial",
  "Segoe UI",
];

// 翻译支持的语言（与后端 Translate.cpp 白名单一致）
const TRANSLATE_LANGS = [
  { value: "zh-CN", label: "中文" },
  { value: "en", label: "英语" },
  { value: "ja", label: "日语" },
  { value: "ko", label: "韩语" },
  { value: "ru", label: "俄语" },
  { value: "ug", label: "维吾尔语" },
  { value: "bo", label: "藏语" },
  { value: "fr", label: "法语" },
  { value: "de", label: "德语" },
  { value: "es", label: "西班牙语" },
];
const SRC_LANGS = [{ value: "auto", label: "自动检测" }, ...TRANSLATE_LANGS];
// 输入语言（词库输入方案，与后端 INPUT_LANG_CODES 一致）
const INPUT_LANGS = [
  { value: "zh", label: "中文（拼音）" },
  { value: "en", label: "英语" },
  { value: "ja", label: "日语（罗马字→假名）" },
  { value: "ko", label: "韩语" },
  { value: "ru", label: "俄语" },
  { value: "ug", label: "维吾尔语（新维文）" },
  { value: "bo", label: "藏语（Wylie 转写）" },
  { value: "fr", label: "法语" },
  { value: "de", label: "德语" },
  { value: "es", label: "西班牙语" },
];

// 输入方案大类（值对应后端 Schema：0 全拼 / 1 双拼 / 2 五笔86）
const SCHEMA_MODES: { v: number; label: string; desc: string }[] = [
  { v: 0, label: "全拼", desc: "标准全拼输入" },
  { v: 1, label: "双拼", desc: "两键一字，再选键位方案" },
  { v: 2, label: "五笔86", desc: "五笔字型 86 版" },
];

// 双拼键位方案（值直接对应后端 DoublePinyinScheme）
const DP_SCHEMES: { v: number; label: string }[] = [
  { v: 0, label: "小鹤双拼" },
  { v: 1, label: "自然码" },
  { v: 2, label: "智能ABC" },
  { v: 3, label: "微软双拼" },
  { v: 4, label: "搜狗双拼" },
  { v: 5, label: "紫光双拼" },
  { v: 6, label: "星空双拼" },
  { v: 7, label: "首道双拼" },
];

// 与 ime_core 一致的模糊拼音 bitmask
const FUZZY_BITS: { bit: number; label: string }[] = [
  { bit: 1, label: "z/zh 混淆" },
  { bit: 2, label: "c/ch 混淆" },
  { bit: 4, label: "s/sh 混淆" },
  { bit: 16, label: "h/f 混淆" },
  { bit: 32, label: "n/l 混淆" },
  { bit: 64, label: "r/l 混淆" },
  { bit: 128, label: "an/ang 混淆" },
  { bit: 256, label: "en/eng 混淆" },
  { bit: 512, label: "in/ing 混淆" },
  { bit: 4096, label: "ian/iang 混淆" },
  { bit: 16384, label: "uan/uang 混淆" },
];

function Row({
  title,
  desc,
  children,
}: {
  title: string;
  desc?: string;
  children: React.ReactNode;
}) {
  return (
    <div className="flex items-center justify-between gap-6 py-3">
      <div className="min-w-0 flex-1">
        <div className="text-sm font-medium">{title}</div>
        {desc && (
          <div className="mt-0.5 text-xs text-muted-foreground">{desc}</div>
        )}
      </div>
      <div className="flex shrink-0 items-center gap-3">{children}</div>
    </div>
  );
}

export default function AppearancePage({
  state,
  onThemeChange,
}: {
  state: AppState;
  onThemeChange: (m: number) => void;
}) {
  const [saved, setSaved] = useState(false);
  const [mode, setMode] = useState(state.theme_mode);
  const [pageSize, setPageSize] = useState(state.page_size);
  const [candidateFollow, setCandidateFollow] = useState(state.candidate_follow);
  const [horizontal, setHorizontal] = useState(state.horizontal);
  const [fontPoint, setFontPoint] = useState(state.font_point);
  const [fontFace, setFontFace] = useState(state.font_face || "微软雅黑");
  const [fontFaces, setFontFaces] = useState<string[]>(FONT_FACES);
  useEffect(() => {
    let alive = true;
    api
      .fonts()
      .then((list) => {
        if (alive && Array.isArray(list) && list.length > 0) setFontFaces(list);
      })
      .catch(() => {});
    return () => {
      alive = false;
    };
  }, []);
  const [colorScheme, setColorScheme] = useState(state.color_scheme);
  // 外观增强
  // 【v247】「回车选择候选词」开关已删除：回车固定原样输出拼音，
  // 不再有第二种行为（用户 2026-11-01 定案）。后端的 EnterSelectsCandidate
  // 字段仅为协议兼容保留，引擎已不读。
  // 【v249】上屏后联想
  const [association, setAssociation] = useState(state.association);
  const [fuzzy, setFuzzy] = useState(state.fuzzy_bits);
  const [tradMode, setTradMode] = useState(state.trad_mode);
  const [quickTranslate, setQuickTranslate] = useState(state.quick_translate);
  const [englishCandidate, setEnglishCandidate] = useState(state.english_candidate ?? true);
  const [pinyinInCandidate, setPinyinInCandidate] = useState(state.pinyin_in_candidate ?? false);
  const [cnEnSpace, setCnEnSpace] = useState(state.cn_en_space ?? false);
  const [translateSrcLang, setTranslateSrcLang] = useState(state.translate_src_lang || "auto");
  const [translateTgtLang, setTranslateTgtLang] = useState(state.translate_tgt_lang || "en");
  const [inputLang, setInputLang] = useState(state.input_lang || "zh");
  // 候选窗自定义
  const [bg, setBg] = useState(state.custom_background);
  const [corner, setCorner] = useState(state.corner_image);
  const [cornerPos, setCornerPos] = useState(state.corner_position);
  const [soundOn, setSoundOn] = useState(state.sound_enabled);
  const [wav, setWav] = useState(state.sound_wav);
  // 游戏模式
  const [gameOn, setGameOn] = useState(state.game_mode);
  const [gameList, setGameList] = useState(state.game_process_list);
  const [sensitiveProtect, setSensitiveProtect] = useState(
    state.sensitive_input_protect ?? true,
  );
  const [bgStyle, setBgStyle] = useState(state.bg_style);
  // 【v293】玻璃浓度：与候选窗共用的同一个值（注册表 GlassAlpha）
  const [glassAlpha, setGlassAlpha] = useState(state.glass_alpha ?? 210);

  /** 拖动滑块时本地即时响应，松手（change）才落盘，避免每一格都写注册表 */
  const previewGlassAlpha = (v: number) => {
    setGlassAlpha(v);
    const root = document.documentElement;
    root.style.setProperty("--glass-a-top", (v / 255).toFixed(3));
    root.style.setProperty("--glass-a-bot", Math.max(0.12, v / 255 - 0.12).toFixed(3));
  };

  const saveGlassAlpha = (v: number) => {
    previewGlassAlpha(v);
    api.glassAlpha(v).then(flash).catch(() => flash());
  };
  // 已选双拼键位从当前配置恢复（schema=1 时才能高亮到具体键位）；外部切换时由下面 effect 同步
  const [dpScheme, setDpScheme] = useState<number>(state.double_pinyin_scheme ?? 0);
  // 【v382】当前方案大类：0 全拼 / 1 双拼 / 2 五笔86
  const [schemaMode, setSchemaMode] = useState<number>(state.schema ?? 0);

  // 【v400】与语言栏右键 / 托盘菜单双向同步：外部切了方案，设置页立即跟着高亮，不用重开窗口
  useEffect(() => {
    setSchemaMode(state.schema ?? 0);
    setDpScheme(state.double_pinyin_scheme ?? 0);
  }, [state.schema, state.double_pinyin_scheme]);
  // 日间/夜间自动切换
  const [autoSwitch, setAutoSwitch] = useState(state.theme_auto_switch);
  const [dayScheme, setDayScheme] = useState(state.day_scheme);
  const [nightScheme, setNightScheme] = useState(state.night_scheme);
  const [lat, setLat] = useState(state.location_lat);
  const [lng, setLng] = useState(state.location_lng);

  const flash = () => {
    setSaved(true);
    window.setTimeout(() => setSaved(false), 1500);
  };

  const saveTheme = (m: number) => {
    setMode(m);
    onThemeChange(m);
    api.theme(m, autoSwitch).then(flash).catch(() => flash());
  };

  const saveBgStyle = (v: number) => {
    setBgStyle(v);
    api.bgStyle(v).then(flash).catch(() => flash());
  };

  const saveDpScheme = (v: number) => {
    setDpScheme(v);
    setSchemaMode(1);
    api.schema(v).then(flash).catch(() => flash());
  };

  const saveAppearance = (a: Parameters<typeof api.appearance>[0]) => {
    api.appearance(a).then(flash).catch(() => flash());
  };

  const saveExtra = (x: Parameters<typeof api.extra>[0]) => {
    api.extra(x).then(flash).catch(() => flash());
  };

  const saveFollow = (v: number) => {
    setCandidateFollow(v);
    api.extra({ candidate_follow: v }).then(flash).catch(() => flash());
  };

  const saveAutoTheme = (patch: Parameters<typeof api.extra>[0]) => {
    api.extra(patch).then(flash).catch(() => flash());
  };

  const toggleFuzzy = (bit: number, on: boolean) => {
    const next = on ? fuzzy | bit : fuzzy & ~bit;
    setFuzzy(next);
    saveExtra({ fuzzy_bits: next });
  };

  return (
    <div className="mx-auto w-full max-w-3xl space-y-4">
      <div className="flex items-center justify-between">
        <div>
          <h2 className="text-[26px] font-bold tracking-[-0.03em]">外观定制</h2>
          <p className="mt-0.5 text-sm text-muted-foreground">
            修改后立即保存并自动生效
          </p>
        </div>
        <span
          className={cn(
            "rounded-full px-3 py-1 text-xs font-medium transition-all",
            saved
              ? "bg-primary/15 text-primary"
              : "bg-muted text-muted-foreground",
          )}
        >
          {saved ? "已保存" : "自动保存"}
        </span>
      </div>

      <CollapsibleCard title={'主题模式'} desc={'设置窗口自身的外观主题'}>
        <CardContent>
          <div className="flex gap-2">
            {THEME_MODES.map((t) => (
              <button
                key={t.value}
                onClick={() => saveTheme(t.value)}
                className={cn(
                  "flex-1 rounded-md border px-4 py-2 text-sm font-medium transition-colors",
                  mode === t.value
                    ? "border-primary bg-primary/10 text-primary"
                    : "border-input text-muted-foreground hover:bg-accent hover:text-foreground",
                )}
              >
                {t.label}
              </button>
            ))}
          </div>
        </CardContent>
      </CollapsibleCard>

      <CollapsibleCard title={'候选窗背景样式'} desc={'纯色 / 动态 / 毛玻璃'}>
        <CardContent>
          {/* 【v302】样式分两层：一层是"家族"（纯色 / 动态 / 毛玻璃），
              第二层是该家族自己的具体样式。纯色：标准、渐变；动态：流光、星点；
              毛玻璃目前只有一款（配浓度滑块）。三按钮常驻，子样式只在选中该家族时展开。 */}
          <div className="flex flex-wrap gap-2">
            {[
              { key: 'solid', label: '纯色', ids: [0, 4], pick: 0 },
              { key: 'dynamic', label: '动态', ids: [2, 3], pick: 2 },
              { key: 'glass', label: '毛玻璃', ids: [1], pick: 1 },
            ].map((g) => {
              const active = g.ids.includes(bgStyle);
              return (
                <button
                  key={g.key}
                  onClick={() => {
                    if (!active) saveBgStyle(g.pick);
                  }}
                  className={cn(
                    'rounded-md border px-4 py-2 text-sm font-medium',
                    active
                      ? 'border-primary bg-primary/10 text-primary'
                      : 'border-input text-muted-foreground',
                  )}
                >
                  {g.label}
                </button>
              );
            })}
          </div>

          {(bgStyle === 0 || bgStyle === 4) && (
            <div className="mt-3 flex flex-wrap gap-2">
              {[
                { v: 0, label: '标准' },
                { v: 4, label: '渐变' },
              ].map((x) => (
                <button
                  key={x.v}
                  onClick={() => saveBgStyle(x.v)}
                  className={cn(
                    'rounded-md border px-3 py-1.5 text-xs font-medium',
                    bgStyle === x.v
                      ? 'border-primary bg-primary/10 text-primary'
                      : 'border-input text-muted-foreground',
                  )}
                >
                  {x.label}
                </button>
              ))}
            </div>
          )}

          {(bgStyle === 2 || bgStyle === 3) && (
            <div className="mt-3 flex flex-wrap gap-2">
              {[
                { v: 2, label: '流光' },
                { v: 3, label: '星点' },
              ].map((x) => (
                <button
                  key={x.v}
                  onClick={() => saveBgStyle(x.v)}
                  className={cn(
                    'rounded-md border px-3 py-1.5 text-xs font-medium',
                    bgStyle === x.v
                      ? 'border-primary bg-primary/10 text-primary'
                      : 'border-input text-muted-foreground',
                  )}
                >
                  {x.label}
                </button>
              ))}
            </div>
          )}

          {/* 【v293】玻璃浓度：这就是候选窗 SetLayeredWindowAttributes 用的那个值，
              以前只能改注册表，现在在主题配置里直接可编辑。 */}
          {bgStyle === 1 && (
            <div className="mt-4 space-y-2">
              <div className="flex items-center justify-between text-sm">
                <span className="text-muted-foreground">
                  玻璃浓度（越小越透，120 = 最透 / 255 = 不透明）
                </span>
                <span className="font-medium text-foreground">{glassAlpha}</span>
              </div>
              <input
                type="range"
                min={120}
                max={255}
                step={1}
                value={glassAlpha}
                onChange={(e) => previewGlassAlpha(Number(e.target.value))}
                onPointerUp={(e) =>
                  saveGlassAlpha(Number((e.currentTarget as HTMLInputElement).value))
                }
                onKeyUp={(e) =>
                  saveGlassAlpha(Number((e.currentTarget as HTMLInputElement).value))
                }
                className="h-2 w-full cursor-pointer appearance-none rounded-full bg-secondary accent-primary"
              />
            </div>
          )}
        </CardContent>
      </CollapsibleCard>
      <CollapsibleCard
        title={'输入方案'}
        desc={'先选方案大类（全拼 / 双拼 / 五笔86），选双拼时在下方挑一套键位方案；切换即时生效'}
      >
        <CardContent>
          <div className="space-y-3">
            {/* 大类：三张同款选项卡（全拼 / 双拼 / 五笔86），样式完全一致 */}
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
              {SCHEMA_MODES.map((m) => {
                const active = schemaMode === m.v;
                return (
                  <button
                    key={m.v}
                    onClick={() => {
                      if (m.v === 1) {
                        setSchemaMode(1);
                        api.schema(dpScheme).then(flash).catch(() => flash());
                      } else {
                        setSchemaMode(m.v);
                        api.schemaMode(m.v).then(flash).catch(() => flash());
                      }
                    }}
                    className={cn(
                      "rounded-lg border px-3 py-2.5 text-left transition-colors",
                      active
                        ? "border-primary bg-primary/10 text-primary"
                        : "border-input text-muted-foreground hover:bg-accent hover:text-foreground",
                    )}
                  >
                    <div className="text-sm font-semibold">{m.label}</div>
                    <div className="mt-0.5 text-[11px] opacity-75">{m.desc}</div>
                  </button>
                );
              })}
            </div>

            {/* 双拼键位：只有选中「双拼」才展开，按钮样式与上面的大类卡保持一致 */}
            {schemaMode === 1 && (
              <div className="space-y-2">
                <div className="text-xs font-medium text-muted-foreground">双拼键位方案</div>
                <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
                  {DP_SCHEMES.map((x) => {
                    const active = dpScheme === x.v;
                    return (
                      <button
                        key={x.v}
                        onClick={() => saveDpScheme(x.v)}
                        className={cn(
                          "rounded-lg border px-3 py-2 text-sm font-medium transition-colors",
                          active
                            ? "border-primary bg-primary/10 text-primary"
                            : "border-input text-muted-foreground hover:bg-accent hover:text-foreground",
                        )}
                      >
                        {x.label}
                      </button>
                    );
                  })}
                </div>
              </div>
            )}
          </div>
        </CardContent>
      </CollapsibleCard>

      <CollapsibleCard title={'日间/夜间配色'} desc={'随日出日落自动切换配色方案'}>
        <CardContent className="divide-y">
          <Row title="日出日落自动切换" desc="按下方经纬度计算当日日出日落，日落→日出用夜间配色；经纬度留空则固定 18:00–06:00">
            <Switch
              checked={autoSwitch}
              onCheckedChange={(v) => {
                setAutoSwitch(v);
                saveAutoTheme({ theme_auto_switch: v });
              }}
            />
          </Row>
          <Row title="日间配色方案" desc="日出后至日落前使用">
            <Select
              className="w-48"
              options={state.color_schemes.map((s, i) => ({ value: s, label: state.color_scheme_names[i] || s }))}
              value={dayScheme}
              onChange={(e) => {
                setDayScheme(e.target.value);
                saveAutoTheme({ day_scheme: e.target.value });
              }}
            />
          </Row>
          <Row title="夜间配色方案" desc="日落后至日出前使用">
            <Select
              className="w-48"
              options={state.color_schemes.map((s, i) => ({ value: s, label: state.color_scheme_names[i] || s }))}
              value={nightScheme}
              onChange={(e) => {
                setNightScheme(e.target.value);
                saveAutoTheme({ night_scheme: e.target.value });
              }}
            />
          </Row>
          <Row title="纬度" desc="用于计算日出日落">
            <div className="flex items-center gap-2">
              <Input
                type="password"
                className="w-32 font-mono text-xs"
                value={lat}
                onChange={(e) => setLat(e.target.value)}
                onBlur={() => saveAutoTheme({ location_lat: lat })}
                onKeyDown={(e) => e.key === "Enter" && saveAutoTheme({ location_lat: lat })}
              />
              <button
                className="text-xs px-2 py-1 rounded bg-zinc-700 hover:bg-zinc-600 text-zinc-200"
                onClick={async () => {
                  try {
                    const r = await api.geolocate();
                    setLat(r.lat);
                    setLng(r.lng);
                    saveAutoTheme({ location_lat: r.lat, location_lng: r.lng });
                  } catch {
                    alert("定位失败，请检查网络");
                  }
                }}
              >
                自动获取
              </button>
            </div>
          </Row>
          <Row title="经度" desc="用于计算日出日落">
            <Input
              type="password"
              className="w-32 font-mono text-xs"
              value={lng}
              onChange={(e) => setLng(e.target.value)}
              onBlur={() => saveAutoTheme({ location_lng: lng })}
              onKeyDown={(e) => e.key === "Enter" && saveAutoTheme({ location_lng: lng })}
            />
          </Row>
        </CardContent>
      </CollapsibleCard>

      <CollapsibleCard title={'候选窗'} desc={'候选词窗口的布局与外观'}>
        <CardContent className="divide-y">
          <Row title="每页候选数" desc="单行最多显示的候选数量（3~9 个）">
            <span className="w-6 text-right text-sm tabular-nums">
              {pageSize}
            </span>
            <div className="w-40">
              <Slider
                min={3}
                max={9}
                step={1}
                value={pageSize}
                onValueChange={(v) => {
                  setPageSize(v);
                  saveAppearance({ page_size: v });
                }}
              />
            </div>
          </Row>

          <Row
            title="候选窗位置"
            desc="跟随输入光标时，候选窗贴合输入点（CEF 应用无系统插入符时自动跟随鼠标）"
          >
            <div className="flex gap-2">
              {[
                { v: 0, label: '跟随输入光标' },
                { v: 1, label: '跟随鼠标' },
              ].map((o) => (
                <button
                  key={o.v}
                  onClick={() => saveFollow(o.v)}
                  className={cn(
                    'rounded-md border px-3 py-1.5 text-sm font-medium transition-colors',
                    candidateFollow === o.v
                      ? 'border-primary bg-primary/10 text-primary'
                      : 'border-input text-muted-foreground hover:bg-accent hover:text-foreground',
                  )}
                >
                  {o.label}
                </button>
              ))}
            </div>
          </Row>

          <Row title="候选排列方向" desc="横排显示候选词">
            <Switch
              checked={horizontal}
              onCheckedChange={(v) => {
                setHorizontal(v);
                saveAppearance({ horizontal: v });
              }}
            />
          </Row>

          <Row title="候选字号" desc="候选文字的显示大小（8~32）">
            <span className="w-8 text-right text-sm tabular-nums">
              {fontPoint}
            </span>
            <div className="w-40">
              <Slider
                min={8}
                max={32}
                step={1}
                value={fontPoint}
                onValueChange={(v) => {
                  setFontPoint(v);
                  saveAppearance({ font_point: v });
                }}
              />
            </div>
          </Row>

          <Row title="字体" desc="候选窗使用的字体（已读取系统已安装字体，可滚轮或搜索）">
            <FontPicker
              value={fontFace}
              fonts={
                fontFaces.includes(fontFace)
                  ? fontFaces
                  : [fontFace, ...fontFaces]
              }
              onChange={(v) => {
                setFontFace(v);
                saveAppearance({ font_face: v });
              }}
            />
          </Row>

          <div className="py-4">
            <div className="mb-2 text-sm font-medium">配色方案</div>
            <div className="mb-1 text-xs text-muted-foreground">
              候选窗的色彩主题（整体影响候选词、组字区、高亮条等全部配色）。
              选择方案可实时预览效果，展开后可逐项修改颜色并保存。
            </div>
            <SchemeEditor
              current={colorScheme}
              onApply={(id) => {
                setColorScheme(id);
                saveAppearance({ color_scheme: id });
              }}
            />
          </div>
        </CardContent>
      </CollapsibleCard>

      <CollapsibleCard
        title={'上屏后联想'}
        desc={'上屏后候选窗保留一会儿，显示接下来可能接的内容'}
      >
        <CardContent>
          <Row
            title="上屏后联想"
            desc="例如打完「我」后显示 知道 / 觉得 / 想 / 的；按数字或空格选中即接到正文后面，连按可一路往下写。回车、退格、Esc 不受影响。"
          >
            <Switch
              checked={association}
              onCheckedChange={(v) => {
                setAssociation(v);
                saveExtra({ association: v });
              }}
            />
          </Row>
          <p className="pt-2 text-xs text-muted-foreground">
            联想来源：① 你自己连着打过的搭配（越用越准）② 常用开头词的种子搭配
            ③ 词库扩展（如「中国」→ 共产党 / 政府）。没有合适的就**不弹**，
            不会硬凑。
          </p>
        </CardContent>
      </CollapsibleCard>

      <CollapsibleCard title={'模糊拼音'} desc={'开启后输入时对相似拼音做模糊匹配'}>
        <CardContent className="grid grid-cols-1 gap-x-8 gap-y-1 sm:grid-cols-2">
          {FUZZY_BITS.map((f) => {
            const on = (fuzzy & f.bit) !== 0;
            return (
              <label
                key={f.bit}
                className="flex cursor-pointer items-center justify-between gap-4 rounded-md px-1 py-2 hover:bg-accent/60"
              >
                <span className="text-sm">{f.label}</span>
                <Switch
                  checked={on}
                  onCheckedChange={(v) => toggleFuzzy(f.bit, v)}
                />
              </label>
            );
          })}
        </CardContent>
      </CollapsibleCard>

      <CollapsibleCard title={'输出与翻译'} desc={'繁体输出与快捷翻译相关选项'}>
        <CardContent className="divide-y">
          <Row title="繁体输出" desc="候选与上屏转为繁体（可 Ctrl+Shift+F 临时切换）">
            <Switch
              checked={tradMode}
              onCheckedChange={(v) => {
                setTradMode(v);
                saveExtra({ trad_mode: v });
              }}
            />
          </Row>
          <Row title="快捷翻译" desc="候选第 2 位直翻中英（连续三次空格触发）">
            <Switch
              checked={quickTranslate}
              onCheckedChange={(v) => {
                setQuickTranslate(v);
                saveExtra({ quick_translate: v });
              }}
            />
          </Row>
          <Row title="英文补全" desc="英文输入时显示补全候选；空格提交原样字母，数字选候选">
            <Switch
              checked={englishCandidate}
              onCheckedChange={(v) => {
                setEnglishCandidate(v);
                saveExtra({ english_candidate: v });
              }}
            />
          </Row>
          <Row title="拼音显示在候选栏" desc="关闭时拼音直接显示在输入框（英文始终显示在输入框）">
            <Switch
              checked={pinyinInCandidate}
              onCheckedChange={(v) => {
                setPinyinInCandidate(v);
                saveExtra({ pinyin_in_candidate: v });
              }}
            />
          </Row>
          <Row
            title="中英之间自动补空格"
            desc="打完中文紧接着打英文/数字时，在交界处补一个半角空格。默认关闭：多数场景下这个空格是多余的。"
          >
            <Switch
              checked={cnEnSpace}
              onCheckedChange={(v) => {
                setCnEnSpace(v);
                saveExtra({ cn_en_space: v });
              }}
            />
          </Row>
          <Row title="翻译源语言" desc="原文语言；自动检测可识别中/日/韩/俄/维/藏，拉丁语系（英/法/德/西）交由在线服务判断">
            <Select
              className="w-32"
              options={SRC_LANGS.map((l) => ({ value: l.value, label: l.label }))}
              value={translateSrcLang}
              onChange={(e) => {
                setTranslateSrcLang(e.target.value);
                saveExtra({ translate_src_lang: e.target.value });
              }}
            />
          </Row>
          <Row title="翻译目标语言" desc="翻译结果的输出语言">
            <Select
              className="w-32"
              options={TRANSLATE_LANGS.map((l) => ({ value: l.value, label: l.label }))}
              value={translateTgtLang}
              onChange={(e) => {
                setTranslateTgtLang(e.target.value);
                saveExtra({ translate_tgt_lang: e.target.value });
              }}
            />
          </Row>
          <Row title="输入语言" desc="词库输入方案；选日语后按罗马字（如 konnichiwa）直接出假名，维语/藏语用拉丁转写">
            <Select
              className="w-40"
              options={INPUT_LANGS.map((l) => ({ value: l.value, label: l.label }))}
              value={inputLang}
              onChange={(e) => {
                setInputLang(e.target.value);
                saveExtra({ input_lang: e.target.value });
              }}
            />
          </Row>
        </CardContent>
      </CollapsibleCard>

      <CollapsibleCard title={'候选窗自定义'} desc={'背景图、角落装饰与打字音效'}>
        <CardContent className="divide-y">
          <Row title="背景图" desc="候选窗背景图片的本地路径">
            <Input
              className="w-72 font-mono text-xs"
              placeholder="留空使用默认背景"
              value={bg}
              onChange={(e) => setBg(e.target.value)}
              onBlur={() => saveExtra({ custom_background: bg })}
              onKeyDown={(e) =>
                e.key === "Enter" && saveExtra({ custom_background: bg })
              }
            />
          </Row>
          <Row title="角落装饰图" desc="四角可选装饰图片的本地路径">
            <Input
              className="w-72 font-mono text-xs"
              placeholder="留空则不显示"
              value={corner}
              onChange={(e) => setCorner(e.target.value)}
              onBlur={() => saveExtra({ corner_image: corner })}
              onKeyDown={(e) =>
                e.key === "Enter" && saveExtra({ corner_image: corner })
              }
            />
          </Row>
          <Row title="角落位置" desc="装饰图显示在候选窗的哪个角落">
            <Select
              className="w-28"
              options={CORNER_POS.map((c) => ({ value: String(c.value), label: c.label }))}
              value={String(cornerPos)}
              onChange={(e) => {
                const v = Number(e.target.value);
                setCornerPos(v);
                saveExtra({ corner_position: v });
              }}
            />
          </Row>
          <Row title="启用打字音效" desc="敲击按键时播放音效">
            <Switch
              checked={soundOn}
              onCheckedChange={(v) => {
                setSoundOn(v);
                saveExtra({ sound_enabled: v });
              }}
            />
          </Row>
          <Row title="音效文件" desc="打字音效 WAV 文件的本地路径">
            <Input
              className="w-72 font-mono text-xs"
              placeholder="留空使用默认音效"
              value={wav}
              onChange={(e) => setWav(e.target.value)}
              onBlur={() => saveExtra({ sound_wav: wav })}
              onKeyDown={(e) =>
                e.key === "Enter" && saveExtra({ sound_wav: wav })
              }
            />
          </Row>
        </CardContent>
      </CollapsibleCard>
      <CollapsibleCard
        title={'敏感输入保护'}
        desc={'密码、支付、验证码框自动直通英文：不弹候选、不组词、不学习、不计入输入统计'}
      >
        <CardContent className="divide-y">
          <Row
            title="启用敏感输入保护"
            desc="识别系统报告的密码/私有/PIN 输入框（浏览器登录、支付密码、系统设置等）。离开密码框后自动恢复原输入状态。"
          >
            <Switch
              checked={sensitiveProtect}
              onCheckedChange={(v) => {
                setSensitiveProtect(v);
                saveExtra({ sensitive_input_protect: v });
              }}
            />
          </Row>
          <div className="py-3 text-xs text-muted-foreground">
            开启时，密码框里的按键直接交给系统输入明文，哒哒不接管、不保存、不上传；关闭后按普通输入框处理。
          </div>
        </CardContent>
      </CollapsibleCard>
      <CollapsibleCard title={'游戏模式'} desc={'UE / Unity / Godot 等游戏不加载哒哒的 TSF 输入法时，用全局键盘钩子接管：在游戏里按 Enter 打开聊天框后直接打拼音，自带候选窗，选词后把文字送进游戏'}>
        <CardContent className="divide-y">
          <Row title="启用游戏兼容输入" desc="游戏中按 Enter 打开聊天框后自动接管中文输入（未进入输入态时所有按键原样透传，不影响 WASD 移动）">
            <Switch
              checked={gameOn}
              onCheckedChange={(v) => {
                setGameOn(v);
                saveExtra({ game_mode: v });
              }}
            />
          </Row>
          <Row title="追加进程（可选）" desc="自动识别未覆盖时手动添加进程名，逗号分隔">
            <Input
              className="w-72 font-mono text-xs"
              placeholder="wegame.exe, game.exe"
              value={gameList}
              onChange={(e) => setGameList(e.target.value)}
              onBlur={() => saveExtra({ game_process_list: gameList })}
              onKeyDown={(e) =>
                e.key === "Enter" && saveExtra({ game_process_list: gameList })
              }
            />
          </Row>
          <div className="py-3 text-xs text-muted-foreground">
            用法：进入游戏 → 按 <b>Enter</b> 打开聊天框 → 在 15 秒内直接打拼音、数字键选词、方向键/Tab 翻候选 →
            按 <b>Enter</b> 发送或 <b>Esc</b> 关闭（约 60 秒无输入也会自动关闭）。未激活时所有按键原样交给游戏，
            WASD 移动不受影响；游戏用反作弊保护时也能自动识别（无需手填进程名）。
          </div>
        </CardContent>
      </CollapsibleCard>
    </div>
  );
}
