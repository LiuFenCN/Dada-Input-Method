import { useState } from "react";
import { CardContent, CollapsibleCard } from "@/components/ui/card";
import { Switch } from "@/components/ui/switch";
import { api } from "@/lib/api";
import type { AppState } from "@/types";
import { cn } from "@/lib/utils";

const SHORTCUT_DEFS: {
  key: "cn_en" | "full_half" | "punct" | "page";
  title: string;
  desc: string;
  switchable: boolean;
}[] = [
  {
    key: "cn_en",
    title: "中英切换",
    desc: "Ctrl+Space 切换中/英文输入（系统级输入法开关，始终启用）",
    switchable: false,
  },
  {
    key: "full_half",
    title: "全半角切换",
    desc: "Shift+Space 切换全角/半角（系统级）。全角字符占两个英文字符宽度，如「，」是全角、「,」是半角",
    switchable: false,
  },
  {
    key: "punct",
    title: "中英标点切换",
    desc: "按一下 Shift 切换中文/英文标点（中文态下符号键上屏全角「，。」或半角「,.」，英文态按 Shift 不生效）；Ctrl+. 也可切换",
    switchable: true,
  },
  {
    key: "page",
    title: "候选翻页快捷键",
    desc: "PageUp/PageDown、↑↓←→、-/= 候选词翻页",
    switchable: true,
  },
];

function Row({
  title,
  desc,
  checked,
  switchable,
  onChange,
}: {
  title: string;
  desc: string;
  checked: boolean;
  switchable: boolean;
  onChange: (v: boolean) => void;
}) {
  return (
    <div className="flex items-center justify-between gap-6 py-3">
      <div className="min-w-0 flex-1">
        <div className="text-sm font-medium">{title}</div>
        <div className="mt-0.5 text-xs text-muted-foreground">{desc}</div>
      </div>
      {switchable ? (
        <Switch checked={checked} onCheckedChange={onChange} />
      ) : (
        <span className="shrink-0 rounded-full bg-muted px-2.5 py-1 text-xs text-muted-foreground">
          系统级
        </span>
      )}
    </div>
  );
}

export default function ShortcutsPage({ state }: { state: AppState }) {
  const [vals, setVals] = useState({
    cn_en: state.shortcut_cn_en,
    full_half: state.shortcut_full_half,
    punct: state.shortcut_punct,
    page: state.shortcut_page,
    remember_window_mode: state.remember_window_mode,
    backspace_undo_commit: state.backspace_undo_commit,
  });
  const [saved, setSaved] = useState(false);

  const flash = () => {
    setSaved(true);
    window.setTimeout(() => setSaved(false), 1500);
  };

  const update = (key: keyof typeof vals, v: boolean) => {
    const next = { ...vals, [key]: v };
    setVals(next);
    api
      .shortcuts(next)
      .then(flash)
      .catch(() => flash());
  };

  return (
    <div className="mx-auto w-full max-w-3xl space-y-6">
      <div className="flex items-center justify-between">
        <div>
          <h2 className="text-[26px] font-bold tracking-[-0.03em]">快捷键</h2>
          <p className="mt-0.5 text-sm text-muted-foreground">
            快捷键随「应用并重新部署」写入注册表并重启后端生效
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

      <CollapsibleCard title="快捷键设置" desc="系统级快捷键始终可用；以下可开关的快捷键即时生效">
        <CardContent className="divide-y">
          {SHORTCUT_DEFS.map((s) => (
            <Row
              key={s.key}
              title={s.title}
              desc={s.desc}
              switchable={s.switchable}
              checked={vals[s.key]}
              onChange={(v) => update(s.key, v)}
            />
          ))}
        </CardContent>
      </CollapsibleCard>

      <CollapsibleCard
        title="输入行为"
        desc="切换窗口时的中/英状态，以及退格的作用方式"
      >
        <CardContent className="divide-y">
          <Row
            title="记住每个窗口的中英文状态"
            desc="开着：记事本切成英文、微信切成中文，切来切去各自不变。关掉：切窗口不改中英文，全局共用一个状态（跟微软拼音一致）"
            switchable
            checked={vals.remember_window_mode}
            onChange={(v) => update("remember_window_mode", v)}
          />
          <Row
            title="退格回溯上一次输入"
            desc="开着：字上屏后按退格，若这一段还有拼音没上完，把整串退回候选区重选。关掉：退格只删正文，不弹旧拼音。整段已经输出完了按退格不会回溯"
            switchable
            checked={vals.backspace_undo_commit}
            onChange={(v) => update("backspace_undo_commit", v)}
          />
        </CardContent>
      </CollapsibleCard>
    </div>
  );
}
