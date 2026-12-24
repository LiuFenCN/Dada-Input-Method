import { useState } from "react";
import { CardContent, CollapsibleCard } from "@/components/ui/card";
import { Switch } from "@/components/ui/switch";
import { api } from "@/lib/api";
import type { AppState } from "@/types";
import { cn } from "@/lib/utils";

const POSITIONS = [
  { v: 0, label: "底部居中" },
  { v: 1, label: "顶部居中" },
  { v: 2, label: "左下角" },
  { v: 3, label: "右下角" },
  { v: 4, label: "左上角" },
  { v: 5, label: "右上角" },
];

const DURATIONS = [
  { v: 500, label: "0.5 秒" },
  { v: 900, label: "0.9 秒" },
  { v: 1200, label: "1.2 秒" },
  { v: 1500, label: "1.5 秒" },
  { v: 2000, label: "2.0 秒" },
];

const ANIMS = [
  { v: 0, label: "无动画" },
  { v: 1, label: "淡入淡出（推荐）" },
];

const FILTER_MODES = [
  { v: 0, label: "显示全部按键" },
  { v: 1, label: "仅组合键（Ctrl+A 类）" },
  { v: 2, label: "忽略功能键（F1-F24 等）" },
];

const FONT_SIZES = [
  { v: 20, label: "小" },
  { v: 28, label: "中（默认）" },
  { v: 36, label: "大" },
  { v: 44, label: "特大" },
];

const KEYCAPS = [
  { v: 0, label: "极简（minimal）" },
  { v: 1, label: "笔记本（laptop）" },
  { v: 2, label: "超薄（lowprofile）" },
  { v: 3, label: "PBT 键帽（pbt）" },
];

const INDICATOR_SIZES = [
  { v: 38, label: "小" },
  { v: 50, label: "默认" },
  { v: 66, label: "大" },
];

function Row({
  title,
  desc,
  children,
}: {
  title: string;
  desc: string;
  children: React.ReactNode;
}) {
  return (
    <div className="flex items-center justify-between gap-6 py-3">
      <div className="min-w-0 flex-1">
        <div className="text-sm font-medium">{title}</div>
        <div className="mt-0.5 text-xs text-muted-foreground">{desc}</div>
      </div>
      <div className="shrink-0">{children}</div>
    </div>
  );
}

function Select({
  value,
  options,
  onChange,
}: {
  value: string;
  options: { v: number; label: string }[];
  onChange: (v: number) => void;
}) {
  return (
    <select
      className="glass-field h-9 rounded-lg px-3 text-sm outline-none"
      value={value}
      onChange={(e) => onChange(Number(e.target.value))}
    >
      {options.map((o) => (
        <option key={o.v} value={o.v}>
          {o.label}
        </option>
      ))}
    </select>
  );
}

