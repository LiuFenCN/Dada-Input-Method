import { useEffect, useRef, useState } from "react";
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
  /** 列表前缀标签（固定/自研/可选/自定义）。
   *  【v195】显式给出而不是按 type 猜 —— 自研词库拆成「常用」「生僻字」两层后，
   *  两者 type 都是 fixed、却要显示成「自研」，靠 type 推导表达不了。 */
  tag: string;
  /** 副标题：说明这个库是什么（不再拼「基础静态词库」这种笼统词） */
  desc: string;
  enabled: boolean;
  deletable: boolean;
  readonly?: boolean;
  /** 【v195】可启用/禁用（生僻字词库用；其余 fixed 项为必需，不可关） */
  toggleable?: boolean;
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
      // 【v188】保留已有自定义词库的 count，不能写死 0。
      // 此前每次 sync 都把 count 重置为 0，导致「导入词库后」明明有词条、
      // 刷新页面后又变 0 条 —— 用户反馈「词条数量感觉不更新了」。
      const prevCount = new Map(
        old.filter((i) => i.type === "custom").map((i) => [i.key, i.count]),
      );
      const kept = old.filter((i) => i.type !== "custom");
      return kept.concat(
        list.map<DictItem>((cd) => ({
          key: cd.id,
          type: "custom",
          name: cd.name,
          tag: "自定义",
          desc: cd.enabled ? "已启用" : "未启用",
          enabled: cd.enabled,
          deletable: true,
          // 新导入的词库先记 0，随后 refreshCounts() 会用后端真实值覆盖
          count: prevCount.get(cd.id) ?? 0,
        })),
      );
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
      if (item.key === "rare") {
        // 【v195】生僻字词库开关。后端改注册表 LoadRareDict 后会**重启解码引擎**
        // （daemon 只在启动时读该值），所以这里要等它重新就绪，约 3 秒。
        const next = !item.enabled;
        await api.dictRare(next);
        setItems((old) =>
          old.map((i) =>
            i.key === "rare"
              ? { ...i, enabled: next, desc: next ? "扩展静态词库 · 生僻字词" : "扩展静态词库 · 已禁用（生僻词打不出）" }
              : i,
          ),
        );
        flash(
          next
            ? "生僻字词库已启用（引擎重新加载中，约 3 秒）"
            : "生僻字词库已禁用，省下约 45.7 万条的内存",
        );
      } else if (item.type === "opt") {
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
    const ent = browse.entries[idx];
    try {
      // 【v195】带上条目内容：后端据此**按内容**精确删除，
      // 避免快照索引错位删错词，也不会把 daemon 新学的条目一起抹掉。
      await api.dictEntryDelete(
        browse.id,
        idx,
        ent ? { mode: ent.mode, key: ent.key, word: ent.word } : undefined,
      );
      setBrowse({
        ...browse,
        entries: browse.entries.filter((_, i) => i !== idx),
      });
      // 【v188 词条数刷新】删除词条后重新拉 state，让列表里的「N 条词条」立刻 -1。
      // 此前只改了 browse 视图里的 entries，列表页的计数是首次渲染时的快照，
      // 永远停在旧值 —— 用户反馈「词条数量感觉不更新了」。
      await refreshCounts();
      flash("已删除该词条");
    } catch (e) {
      setError(String(e));
    }
  };

  /// 重新拉取后端 state 并同步到列表。
  /// dict_counts 由后端实时统计词库文件（config.rs::dict_counts），
  /// 前端必须重新请求才能拿到新值 —— 本地无法推算。
  const refreshCounts = async () => {
    try {
      const s = await api.state();
      setItems((old) =>
        old.map((i) => {
          const idx = itemIndexOf(old, i);
          // idx<0 = 未识别项，保留原值（绝不能写成 counts[-1] → undefined）
          if (idx < 0) return i;
          return { ...i, count: s.dict_counts?.[idx] ?? i.count };
        }),
      );
      // 自定义词库启用态可能同时变化，一并同步
      syncEnabledDicts(s.enabled_dicts);
    } catch {
      // 刷新失败不打断主流程（删除已成功），保留旧计数即可
    }
  };

  const clearUserDict = async () => {
    if (!window.confirm("确定清空整个自学习词库？此操作不可撤销。")) {
      return;
    }
    try {
      await api.dictClear();
      setBrowse((b) => (b ? { ...b, entries: [] } : b));
      // 同 deleteEntry：清空后计数应立刻归零
      await refreshCounts();
      flash("自学习词库已清空");
    } catch (e) {
      setError(String(e));
    }
  };

  const compactUserDict = async () => {
    if (
      !window.confirm(
        "将合并重复/冗余词条：\n• 连续同字归一（如「啊啊啊…」→「啊啊」），并丢弃「单音节→单字」噪声；\n• 只被唯一更长词条包含的短词（如「我们一起」只在「我们一起出去玩」里）折进长词的拆分标签，词频并入长词；\n  长词仍只有一条记录，但保留多种拆分方式，打 short 拼音（women / womenyiqi）照常命中对应片段；\n• 有多个分支的公共前缀（如「我们」接很多不同长句）和固定到首位的词保持不动。\n\n继续？",
      )
    ) {
      return;
    }
    try {
      const before = browse?.entries.length ?? 0;
      await api.dictCompact();
      const b = await api.dictBrowse("");
      setBrowse((cur) => (cur ? { ...cur, entries: b.entries } : cur));
      await refreshCounts();
      const after = b.entries.length;
      flash(before > after ? `已合并词条：${before} → ${after}` : "没有可合并的重复词条");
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
      // 刷新自定义词库 + 词条计数（后端 dict_counts 实时统计词库文件）
      const s = await api.state();
      syncCustomDicts(s.custom_dicts);
      await refreshCounts();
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

  // 【v188】state prop 变化时（父组件重新拉到 /api/state）同步词条计数。
  // 此前 items 是 useState(() => buildItems(state)) 的一次性快照，父组件即使
  // 刷新了 state，本页列表的「N 条词条」也永远停在首次渲染的值。
  // 用 dict_counts 参与依赖，只在计数真正变化时重建，避免每次渲染都动 items。
  const countsKey = (state.dict_counts || []).join(",");
  useEffect(() => {
    setItems((old) => {
      const counts = state.dict_counts || [];
      let changed = false;
      const next = old.map((i) => {
        const idx = itemIndexOf(old, i);
        if (idx < 0) return i;
        const c = counts[idx] ?? i.count;
        if (c !== i.count) changed = true;
        return { ...i, count: c };
      });
      return changed ? next : old;
    });
  }, [countsKey]);

  return (
    <div className="mx-auto w-full max-w-4xl space-y-6">
      <div className="flex items-center justify-between">
        <div>
          <h2 className="text-[26px] font-bold tracking-[-0.03em]">词库管理</h2>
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
            <CardTitle className="flex flex-wrap items-center justify-between gap-2">
              <span>
                {browse.name}
                {browse.readonly && (
                  <span className="ml-2 rounded-full bg-muted px-2 py-0.5 text-xs font-normal text-muted-foreground">
                    只读
                  </span>
                )}
              </span>
              {/* 【v400】合并/清空按钮放在列表顶部工具栏：之前放在 1.6 万条列表末尾，要滚到底才能看到 */}
              {browse.id === "" && browse.entries.length > 0 && (
                <span className="flex items-center gap-2">
                  <Button size="sm" variant="outline" onClick={compactUserDict}>
                    合并重复词条
                  </Button>
                  <Button size="sm" variant="destructive" onClick={clearUserDict}>
                    清空词库
                  </Button>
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
              {/* 【v191】加「刷新」按钮：自学习词条数由后端实时统计词库文件，
                  而这些文件由 daemon 在失焦/空闲时写入 —— 页面停留不动时数字
                  不会自己变。用户打完字想确认学没学到，点一下即可重算，
                  不必关掉重开设置窗。 */}
              <CardTitle className="flex items-center justify-between">
                <span>词库列表</span>
                <Button size="sm" variant="outline" onClick={() => refreshCounts()}>
                  刷新词条数
                </Button>
              </CardTitle>
              <CardDescription>
                自研词库分两层：<b>常用词库</b>（启动即加载，必需）与 <b>生僻字词库</b>（可禁用省内存）。
                固定词库不可删除；可选/自定义词库可启用·禁用。静态词库不提供词条管理，避免加载数万行卡顿
              </CardDescription>
            </CardHeader>
            <CardContent className="space-y-2">
              {items.map((item, i) => (
                <div
                  key={item.key + i}
                  className="glass-row flex cursor-pointer items-center justify-between px-3 py-2"
                  data-selected={sel === i}
                  onClick={() => setSel(i)}
                >
                  <div className="min-w-0">
                    <div className="text-sm font-medium">
                      <span className="mr-1.5 rounded-md border border-border/60 bg-foreground/5 px-1.5 py-0.5 align-middle text-[10px] font-normal text-muted-foreground">
                        {item.tag}
                      </span>
                      {item.name}
                    </div>
                    <div className="text-xs text-muted-foreground">
                      {item.desc} · {item.count.toLocaleString()} 条词条
                    </div>
                  </div>
                  <div className="flex shrink-0 items-center gap-2">
                    {(item.type !== "fixed" || item.toggleable) && (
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
                    {/* 静态词库不提供管理（避免一次加载数十万行卡死） */}
                    {!item.readonly && (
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
                    )}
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

/// item 在 dict_counts 中的下标。
/// 必须与 buildItems 的 push 顺序严格一致：
///   【v195】0=自学习, 1=常用词库(core.dict), 2=生僻字词库(core_rare.dict),
///           3..3+n=可选(n=opt 数), 之后=自定义(按列表序)。
/// 后端 config.rs::dict_counts 的顺序必须与此完全一致，否则数字会串位。
///
/// 【上一版 bug】fixed 分支写成 `if (i.key === "") return 0;`，
/// **没有比较 i === target** —— 于是对任意 target，循环第一项（自学习，key=""）
/// 就立即 return 0，所有词库全部取到 counts[0]，界面上每个词库都显示同一个数字
/// （用户截图：全部 18,920 条）。必须只在命中 target 时返回。
///
/// 返回 -1 = 未找到（调用方应保留原值，不要写成 counts[-1]）。
function itemIndexOf(items: DictItem[], target: DictItem): number {
  let opt = 0;
  let custom = 0;
  for (const i of items) {
    if (i.type === "fixed") {
      // 只对目标项返回；其余 fixed 项不参与 opt/custom 计数
      if (i === target) {
        if (i.key === "") return 0; // 自学习
        if (i.key === "base") return 1; // 常用词库 core.dict
        if (i.key === "rare") return 2; // 生僻字词库 core_rare.dict
        return -1;
      }
    } else if (i.type === "opt") {
      if (i === target) return 3 + opt;
      opt += 1;
    } else {
      // 自定义项排在所有可选之后，此时 opt 已是总数，可直接用
      if (i === target) return 3 + opt + custom;
      custom += 1;
    }
  }
  return -1;
}

function buildItems(state: AppState): DictItem[] {
  const counts = state.dict_counts || [];
  const items: DictItem[] = [];
  items.push({
    key: "",
    type: "fixed",
    name: "自学习词库",
    tag: "固定",
    desc: "个人动态词库",
    enabled: true,
    deletable: false,
    count: counts[0] ?? 0,
  });
  // 【v195】自研词库是**分层**的，必须分开显示：
  //   常用词库 core.dict（10.99 万条，含 1.22 万单字）—— 引擎启动即加载，不可关
  //   生僻字词库 core_rare.dict（45.7 万条）—— 可禁用省内存，代价是生僻词打不出
  items.push({
    key: "base",
    type: "fixed",
    name: "常用词库",
    tag: "自研",
    desc: "核心静态词库 · 常用字词",
    enabled: true,
    deletable: false,
    readonly: true,
    count: counts[1] ?? 0,
  });
  items.push({
    key: "rare",
    type: "fixed",
    name: "生僻字词库",
    tag: "自研",
    desc: "扩展静态词库 · 生僻字词",
    enabled: state.rare_dict_enabled,
    deletable: false,
    readonly: true,
    toggleable: true,
    count: counts[2] ?? 0,
  });
  state.dict_opt_ids.forEach((id, i) => {
    items.push({
      key: id,
      type: "opt",
      name: state.dict_opt_names[i] || id,
      tag: "可选",
      desc: dictIdEnabled(state.enabled_dicts, id) ? "已启用" : "未启用",
      enabled: dictIdEnabled(state.enabled_dicts, id),
      deletable: false,
      readonly: true,
      count: counts[3 + i] ?? 0,
    });
  });
  state.custom_dicts.forEach((cd, j) => {
    items.push({
      key: cd.id,
      type: "custom",
      name: cd.name,
      tag: "自定义",
      desc: cd.enabled ? "已启用" : "未启用",
      enabled: cd.enabled,
      deletable: true,
      count: counts[3 + state.dict_opt_ids.length + j] ?? 0,
    });
  });
  return items;
}
