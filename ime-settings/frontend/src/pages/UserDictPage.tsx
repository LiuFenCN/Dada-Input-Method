import { useRef, useState } from "react";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Button } from "@/components/ui/button";
import { api } from "@/lib/api";
import type { AppState, CustomDict, UserDictEntry } from "@/types";
import { cn } from "@/lib/utils";

interface DictItem {
  key: string;
  type: "fixed" | "opt" | "custom";
  name: string;
  enabled: boolean;
  deletable: boolean;
  readonly?: boolean;
  count: number;
}

export default function UserDictPage({ state }: { state: AppState }) {
  const [items, setItems] = useState<DictItem[]>(() => buildItems(state));
  const [customDicts, setCustomDicts] = useState<CustomDict[]>(state.custom_dicts);
  const [enabledDicts, setEnabledDicts] = useState<string>(state.enabled_dicts);
  const [sel, setSel] = useState(0);
  const [view, setView] = useState<"list" | "entries">("list");
  const [browse, setBrowse] = useState<{
    id: string;
    name: string;
    readonly: boolean;
    entries: UserDictEntry[];
  } | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [importing, setImporting] = useState(false);
  const [importName, setImportName] = useState("");
  const fileRef = useRef<HTMLInputElement>(null);

  const flash = (msg?: string) => {
    setStatus(msg || "已生效");
    window.setTimeout(() => setStatus(null), 2000);
  };

  const syncCustomDicts = (list: CustomDict[]) => {
    setCustomDicts(list);
    setItems((old) => {
      const next = old
        .filter((i) => i.type !== "custom")
        .concat(
          list.map<DictItem>((cd) => ({
            key: cd.id,
            type: "custom",
            name: cd.name,
            enabled: cd.enabled,
            deletable: true,
            count: 0,
          })),
        );
      return next;
    });
  };

  const syncEnabledDicts = (ids: string) => {
    setEnabledDicts(ids);
    setItems((old) =>
      old.map((i) => {
        if (i.type === "opt") {
          return { ...i, enabled: dictIdEnabled(ids, i.key) };
        }
        return i;
      }),
    );
  };

  const toggleItem = async (item: DictItem) => {
    try {
      if (item.type === "opt") {
        const cur = enabledDicts;
        const next = toggleOptId(cur, item.key);
        await api.dictEnabled(next);
        syncEnabledDicts(next);
        flash(`${item.name}已${dictIdEnabled(next, item.key) ? "启用" : "禁用"}`);
      } else if (item.type === "custom") {
        const next = customDicts.map((cd) =>
          cd.id === item.key ? { ...cd, enabled: !cd.enabled } : cd,
        );
        await api.dictCustom(next);
        syncCustomDicts(next);
        flash(`${item.name}已${item.enabled ? "禁用" : "启用"}`);
      }
    } catch (e) {
      setError(String(e));
    }
  };

  const removeCustom = async (item: DictItem) => {
    if (!window.confirm(`确定删除自定义词库「${item.name}」？将同时移除词库文件。`)) {
      return;
    }
    try {
      await api.dictRemove(item.key);
      const next = customDicts.filter((cd) => cd.id !== item.key);
      syncCustomDicts(next);
      if (sel >= items.length - 1) setSel(Math.max(0, sel - 1));
      flash(`已删除「${item.name}」`);
    } catch (e) {
      setError(String(e));
    }
  };

  const openEntries = async (item: DictItem) => {
    try {
      const b = await api.dictBrowse(item.key);
      setBrowse({
        id: item.key,
        name: item.name,
        readonly: b.readonly,
        entries: b.entries,
      });
      setView("entries");
    } catch (e) {
      setError(String(e));
    }
  };

  const deleteEntry = async (idx: number) => {
    if (!browse) return;
    try {
      await api.dictEntryDelete(browse.id, idx);
      setBrowse({
        ...browse,
        entries: browse.entries.filter((_, i) => i !== idx),
      });
      flash("已删除该词条");
    } catch (e) {
      setError(String(e));
    }
  };

  const clearUserDict = async () => {
    if (!window.confirm("确定清空整个自学习词库？此操作不可撤销。")) {
      return;
    }
    try {
      await api.dictClear();
      setBrowse((b) => (b ? { ...b, entries: [] } : b));
      flash("自学习词库已清空");
    } catch (e) {
      setError(String(e));
    }
  };

  const doImport = async () => {
    const f = fileRef.current?.files?.[0];
    if (!f) return;
    const content = await f.text();
    const name = importName.trim() || f.name;
    try {
      await api.dictImport(name, content);
      setImporting(false);
      setImportName("");
      if (fileRef.current) fileRef.current.value = "";
      // 刷新自定义词库
      const s = await api.state();
      syncCustomDicts(s.custom_dicts);
      flash("词库导入成功");
    } catch (e) {
      setError(String(e));
    }
  };

  const copyPrompt = async () => {
    try {
      await navigator.clipboard.writeText(state.dict_prompt_template);
      flash("提示词模板已复制到剪贴板");
    } catch {
      flash("复制失败，请手动选择复制");
    }
  };

  const total = 8 + customDicts.length;

  return (
    <div className="mx-auto w-full max-w-4xl space-y-6">
      <div className="flex items-center justify-between">
        <div>
          <h2 className="text-xl font-semibold">词库管理</h2>
          <p className="mt-0.5 text-sm text-muted-foreground">
            {view === "list"
              ? `共 ${total} 个词库 · 修改即时生效`
              : browse
                ? `正在浏览「${browse.name}」词条（${browse.entries.length} 条）`
                : ""}
          </p>
        </div>
        <div className="flex items-center gap-2">
          <span
            className={cn(
              "rounded-full px-3 py-1 text-xs font-medium transition-all",
              status ? "bg-primary/15 text-primary" : "bg-muted text-muted-foreground",
            )}
          >
            {status || "即时生效"}
          </span>
          {view === "entries" ? (
            <Button variant="outline" size="sm" onClick={() => setView("list")}>
              返回词库列表
            </Button>
          ) : (
            <>
              <Button variant="outline" size="sm" onClick={() => setImporting((v) => !v)}>
                添加词库
              </Button>
              {importing && (
                <Button size="sm" onClick={() => fileRef.current?.click()}>
                  选择文件
                </Button>
              )}
            </>
          )}
        </div>
      </div>

      {error && (
        <div className="rounded-md border border-destructive/40 bg-destructive/10 px-3 py-2 text-sm text-destructive">
          {error}
        </div>
      )}

      {/* 添加词库面板 */}
      {importing && (
        <Card>
          <CardHeader className="pb-3">
            <CardTitle>添加词库</CardTitle>
            <CardDescription>
              选择一份 .dict.yaml 词库文件导入，导入后自动启用
            </CardDescription>
          </CardHeader>
          <CardContent className="space-y-3">
            <div className="flex items-center gap-2">
              <span className="w-16 shrink-0 text-sm text-muted-foreground">
                名称
              </span>
              <Input
                className="flex-1"
                value={importName}
                onChange={(e) => setImportName(e.target.value)}
                placeholder="留空则使用文件名"
              />
            </div>
            <input
              ref={fileRef}
              type="file"
              accept=".yaml,.txt"
              className="hidden"
              onChange={doImport}
            />
            <p className="text-xs text-muted-foreground">
              支持的格式：每行 词 + 空格/Tab + 拼音（空格分隔）+ 可选词频，如
              「星露谷 xing lu gu 100」
            </p>
          </CardContent>
        </Card>
      )}

      {view === "entries" && browse ? (
        /* 词条浏览视图 */
        <Card>
          <CardHeader className="pb-3">
            <CardTitle>
              {browse.name}
              {browse.readonly && (
                <span className="ml-2 rounded-full bg-muted px-2 py-0.5 text-xs font-normal text-muted-foreground">
                  只读
                </span>
              )}
            </CardTitle>
            <CardDescription className="break-all font-mono text-[11px]">
              {browse.id === "" ? `自学习词库文件：${state.user_dict_path}` : `词库文件：${state.dict_dir}`}
            </CardDescription>
          </CardHeader>
          <CardContent className="space-y-2">
            {browse.entries.length === 0 && (
              <div className="py-10 text-center text-sm text-muted-foreground">
                暂无词条
              </div>
            )}
            {browse.entries.map((e, i) => (
              <div
                key={i}
                className="flex items-center justify-between rounded-md border border-input px-3 py-2"
              >
                <div className="min-w-0">
                  <span className="text-sm font-medium">{e.word}</span>
                  <span className="ml-2 text-xs text-muted-foreground">
                    {e.key}（词频 {e.count}）
                  </span>
                </div>
                {!browse.readonly && (
                  <Button
                    size="sm"
                    variant="ghost"
                    className="shrink-0 text-muted-foreground hover:text-destructive"
                    onClick={() => deleteEntry(i)}
                  >
                    删除
                  </Button>
                )}
              </div>
            ))}
            <div className="flex justify-end gap-2 pt-2">
              {browse.id === "" && browse.entries.length > 0 && (
                <Button size="sm" variant="destructive" onClick={clearUserDict}>
                  清空词库
                </Button>
              )}
              <Button size="sm" variant="outline" onClick={() => setView("list")}>
                返回
              </Button>
            </div>
          </CardContent>
        </Card>
      ) : (
        /* 词库列表视图 */
        <>
          <Card>
            <CardHeader className="pb-3">
              <CardTitle>词库列表</CardTitle>
              <CardDescription>
                固定词库（自学习/雾凇拼音）不可删除；可选/自定义词库可启用·禁用
              </CardDescription>
            </CardHeader>
            <CardContent className="space-y-2">
              {items.map((item, i) => (
                <div
                  key={item.key + i}
                  className={cn(
                    "flex cursor-pointer items-center justify-between rounded-md border px-3 py-2 transition-colors",
                    sel === i
                      ? "border-primary bg-primary/5"
                      : "border-input hover:bg-accent",
                  )}
                  onClick={() => setSel(i)}
                >
                  <div className="min-w-0">
                    <div className="text-sm font-medium">
                      {item.type === "fixed"
                        ? "固定 "
                        : item.type === "opt"
                          ? "可选 "
                          : "自定义 "}
                      {item.name}
                    </div>
                    <div className="text-xs text-muted-foreground">
                      {item.type === "fixed"
                        ? item.key === ""
                          ? "个人动态词库 · "
                          : "基础静态词库 · "
                        : item.enabled
                          ? "已启用 · "
                          : "未启用 · "}
                      {item.count.toLocaleString()} 条词条
                    </div>
                  </div>
                  <div className="flex shrink-0 items-center gap-2">
                    {item.type !== "fixed" && (
                      <Button
                        size="sm"
                        variant={item.enabled ? "outline" : "default"}
                        onClick={(e) => {
                          e.stopPropagation();
                          toggleItem(item);
                        }}
                      >
                        {item.enabled ? "禁用" : "启用"}
                      </Button>
                    )}
                    <Button
                      size="sm"
                      variant="outline"
                      onClick={(e) => {
                        e.stopPropagation();
                        openEntries(item);
                      }}
                    >
                      管理词条
                    </Button>
                    {item.deletable && (
                      <Button
                        size="sm"
                        variant="ghost"
                        className="text-muted-foreground hover:text-destructive"
                        onClick={(e) => {
                          e.stopPropagation();
                          removeCustom(item);
                        }}
                      >
                        删除自定义
                      </Button>
                    )}
                  </div>
                </div>
              ))}
            </CardContent>
          </Card>

          {/* 词库格式说明 + AI 提示词 */}
          <Card>
            <CardHeader className="pb-3">
              <CardTitle className="flex items-center justify-between">
                <span>词库格式 & AI 提示词</span>
                <Button size="sm" variant="outline" onClick={copyPrompt}>
                  复制模板
                </Button>
              </CardTitle>
              <CardDescription>
                自学习词库记录你常选的词并提高排序权重；词库内容需符合 Rime
                词库格式
              </CardDescription>
            </CardHeader>
            <CardContent className="space-y-3 text-sm">
              <div className="rounded-md bg-muted/60 p-3 text-xs leading-relaxed text-muted-foreground">
                <div className="mb-1 font-medium text-foreground">词库格式</div>
                <div>
                  每行一条：词 &lt;空格/Tab&gt; 拼音（音节空格分隔）&lt;可选&gt;
                  词频。示例：星露谷 xing lu gu 100
                </div>
              </div>
              <div className="rounded-md border border-dashed border-input bg-muted/30 p-3 font-mono text-xs leading-relaxed text-muted-foreground">
                {state.dict_prompt_template}
              </div>
            </CardContent>
          </Card>
        </>
      )}
    </div>
  );
}

