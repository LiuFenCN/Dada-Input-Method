import { useState } from "react";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { api } from "@/lib/api";
import type { AppState, Phrase } from "@/types";
import { cn } from "@/lib/utils";

// 界面模型：一个「触发文本」对应多行「常用语文本」（每行一条）；
// 触发文本字段支持多个（逗号/空格分隔），保存时各自展开，实现一触发多词条 + 一词条多触发。
interface PhraseGroup {
  triggers: string;
  texts: string;
}

// 预置常用语（通用模板，不含个人隐私，用户可自行修改）
const PRESET_GROUPS: PhraseGroup[] = [
  { triggers: "@", texts: "qq.com\n163.com\n126.com\ngmail.com\noutlook.com" },
  { triggers: "em,mail", texts: "你的邮箱@example.com\n工作邮箱@example.com" },
  { triggers: "addr,dz", texts: "收货地址一\n收货地址二" },
  { triggers: "tel,sj,phone", texts: "手机号码一\n手机号码二" },
  { triggers: "wx,wechat", texts: "微信号一\n微信号二" },
  { triggers: "qq", texts: "QQ号一\nQQ号二" },
];

// 触发文本分隔符：逗号/中文逗号/空格/分号
const TRIGGER_SPLIT = /[,，;；\s]+/;

function splitTriggers(raw: string): string[] {
  return raw
    .split(TRIGGER_SPLIT)
    .map((s) => s.trim())
    .filter((s) => s.length > 0);
}

function groupPhrases(phrases: Phrase[]): PhraseGroup[] {
  // 按触发文本聚合多行词条（同一触发文本的多条文本合并成多行）
  const map = new Map<string, Set<string>>();
  for (const p of phrases) {
    const code = p.code.trim();
    if (!code || !p.text.trim()) continue;
    const set = map.get(code) ?? new Set<string>();
    set.add(p.text.trim());
    map.set(code, set);
  }
  return [...map.entries()].map(([trigger, texts]) => ({
    triggers: trigger,
    texts: [...texts].join("\n"),
  }));
}

function flattenGroups(groups: PhraseGroup[]): Phrase[] {
  const out: Phrase[] = [];
  const seen = new Set<string>();
  for (const g of groups) {
    for (const trigger of splitTriggers(g.triggers)) {
      for (const line of g.texts.split("\n")) {
        const text = line.trim();
        if (!text) continue;
        const key = `${trigger}\u0000${text}`;
        if (seen.has(key)) continue;
        seen.add(key);
        out.push({ code: trigger, text });
      }
    }
  }
  return out;
}

export default function PhrasesPage({ state }: { state: AppState }) {
  const [groups, setGroups] = useState<PhraseGroup[]>(() =>
    groupPhrases(state.phrases),
  );
  const [saved, setSaved] = useState(false);
  const [dirty, setDirty] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const flash = () => {
    setSaved(true);
    window.setTimeout(() => setSaved(false), 1500);
  };

  const update = (idx: number, field: keyof PhraseGroup, value: string) => {
    setGroups((gs) => gs.map((g, i) => (i === idx ? { ...g, [field]: value } : g)));
    setDirty(true);
    setError(null);
  };

  const add = () => {
    setGroups((gs) => [...gs, { triggers: "", texts: "" }]);
    setDirty(true);
  };

  const addPresets = () => {
    setGroups((gs) => {
      const existing = new Set(gs.map((g) => g.triggers.trim()));
      const toAdd = PRESET_GROUPS.filter((p) => !existing.has(p.triggers.trim()));
      return [...gs, ...toAdd];
    });
    setDirty(true);
  };

  const remove = (idx: number) => {
    setGroups((gs) => gs.filter((_, i) => i !== idx));
    setDirty(true);
  };

  const count = flattenGroups(groups).length;

  const save = async () => {
    const cleaned = flattenGroups(groups);
    try {
      await api.phrases(cleaned);
      setGroups(groupPhrases(cleaned));
      setDirty(false);
      setError(null);
      flash();
    } catch (e) {
      setError(String(e));
    }
  };

  return (
    <div className="mx-auto w-full max-w-3xl space-y-4">
      <div className="flex items-center justify-between">
        <div>
          <h2 className="text-[26px] font-bold tracking-[-0.03em]">常用语</h2>
          <p className="mt-0.5 text-sm text-muted-foreground">
            输入触发文本即可上屏对应词条；一个触发文本可对应多条词条，一个词条也可绑定多个触发文本
          </p>
        </div>
        <div className="flex items-center gap-2">
          <span
            className={cn(
              "rounded-full px-3 py-1 text-xs font-medium transition-all",
              saved
                ? "bg-primary/15 text-primary"
                : dirty
                  ? "bg-amber-500/15 text-amber-600"
                  : "bg-muted text-muted-foreground",
            )}
          >
            {saved ? "已保存" : dirty ? "有未保存修改" : `${count} 条`}
          </span>
          <Button onClick={addPresets} variant="outline" size="sm">
            添加预置
          </Button>
          <Button onClick={add} variant="outline" size="sm">
            添加触发词
          </Button>
          <Button onClick={save} size="sm" disabled={!dirty}>
            保存
          </Button>
        </div>
      </div>

      <Card>
        <CardHeader className="pb-3">
          <CardTitle>常用语列表</CardTitle>
          <CardDescription>
            例：触发文本「@」，常用语文本「qq.com / 163.com / 126.com」→ 输入 @
            后候选出现这些词条；触发文本「@、em」都可触发同一组词条。
          </CardDescription>
        </CardHeader>
        <CardContent className="space-y-3">
          {groups.length === 0 && (
            <div className="py-10 text-center text-sm text-muted-foreground">
              暂无常用语，点击右上角「添加触发词」或「添加预置」
            </div>
          )}
          {groups.map((g, i) => (
            <div key={i} className="rounded-lg border p-3">
              <div className="flex items-center gap-2">
                <div className="w-24 shrink-0 text-xs text-muted-foreground">
                  触发文本
                </div>
                <Input
                  className="flex-1 font-mono"
                  placeholder="多个用逗号分隔，例如：@、em、qq"
                  value={g.triggers}
                  onChange={(e) => update(i, "triggers", e.target.value)}
                />
                <Button
                  variant="ghost"
                  size="icon"
                  className="shrink-0 text-muted-foreground hover:text-destructive"
                  onClick={() => remove(i)}
                  title="删除该触发词"
                >
                  <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2">
                    <path d="M3 6h18M8 6V4a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v2m3 0v14a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V6" />
                  </svg>
                </Button>
              </div>
              <div className="mt-2 flex items-start gap-2">
                <div className="w-24 shrink-0 pt-2 text-xs text-muted-foreground">
                  常用语文本
                </div>
                <textarea
                  className="glass-field min-h-16 w-full flex-1 resize-y rounded-lg px-3 py-2 text-sm placeholder:text-muted-foreground focus-visible:outline-none disabled:cursor-not-allowed disabled:opacity-50"
                  placeholder={"每行一条词条，例如：\nqq.com\n163.com"}
                  value={g.texts}
                  onChange={(e) => update(i, "texts", e.target.value)}
                />
              </div>
            </div>
          ))}
          {error && (
            <div className="pt-2 text-sm text-destructive">保存失败：{error}</div>
          )}
        </CardContent>
      </Card>
    </div>
  );
}
