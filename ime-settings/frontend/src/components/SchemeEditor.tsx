import { useEffect, useMemo, useState } from "react";
import { api } from "@/lib/api";
import type { ColorScheme } from "@/types";
import { cn } from "@/lib/utils";
import { Input } from "@/components/ui/input";
import { Button } from "@/components/ui/button";

// 与 ime-settings 后端 COLOR_FIELDS 一致（含中文名，供编辑面板展示）
const COLOR_FIELDS: { key: string; label: string }[] = [
  { key: "back_color", label: "窗口背景" },
  { key: "candidate_back_color", label: "候选背景" },
  { key: "text_color", label: "拼音/组字区文字" },
  { key: "candidate_text_color", label: "候选文字" },
  { key: "hilited_back_color", label: "高亮条背景" },
  { key: "hilited_candidate_back_color", label: "高亮候选背景" },
  { key: "hilited_text_color", label: "高亮拼音/组字区文字" },
  { key: "hilited_candidate_text_color", label: "高亮候选文字" },
  { key: "hilited_label_text_color", label: "高亮序号" },
  { key: "hilited_comment_text_color", label: "高亮拼音注释" },
  { key: "label_color", label: "候选序号" },
  { key: "comment_text_color", label: "拼音注释" },
  { key: "border_color", label: "边框" },
  { key: "shadow_color", label: "阴影" },
  { key: "prevpage_color", label: "上一页箭头" },
  { key: "nextpage_color", label: "下一页箭头" },
];

// 候选窗预览：用方案真实颜色画一个缩小版的候选窗 mock
function SchemePreview({ colors }: { colors: Record<string, string> }) {
  const c = (k: string, fallback: string) => colors[k] || fallback;
  return (
    <div className="pointer-events-none space-y-2">
      {/* 主色调色条：直观展示该主题的背景/高亮/候选文字色 */}
      <div className="flex h-2.5 w-full overflow-hidden rounded-full">
        <div style={{ background: c("back_color", "#ffffff"), width: "34%" }} />
        <div style={{ background: c("hilited_back_color", "#4c6ef5"), width: "33%" }} />
        <div style={{ background: c("hilited_candidate_back_color", "#07c160"), width: "33%" }} />
      </div>
      <div
        className="relative w-full rounded-lg border p-3"
        style={{
          background: c("back_color", "#ffffff"),
          borderColor: c("border_color", "#e2e8f0"),
          boxShadow: `0 4px 14px ${c("shadow_color", "#00000022")}`,
        }}
      >
        {/* 组字区（拼音） */}
        <div
          className="mb-2 text-sm"
          style={{ color: c("text_color", "#1e293b") }}
        >
          ni&nbsp;hao
        </div>
        {/* 高亮候选 */}
        <div
          className="flex items-center gap-2 rounded-md px-2 py-1 text-sm"
          style={{ background: c("hilited_candidate_back_color", "#07c160") }}
        >
          <span
            className="w-4 text-xs"
            style={{ color: c("hilited_label_text_color", "#ffffff") }}
          >
            1
          </span>
          <span
            className="text-[15px]"
            style={{ color: c("hilited_candidate_text_color", "#ffffff") }}
          >
            你好
          </span>
          <span
            className="text-xs"
            style={{ color: c("hilited_comment_text_color", "#c7d2fe") }}
          >
            nǐ hǎo
          </span>
        </div>
        {/* 普通候选 */}
        <div className="flex items-center gap-2 px-2 py-1 text-sm">
          <span
            className="w-4 text-xs"
            style={{ color: c("label_color", "#94a3b8") }}
          >
            2
          </span>
          <span
            className="text-[15px]"
            style={{ color: c("candidate_text_color", "#334155") }}
          >
            妮好
          </span>
          <span
            className="text-xs"
            style={{ color: c("comment_text_color", "#94a3b8") }}
          >
            nī hǎo
          </span>
        </div>
      </div>
    </div>
  );
}