// ============ 工具函数 ============

function dictIdEnabled(list: string, id: string): boolean {
  if (list === "" || list === null) return true;
  if (list === "NONE") return false;
  return ("," + list + ",").includes("," + id + ",");
}

function toggleOptId(cur: string, id: string): string {
  if (cur === "" || cur === null) {
    // 当前默认全启用 → 禁用该项：其余全量
    return ["idiom", "place", "name", "net", "poem", "tech"]
      .filter((x) => x !== id)
      .join(",");
  }
  if (cur === "NONE") {
    return id;
  }
  const arr = cur.split(",").filter((x) => x && x !== "NONE");
  if (arr.includes(id)) {
    const next = arr.filter((x) => x !== id);
    return next.length === 0 ? "NONE" : next.join(",");
  }
  arr.push(id);
  return arr.join(",");
}

function buildItems(state: AppState): DictItem[] {
  const counts = state.dict_counts || [];
  const items: DictItem[] = [];
  items.push({
    key: "",
    type: "fixed",
    name: "自学习词库",
    enabled: true,
    deletable: false,
    count: counts[0] ?? 0,
  });
  items.push({
    key: "base",
    type: "fixed",
    name: "雾凇拼音",
    enabled: true,
    deletable: false,
    readonly: true,
    count: counts[1] ?? 0,
  });
  state.dict_opt_ids.forEach((id, i) => {
    items.push({
      key: id,
      type: "opt",
      name: state.dict_opt_names[i] || id,
      enabled: dictIdEnabled(state.enabled_dicts, id),
      deletable: false,
      readonly: true,
      count: counts[2 + i] ?? 0,
    });
  });
  state.custom_dicts.forEach((cd, j) => {
    items.push({
      key: cd.id,
      type: "custom",
      name: cd.name,
      enabled: cd.enabled,
      deletable: true,
      count: counts[2 + state.dict_opt_ids.length + j] ?? 0,
    });
  });
  return items;
}