export default function KeyvizPage({ state }: { state: AppState }) {
  const [enabled, setEnabled] = useState(state.keyviz_enabled);
  const [position, setPosition] = useState(state.keyviz_position ?? 0);
  const [duration, setDuration] = useState(state.keyviz_duration_ms ?? 900);
  const [opacity, setOpacity] = useState(state.keyviz_opacity ?? 235);
  const [fontSize, setFontSize] = useState(state.keyviz_font_size ?? 28);
  const [bg, setBg] = useState(state.keyviz_bg ?? 0);
  const [text, setText] = useState(state.keyviz_text ?? 0);
  const [mouseTrack, setMouseTrack] = useState(state.keyviz_mouse_track ?? 0);
  const [anim, setAnim] = useState(state.keyviz_anim ?? 1);
  const [filter, setFilter] = useState(state.keyviz_filter ?? 0);
  const [filterMode, setFilterMode] = useState(state.keyviz_filter_mode ?? 0);
  const [keycap, setKeycap] = useState(state.keyviz_keycap ?? 0);
  const [mouseFollow, setMouseFollow] = useState(
    state.keyviz_mouse_follow ?? 0,
  );
  const [indicatorSize, setIndicatorSize] = useState(
    state.keyviz_indicator_size ?? 50,
  );
  const [saved, setSaved] = useState(false);

  const flash = () => {
    setSaved(true);
    window.setTimeout(() => setSaved(false), 1500);
  };

  const save = (patch: Partial<{
    keyviz_enabled: boolean;
    keyviz_position: number;
    keyviz_duration_ms: number;
    keyviz_opacity: number;
    keyviz_font_size: number;
    keyviz_bg: number;
    keyviz_text: number;
    keyviz_mouse_track: number;
    keyviz_anim: number;
    keyviz_filter: number;
    keyviz_filter_mode: number;
    keyviz_keycap: number;
    keyviz_mouse_follow: number;
    keyviz_indicator_size: number;
  }>) => {
    const next = {
      keyviz_enabled: enabled,
      keyviz_position: position,
      keyviz_duration_ms: duration,
      keyviz_opacity: opacity,
      keyviz_font_size: fontSize,
      keyviz_bg: bg,
      keyviz_text: text,
      keyviz_mouse_track: mouseTrack,
      keyviz_anim: anim,
      keyviz_filter: filter,
      keyviz_filter_mode: filterMode,
      keyviz_keycap: keycap,
      keyviz_mouse_follow: mouseFollow,
      keyviz_indicator_size: indicatorSize,
      ...patch,
    };
    if ("keyviz_enabled" in patch) setEnabled(patch.keyviz_enabled!);
    if ("keyviz_position" in patch) setPosition(patch.keyviz_position!);
    if ("keyviz_duration_ms" in patch) setDuration(patch.keyviz_duration_ms!);
    if ("keyviz_opacity" in patch) setOpacity(patch.keyviz_opacity!);
    if ("keyviz_font_size" in patch) setFontSize(patch.keyviz_font_size!);
    if ("keyviz_bg" in patch) setBg(patch.keyviz_bg!);
    if ("keyviz_text" in patch) setText(patch.keyviz_text!);
    if ("keyviz_mouse_track" in patch) setMouseTrack(patch.keyviz_mouse_track!);
    if ("keyviz_anim" in patch) setAnim(patch.keyviz_anim!);
    if ("keyviz_filter" in patch) setFilter(patch.keyviz_filter!);
    if ("keyviz_filter_mode" in patch) setFilterMode(patch.keyviz_filter_mode!);
    if ("keyviz_keycap" in patch) setKeycap(patch.keyviz_keycap!);
    if ("keyviz_mouse_follow" in patch) setMouseFollow(patch.keyviz_mouse_follow!);
    if ("keyviz_indicator_size" in patch) setIndicatorSize(patch.keyviz_indicator_size!);
    api
      .keyviz(next)
      .then(flash)
      .catch(() => flash());
  };

  return (
    <div className="mx-auto w-full max-w-3xl space-y-4">
      <div className="flex items-center justify-between">
        <div>
          <h2 className="text-[26px] font-bold tracking-[-0.03em]">按键提示</h2>
          <p className="mt-0.5 text-sm text-muted-foreground">
            在屏幕角落实时显示你按下的按键组合，适合教学、演示与直播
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

      <CollapsibleCard title="开关" desc="启用后屏幕显示按键气泡，随系统自启">
        <CardContent className="divide-y">
          <Row title="启用按键提示" desc="开启后按下按键时屏幕角落弹出气泡，停止按键后自动消失">
            <Switch
              checked={enabled}
              onCheckedChange={(v) => save({ keyviz_enabled: v })}
            />
          </Row>
        </CardContent>
      </CollapsibleCard>

      <CollapsibleCard title="位置" desc="气泡出现在屏幕的位置">
        <CardContent className="divide-y">
          <Row title="显示位置" desc="默认底部居中">
            <Select
              value={String(position)}
              options={POSITIONS}
              onChange={(v) => save({ keyviz_position: v })}
            />
          </Row>
        </CardContent>
      </CollapsibleCard>

      <CollapsibleCard title="行为" desc="气泡显示与隐藏节奏">
        <CardContent className="divide-y">
          <Row title="停留时长" desc="停止按键后气泡停留多久再消失">
            <Select
              value={String(duration)}
              options={DURATIONS}
              onChange={(v) => save({ keyviz_duration_ms: v })}
            />
          </Row>
          <Row title="透明度" desc={`气泡不透明度 ${Math.round((opacity / 255) * 100)}%（值越大越不透明）`}>
            <input
              type="range"
              min={26}
              max={255}
              step={13}
              value={opacity}
              onChange={(e) => save({ keyviz_opacity: Number(e.target.value) })}
              className="w-40"
            />
          </Row>
        </CardContent>
      </CollapsibleCard>

      <CollapsibleCard title="外观" desc="气泡样式">
        <CardContent className="divide-y">
          <Row title="键帽皮肤" desc="按键气泡的键帽样式（Keyviz 同款皮肤）">
            <Select
              value={String(keycap)}
              options={KEYCAPS}
              onChange={(v) => save({ keyviz_keycap: v })}
            />
          </Row>
          <Row title="字号" desc="按键文字的显示大小">
            <Select
              value={String(fontSize)}
              options={FONT_SIZES}
              onChange={(v) => save({ keyviz_font_size: v })}
            />
          </Row>
          <Row title="背景" desc="气泡背景色">
            <div className="flex gap-2">
              <button
                className={cn(
                  "rounded-md px-3 py-1.5 text-xs font-medium",
                  bg === 0
                    ? "ring-2 ring-primary"
                    : "border bg-muted text-muted-foreground",
                )}
                onClick={() => save({ keyviz_bg: 0 })}
              >
                深色
              </button>
              <button
                className={cn(
                  "rounded-md px-3 py-1.5 text-xs font-medium",
                  bg === 1
                    ? "ring-2 ring-primary"
                    : "border bg-muted text-muted-foreground",
                )}
                onClick={() => save({ keyviz_bg: 1 })}
              >
                浅色
              </button>
            </div>
          </Row>
          <Row title="文字颜色" desc="按键文字颜色">
            <div className="flex gap-2">
              <button
                className={cn(
                  "rounded-md px-3 py-1.5 text-xs font-medium",
                  text === 0
                    ? "ring-2 ring-primary"
                    : "border bg-muted text-muted-foreground",
                )}
                onClick={() => save({ keyviz_text: 0 })}
              >
                白色
              </button>
              <button
                className={cn(
                  "rounded-md px-3 py-1.5 text-xs font-medium",
                  text === 1
                    ? "ring-2 ring-primary"
                    : "border bg-muted text-muted-foreground",
                )}
                onClick={() => save({ keyviz_text: 1 })}
              >
                黑色
              </button>
            </div>
          </Row>
        </CardContent>
      </CollapsibleCard>

      <CollapsibleCard title="鼠标跟踪" desc="在光标旁显示鼠标点击与滚轮（Keyviz 核心能力）">
        <CardContent className="divide-y">
          <Row
            title="鼠标跟踪"
            desc="开启后：左键/右键/中键点击、滚轮滚动都会在光标附近显示气泡"
          >
            <Switch
              checked={mouseTrack === 1}
              onCheckedChange={(v) => save({ keyviz_mouse_track: v ? 1 : 0 })}
            />
          </Row>
          <Row
            title="常驻跟随"
            desc="开启后鼠标指示器一直跟随光标移动，停止移动后自动消失"
          >
            <Switch
              checked={mouseFollow === 1}
              onCheckedChange={(v) => save({ keyviz_mouse_follow: v ? 1 : 0 })}
            />
          </Row>
          <Row title="指示器大小" desc="鼠标图形的大小">
            <Select
              value={String(indicatorSize)}
              options={INDICATOR_SIZES}
              onChange={(v) => save({ keyviz_indicator_size: v })}
            />
          </Row>
        </CardContent>
      </CollapsibleCard>

      <CollapsibleCard title="动画" desc="气泡出现与消失的动画效果">
        <CardContent className="divide-y">
          <Row title="动画模式" desc="淡入淡出让气泡过渡更自然">
            <Select
              value={String(anim)}
              options={ANIMS}
              onChange={(v) => save({ keyviz_anim: v })}
            />
          </Row>
        </CardContent>
      </CollapsibleCard>

      <CollapsibleCard title="输入滤波" desc="只显示重要的按键，避免画面杂乱">
        <CardContent className="divide-y">
          <Row title="输入滤波" desc="过滤无关按键，突出重要快捷键">
            <Switch
              checked={filter === 1}
              onCheckedChange={(v) => save({ keyviz_filter: v ? 1 : 0 })}
            />
          </Row>
          <Row title="滤波模式" desc="选择要显示哪些按键">
            <Select
              value={String(filterMode)}
              options={FILTER_MODES}
              onChange={(v) => save({ keyviz_filter_mode: v })}
            />
          </Row>
        </CardContent>
      </CollapsibleCard>
    </div>
  );
}
