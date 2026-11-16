import { useCallback, useEffect, useState } from "react";
import { CardContent, CollapsibleCard } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Button } from "@/components/ui/button";
import { api } from "@/lib/api";
import type {
  VaultEntryFull,
  VaultEntryInfo,
  VaultEntryReq,
  VaultGroup,
  VaultStatus,
} from "@/types";
import { cn } from "@/lib/utils";

/** 点击复制到剪贴板（WebView2 场景 fallback） */
function copyText(text: string): boolean {
  if (navigator.clipboard?.writeText) {
    navigator.clipboard.writeText(text).catch(() => {});
    return true;
  }
  try {
    const ta = document.createElement("textarea");
    ta.value = text;
    document.body.appendChild(ta);
    ta.select();
    document.execCommand("copy");
    document.body.removeChild(ta);
    return true;
  } catch {
    return false;
  }
}

const EMPTY_FORM: VaultEntryReq = {
  group_path: [],
  title: "",
  username: "",
  password: "",
  url: "",
  notes: "",
};

export default function VaultPage() {
  const [status, setStatus] = useState<VaultStatus | null>(null);
  const [entries, setEntries] = useState<VaultEntryInfo[]>([]);
  const [groups, setGroups] = useState<VaultGroup[]>([]);
  const [password, setPassword] = useState("");
  const [newGroup, setNewGroup] = useState("");
  const [selGroup, setSelGroup] = useState<string[]>([]);
  const [detail, setDetail] = useState<VaultEntryFull | null>(null);
  const [form, setForm] = useState<VaultEntryReq>(EMPTY_FORM);
  const [editing, setEditing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [flash, setFlash] = useState("");
  // 数字身份（DAA）联动
  const [daaPath, setDaaPath] = useState("");
  const [daaPwd, setDaaPwd] = useState("");
  const [daaExists, setDaaExists] = useState<boolean | null>(null);
  const [daaMsg, setDaaMsg] = useState("");

  const notify = (msg: string) => {
    setFlash(msg);
    window.setTimeout(() => setFlash(""), 1500);
  };

  const refresh = useCallback(async () => {
    try {
      const s = await api.vaultStatus();
      setStatus(s);
      if (s.unlocked) {
        const [es, gs] = await Promise.all([
          api.vaultEntries().catch(() => []),
          api.vaultGroups().catch(() => []),
        ]);
        setEntries(es);
        setGroups(gs);
      } else {
        setEntries([]);
        setGroups([]);
      }
    } catch (e) {
      setError(String(e));
    }
  }, []);

  useEffect(() => {
    refresh();
  }, [refresh]);

  // DAA 库默认路径（%USERPROFILE%\.daa\daa-vault.sqlite）由后端给出
  useEffect(() => {
    api
      .vaultDaaStatus()
      .then((s) => {
        setDaaPath((p) => p || s.default_path);
        setDaaExists(s.exists);
      })
      .catch(() => {});
  }, []);

  const act = async (fn: () => Promise<unknown>, okMsg: string) => {
    setBusy(true);
    setError(null);
    try {
      await fn();
      notify(okMsg);
      await refresh();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const doCreate = () =>
    act(() => api.vaultCreate(password), "保险箱已创建并解锁");
  const doUnlock = () => act(() => api.vaultUnlock(password), "已解锁");
  const doLock = () => act(() => api.vaultLock(), "已锁定");
  const doSave = () => act(() => api.vaultSave(), "已保存并同步");

  // ---- 数字身份（DAA）联动 ----
  const runDaa = async (fn: () => Promise<string>) => {
    setBusy(true);
    setDaaMsg("");
    setError(null);
    try {
      setDaaMsg(await fn());
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const doDaaExport = () =>
    runDaa(async () => {
      const r = await api.vaultDaaExport(daaPath, daaPwd);
      setDaaExists(true);
      return `已写入 DAA 库：新增 ${r.added} · 更新 ${r.updated}（共 ${r.total} 条）`;
    });

  const doDaaImport = () =>
    runDaa(async () => {
      const r = await api.vaultDaaImport(daaPath, daaPwd);
      await refresh();
      return `已从 DAA 导入：新增 ${r.added} · 更新 ${r.updated} · 跳过 ${r.skipped}（共 ${r.total} 条）`;
    });

  const doAddGroup = () => {
    const name = newGroup.trim();
    if (!name) return;
    act(() => api.vaultAddGroup(selGroup, name), `已新建分组 ${name}`).then(() =>
      setNewGroup(""),
    );
  };

  const doDeleteGroup = (path: string[]) => {
    if (!window.confirm(`确认删除分组「${path.join("/")}」及其下全部条目？`)) return;
    act(() => api.vaultDeleteGroup(path), "分组已删除");
  };

  const doDeleteEntry = (e: VaultEntryInfo) => {
    if (!window.confirm(`确认删除条目「${e.title}」？`)) return;
    act(
      () => api.vaultDeleteEntry(e.group_path, e.title),
      "条目已删除",
    );
  };

  const openDetail = async (e: VaultEntryInfo) => {
    try {
      const full = await api.vaultGetEntry(e.group_path, e.title);
      setDetail(full);
    } catch (err) {
      setError(String(err));
    }
  };

  const startEdit = (e: VaultEntryInfo | null) => {
    if (e) {
      setForm({
        group_path: e.group_path,
        title: e.title,
        username: e.username,
        password: "",
        url: e.url,
        notes: "",
      });
      setEditing(true);
    } else {
      setForm({ ...EMPTY_FORM, group_path: selGroup });
      setEditing(true);
    }
  };

  const saveEntry = () => {
    if (!form.title.trim()) {
      setError("标题不能为空");
      return;
    }
    const isNew = !entries.some(
      (e) =>
        e.title === form.title &&
        JSON.stringify(e.group_path) === JSON.stringify(form.group_path),
    );
    act(
      () =>
        isNew
          ? api.vaultAddEntry(form)
          : api.vaultUpdateEntry(form),
      isNew ? "条目已添加" : "条目已更新",
    ).then(() => {
      setEditing(false);
      setForm(EMPTY_FORM);
    });
  };

  const groupLabel = (path: string[]) =>
    path.length ? path.join(" / ") : "（根组）";

  return (
    <div className="mx-auto w-full max-w-4xl space-y-4">
      <div className="flex items-center justify-between">
        <div>
          <h2 className="text-xl font-semibold">密码保险箱</h2>
          <p className="mt-0.5 text-sm text-muted-foreground">
            KeePass kdbx 加密存储，主密码解锁；密文随设备同步（两端主密码需一致）
          </p>
        </div>
        <span
          className={cn(
            "rounded-full px-3 py-1 text-xs font-medium transition-all",
            flash
              ? "bg-primary/15 text-primary"
              : status?.unlocked
                ? "bg-emerald-500/15 text-emerald-600 dark:text-emerald-400"
                : "bg-muted text-muted-foreground",
          )}
        >
          {flash ||
            (status?.unlocked ? "已解锁" : status?.exists ? "已锁定" : "未创建")}
        </span>
      </div>

      {error && (
        <div className="rounded-lg border border-destructive/30 bg-destructive/10 px-4 py-2.5 text-sm text-destructive">
          {error}
        </div>
      )}

      {/* 状态与解锁区 */}
      <CollapsibleCard
        title={status?.unlocked ? "保险箱已解锁" : "解锁 / 创建保险箱"}
        desc={
          status?.exists
            ? `数据文件：${status.path}（条目 ${status.entry_count} · 分组 ${status.group_count}）`
            : "首次使用请创建保险箱并设置主密码（至少 4 位）；多端同步要求所有设备主密码一致"
        }
      >
        <CardContent className="space-y-3">
          {status?.unlocked ? (
            <div className="flex flex-wrap items-center gap-2">
              <Button size="sm" variant="outline" onClick={doLock} disabled={busy}>
                锁定
              </Button>
              <Button size="sm" variant="outline" onClick={doSave} disabled={busy}>
                保存并同步
              </Button>
            </div>
          ) : (
            <div className="flex flex-wrap items-center gap-2">
              <Input
                type="password"
                className="w-64 font-mono"
                placeholder="主密码"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                onKeyDown={(e) => e.key === "Enter" && (status?.exists ? doUnlock() : doCreate())}
              />
              {status?.exists ? (
                <Button size="sm" onClick={doUnlock} disabled={busy || !password}>
                  解锁
                </Button>
              ) : (
                <Button size="sm" onClick={doCreate} disabled={busy || password.length < 4}>
                  创建保险箱
                </Button>
              )}
            </div>
          )}
        </CardContent>
      </CollapsibleCard>

      {status?.unlocked && (
        <CollapsibleCard
          title="数字身份（DAA）联动"
          desc={`与「数字身份」桌面端共用一批账号：DAA 库 ${daaExists === null ? "" : daaExists ? "已存在（导出将更新同名条目）" : "不存在（导出会按主密码就地新建）"}`}
          defaultOpen={false}
        >
          <CardContent className="space-y-3">
            <label className="block space-y-1">
              <span className="text-xs text-muted-foreground">DAA 库路径</span>
              <Input
                className="font-mono text-xs"
                placeholder="%USERPROFILE%\\.daa\\daa-vault.sqlite"
                value={daaPath}
                onChange={(e) => setDaaPath(e.target.value)}
              />
            </label>
            <div className="flex flex-wrap items-center gap-2">
              <Input
                type="password"
                className="w-64 font-mono"
                placeholder="DAA 库主密码（新建需 ≥12 位）"
                value={daaPwd}
                onChange={(e) => setDaaPwd(e.target.value)}
              />
              <Button size="sm" onClick={doDaaExport} disabled={busy || !daaPwd}>
                导出到 DAA
              </Button>
              <Button
                size="sm"
                variant="outline"
                onClick={doDaaImport}
                disabled={busy || !daaPwd}
              >
                从 DAA 导入
              </Button>
            </div>
            {daaMsg && (
              <div className="rounded-lg border border-emerald-500/30 bg-emerald-500/10 px-4 py-2 text-sm text-emerald-700 dark:text-emerald-400">
                {daaMsg}
              </div>
            )}
            <p className="text-xs text-muted-foreground">
              分组写入 DAA 的 tags（DAA 没有分组概念）；有网址的记为
              website_account，其余记 other。同名条目只更新账号密码，不产生重复。
            </p>
          </CardContent>
        </CollapsibleCard>
      )}

      {status?.unlocked && (
        <>
          {/* 分组管理 */}
          <CollapsibleCard
            title="分组管理"
            desc="按用途归类条目（如银行卡、社交、工作），支持多级分组"
          >
            <CardContent className="space-y-3">
              <div className="flex flex-wrap items-center gap-2">
                <Input
                  className="w-56"
                  placeholder="新分组名称"
                  value={newGroup}
                  onChange={(e) => setNewGroup(e.target.value)}
                  onKeyDown={(e) => e.key === "Enter" && doAddGroup()}
                />
                <Button size="sm" onClick={doAddGroup} disabled={busy || !newGroup.trim()}>
                  新建分组
                </Button>
              </div>
              <div className="flex flex-wrap gap-2">
                <button
                  onClick={() => setSelGroup([])}
                  className={cn(
                    "rounded-md border px-3 py-1.5 text-sm transition-colors",
                    selGroup.length === 0
                      ? "border-primary bg-primary/10 text-primary"
                      : "border-border text-muted-foreground hover:bg-accent",
                  )}
                >
                  根组
                </button>
                {groups.map((g) => (
                  <div key={g.path.join("/")} className="flex items-center gap-1">
                    <button
                      onClick={() => setSelGroup(g.path)}
                      className={cn(
                        "rounded-md border px-3 py-1.5 text-sm transition-colors",
                        JSON.stringify(selGroup) === JSON.stringify(g.path)
                          ? "border-primary bg-primary/10 text-primary"
                          : "border-border text-muted-foreground hover:bg-accent",
                      )}
                    >
                      {g.name}
                      <span className="ml-1.5 text-xs opacity-60">
                        {g.entry_count}
                      </span>
                    </button>
                    <button
                      onClick={() => doDeleteGroup(g.path)}
                      className="rounded-md px-1 text-xs text-muted-foreground hover:text-destructive"
                      title={`删除分组 ${g.name}`}
                    >
                      ×
                    </button>
                  </div>
                ))}
              </div>
            </CardContent>
          </CollapsibleCard>

          {/* 条目列表 */}
          <CollapsibleCard
            title={`条目（当前：${groupLabel(selGroup)}）`}
            desc="点击「查看」可查看/复制密码；新增条目保存后自动同步到已配对设备"
            defaultOpen={false}
          >
            <CardContent className="space-y-3">
              <div className="flex items-center justify-between">
                <div className="text-sm text-muted-foreground">
                  共 {entries.length} 条
                </div>
                <Button size="sm" onClick={() => startEdit(null)} disabled={busy}>
                  + 新增条目
                </Button>
              </div>
              <div className="overflow-hidden rounded-lg border">
                <table className="w-full text-sm">
                  <thead className="bg-muted/50 text-left text-xs text-muted-foreground">
                    <tr>
                      <th className="px-3 py-2 font-medium">标题</th>
                      <th className="px-3 py-2 font-medium">用户名</th>
                      <th className="px-3 py-2 font-medium">网址</th>
                      <th className="px-3 py-2 text-right font-medium">操作</th>
                    </tr>
                  </thead>
                  <tbody className="divide-y">
                    {entries.length === 0 && (
                      <tr>
                        <td colSpan={4} className="px-3 py-6 text-center text-muted-foreground">
                          暂无条目，点击右上角「新增条目」
                        </td>
                      </tr>
                    )}
                    {entries.map((e) => (
                      <tr key={`${e.group_path.join("/")}/${e.title}`}>
                        <td className="px-3 py-2 font-medium">{e.title}</td>
                        <td className="px-3 py-2 text-muted-foreground">{e.username}</td>
                        <td className="max-w-[180px] truncate px-3 py-2 text-muted-foreground">
                          {e.url || "-"}
                        </td>
                        <td className="px-3 py-2">
                          <div className="flex justify-end gap-1.5">
                            <Button size="sm" variant="ghost" onClick={() => openDetail(e)}>
                              查看
                            </Button>
                            <Button size="sm" variant="ghost" onClick={() => startEdit(e)}>
                              编辑
                            </Button>
                            <Button
                              size="sm"
                              variant="ghost"
                              className="text-destructive"
                              onClick={() => doDeleteEntry(e)}
                            >
                              删除
                            </Button>
                          </div>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            </CardContent>
          </CollapsibleCard>

          {/* 新增/编辑表单 */}
          {editing && (
            <CollapsibleCard
              title={form.title ? `编辑：${form.title}` : "新增条目"}
              desc="保存后立即写入加密库并广播到已配对设备"
            >
              <CardContent className="space-y-3">
                <div className="grid grid-cols-2 gap-3">
                  <label className="space-y-1">
                    <span className="text-xs text-muted-foreground">所属分组</span>
                    <select
                      className="glass-field w-full rounded-lg px-3 py-2 text-sm"
                      value={JSON.stringify(form.group_path)}
                      onChange={(e) =>
                        setForm({ ...form, group_path: JSON.parse(e.target.value) })
                      }
                    >
                      <option value="[]">根组</option>
                      {groups.map((g) => (
                        <option key={g.path.join("/")} value={JSON.stringify(g.path)}>
                          {g.name}
                        </option>
                      ))}
                    </select>
                  </label>
                  <label className="space-y-1">
                    <span className="text-xs text-muted-foreground">标题（必填）</span>
                    <Input
                      placeholder="如 GitHub / 招行卡"
                      value={form.title}
                      onChange={(e) => setForm({ ...form, title: e.target.value })}
                    />
                  </label>
                  <label className="space-y-1">
                    <span className="text-xs text-muted-foreground">用户名</span>
                    <Input
                      placeholder="账号 / 邮箱"
                      value={form.username}
                      onChange={(e) => setForm({ ...form, username: e.target.value })}
                    />
                  </label>
                  <label className="space-y-1">
                    <span className="text-xs text-muted-foreground">密码</span>
                    <Input
                      type="password"
                      placeholder="密码 / 密钥"
                      value={form.password}
                      onChange={(e) => setForm({ ...form, password: e.target.value })}
                    />
                  </label>
                  <label className="space-y-1">
                    <span className="text-xs text-muted-foreground">网址</span>
                    <Input
                      placeholder="https://"
                      value={form.url}
                      onChange={(e) => setForm({ ...form, url: e.target.value })}
                    />
                  </label>
                  <label className="space-y-1">
                    <span className="text-xs text-muted-foreground">备注</span>
                    <Input
                      placeholder="备注信息"
                      value={form.notes}
                      onChange={(e) => setForm({ ...form, notes: e.target.value })}
                    />
                  </label>
                </div>
                <div className="flex gap-2">
                  <Button size="sm" onClick={saveEntry} disabled={busy}>
                    保存条目
                  </Button>
                  <Button
                    size="sm"
                    variant="outline"
                    onClick={() => {
                      setEditing(false);
                      setForm(EMPTY_FORM);
                    }}
                  >
                    取消
                  </Button>
                </div>
              </CardContent>
            </CollapsibleCard>
          )}

          {/* 查看详情 */}
          {detail && (
            <CollapsibleCard title={`详情：${detail.title}`} desc={groupLabel(detail.group_path)}>
              <CardContent className="space-y-3">
                <div className="grid grid-cols-1 gap-2 text-sm">
                  <div className="flex items-center gap-2">
                    <span className="w-16 shrink-0 text-muted-foreground">用户名</span>
                    <span className="font-mono">{detail.username || "-"}</span>
                    {detail.username && (
                      <Button size="sm" variant="ghost" onClick={() => copyText(detail.username)}>
                        复制
                      </Button>
                    )}
                  </div>
                  <div className="flex items-center gap-2">
                    <span className="w-16 shrink-0 text-muted-foreground">密码</span>
                    <span className="font-mono">{detail.password || "-"}</span>
                    {detail.password && (
                      <Button size="sm" variant="ghost" onClick={() => copyText(detail.password)}>
                        复制
                      </Button>
                    )}
                  </div>
                  {detail.url && (
                    <div className="flex items-center gap-2">
                      <span className="w-16 shrink-0 text-muted-foreground">网址</span>
                      <span className="font-mono break-all">{detail.url}</span>
                    </div>
                  )}
                  {detail.notes && (
                    <div className="flex items-start gap-2">
                      <span className="w-16 shrink-0 text-muted-foreground">备注</span>
                      <span className="break-all">{detail.notes}</span>
                    </div>
                  )}
                </div>
                <Button size="sm" variant="outline" onClick={() => setDetail(null)}>
                  关闭
                </Button>
              </CardContent>
            </CollapsibleCard>
          )}
        </>
      )}
    </div>
  );
}