export default function SchemeEditor({
  current,
  onApply,
}: {
  current: string;
  onApply: (id: string) => void;
}) {
  const [schemes, setSchemes] = useState<ColorScheme[]>([]);
  const [selected, setSelected] = useState<string>(current);
  const [editing, setEditing] = useState<Record<string, string>>({});
  const [saving, setSaving] = useState(false);
  const [msg, setMsg] = useState<string>("");
  const [newOpen, setNewOpen] = useState(false);
  const [newName, setNewName] = useState("");
  const [creating, setCreating] = useState(false);

  // 拉取全部方案（含每个颜色的当前值）
  useEffect(() => {
    api
      .schemes()
      .then((list) => {
        setSchemes(list);
        const cur = list.find((s) => s.id === current) || list[0];
        if (cur) {
          setSelected(cur.id);
          setEditing({ ...cur.colors });
        }
      })
      .catch(() => setMsg("读取配色方案失败"));
  }, [current]);

  const selectedScheme = useMemo(
    () => schemes.find((s) => s.id === selected),
    [schemes, selected],
  );

  const previewColors = useMemo(() => {
    const base = { ...editing };
    // 未编辑的颜色回退到方案原值
    if (selectedScheme) {
      for (const k of Object.keys(selectedScheme.colors)) {
        if (!base[k]) base[k] = selectedScheme.colors[k];
      }
    }
    return base;
  }, [editing, selectedScheme]);

  const select = (id: string) => {
    setSelected(id);
    const s = schemes.find((x) => x.id === id);
    if (s) setEditing({ ...s.colors });
    onApply(id);
  };

  const setColor = (key: string, value: string) => {
    setEditing((prev) => ({ ...prev, [key]: value }));
  };

  const save = async () => {
    if (!selected) return;
    setSaving(true);
    setMsg("");
    try {
      await api.saveScheme(selected, editing);
      // 保存后刷新列表（服务端写回 weasel.yaml），并把当前方案置为选中
      const list = await api.schemes();
      setSchemes(list);
      setMsg("已保存，立即生效");
      window.setTimeout(() => setMsg(""), 2000);
    } catch {
      setMsg("保存失败");
    } finally {
      setSaving(false);
    }
  };

  const create = async () => {
    const name = newName.trim();
    if (!name || creating) return;
    setCreating(true);
    setMsg("");
    try {
      // 以当前编辑中的整套颜色为底稿，另存为一个新的自定义方案
      const created = await api.createScheme(name, previewColors);
      const list = await api.schemes();
      setSchemes(list);
      setSelected(created.id);
      const fresh = list.find((s) => s.id === created.id);
      setEditing({ ...(fresh ? fresh.colors : previewColors) });
      setNewOpen(false);
      setNewName("");
      onApply(created.id);
      setMsg(`已新增配色「${name}」并应用`);
      window.setTimeout(() => setMsg(""), 2500);
    } catch {
      setMsg("新增配色失败");
    } finally {
      setCreating(false);
    }
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="text-xs text-muted-foreground">
          点击方案卡片切换；编辑颜色后点「保存配色」保存到该方案
        </div>
        {!newOpen && (
          <Button
            size="sm"
            variant="outline"
            onClick={() => {
              setNewOpen(true);
              setNewName("");
            }}
          >
            ＋ 新增配色
          </Button>
        )}
      </div>
      {newOpen && (
        <div className="flex flex-wrap items-center gap-2 rounded-lg border border-dashed p-2.5">
          <span className="text-xs text-muted-foreground">新增配色</span>
          <Input
            autoFocus
            value={newName}
            onChange={(e) => setNewName(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") create();
              if (e.key === "Escape") setNewOpen(false);
            }}
            placeholder="输入配色名称，如 我的微信绿"
            className="h-7 min-w-0 flex-1 text-xs"
          />
          <Button size="sm" onClick={create} disabled={!newName.trim() || creating}>
            {creating ? "创建中…" : "从当前颜色新建并应用"}
          </Button>
          <Button size="sm" variant="ghost" onClick={() => setNewOpen(false)} disabled={creating}>
            取消
          </Button>
          <div className="w-full text-[11px] text-muted-foreground">
            会复制上方当前编辑的全部颜色作为新方案，创建后可继续调整并保存。
          </div>
        </div>
      )}
      {/* 方案选择卡片（带预览），限高滚动 */}
      <div className="max-h-[460px] overflow-y-auto rounded-lg border border-input pr-1">
        <div className="grid grid-cols-1 gap-3 p-3 sm:grid-cols-2">
          {schemes.map((s) => {
            const active = s.id === selected;
            return (
              <button
                key={s.id}
                onClick={() => select(s.id)}
                className={cn(
                  "rounded-lg border p-3 text-left transition-colors",
                  active
                    ? "border-primary bg-primary/5 ring-1 ring-primary"
                    : "border-input hover:bg-accent/60",
                )}
              >
                <div className="mb-2 flex items-center justify-between">
                  <span className="text-sm font-medium">{s.name || s.id}</span>
                  {active && (
                    <span className="rounded-full bg-primary/15 px-2 py-0.5 text-xs text-primary">
                      使用中
                    </span>
                  )}
                </div>
                <SchemePreview colors={s.colors} />
              </button>
            );
          })}
        </div>
      </div>

      {/* 颜色编辑面板 */}
      {selectedScheme && (
        <div className="rounded-lg border p-4">
          <div className="mb-3 flex items-center justify-between">
            <div className="text-sm font-medium">
              编辑「{selectedScheme.name || selectedScheme.id}」
            </div>
            <Button size="sm" onClick={save} disabled={saving}>
              {saving ? "保存中…" : "保存配色"}
            </Button>
          </div>
          <div className="flex flex-col gap-4 lg:flex-row">
            {/* 左边：颜色编辑 */}
            <div className="min-w-0 flex-1">
              <div className="grid grid-cols-1 gap-x-8 gap-y-2 sm:grid-cols-2">
                {COLOR_FIELDS.map((f) => {
                  const val = previewColors[f.key] || "#000000";
                  return (
                    <label
                      key={f.key}
                      className="flex cursor-pointer items-center gap-2 rounded-md px-1 py-1.5 hover:bg-accent/50"
                    >
                      <input
                        type="color"
                        value={val}
                        onChange={(e) => setColor(f.key, e.target.value)}
                        className="h-7 w-9 cursor-pointer rounded border border-input bg-transparent p-0.5"
                      />
                      <span className="min-w-0 flex-1 truncate text-xs">
                        {f.label}
                      </span>
                      <Input
                        value={val}
                        onChange={(e) => setColor(f.key, e.target.value)}
                        onKeyDown={(e) => e.key === "Enter" && save()}
                        className="h-7 w-20 font-mono text-xs"
                      />
                    </label>
                  );
                })}
              </div>
              {msg && (
                <div className="mt-2 text-xs text-emerald-600">{msg}</div>
              )}
            </div>
            {/* 右边：实时预览（sticky 固定，编辑时始终可见） */}
            <div className="w-full shrink-0 lg:w-80">
              <div className="lg:sticky lg:top-4">
                <SchemePreview colors={previewColors} />
                <p className="mt-2 text-center text-xs text-muted-foreground">
                  实时预览：上方为高亮候选、下方为普通候选，配色保存后即时应用到输入法
                </p>
              </div>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
