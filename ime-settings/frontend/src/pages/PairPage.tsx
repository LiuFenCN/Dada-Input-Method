import { useEffect, useRef, useState } from "react";
import { CardContent, CollapsibleCard } from "@/components/ui/card";
import { Switch } from "@/components/ui/switch";
import { Input } from "@/components/ui/input";
import { Button } from "@/components/ui/button";
import { api } from "@/lib/api";
import type { AppState, PairStatus } from "@/types";
import { cn } from "@/lib/utils";

const msgOf = (e: unknown) => (e instanceof Error ? e.message : String(e));

type Notice = { kind: "ok" | "err" | "info"; text: string };

export default function PairPage({ state: _state }: { state: AppState }) {
  const [status, setStatus] = useState<PairStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<Notice | null>(null);
  const [name, setName] = useState("");
  const [peerCode, setPeerCode] = useState("");
  const [selPaired, setSelPaired] = useState(-1);
  const [selFound, setSelFound] = useState(-1);
  const [busy, setBusy] = useState(false);
  const timer = useRef<number | null>(null);

  const refresh = async (silent = false) => {
    try {
      const s = await api.pairStatus();
      setStatus(s);
      setError(null);
      // 首次加载设备名
      setName((old) => (old === "" && s.device_name ? s.device_name : old));
      setSelPaired((i) => (i >= 0 && i < s.paired.length ? i : -1));
      setSelFound((i) => (i >= 0 && i < s.devices.length ? i : -1));
      // 对方接受/拒绝的结果由后端消费一次，这里转成页面提示
      if (s.last_pair_result) {
        const r = s.last_pair_result;
        setNotice(
          r.accepted
            ? { kind: "ok", text: `${r.device_name || "对方设备"} 已接受配对，已加入已配对设备` }
            : { kind: "err", text: `${r.device_name || "对方设备"} 拒绝了配对请求` },
        );
      }
    } catch (e) {
      if (!silent) setError(msgOf(e));
    }
  };

  useEffect(() => {
    // 首屏不能静默：同步服务没起来时要直接把原因显示出来，
    // 否则永远停在"连接中…"，看起来像界面卡住。
    refresh(false);
    timer.current = window.setInterval(() => refresh(true), 2000);
    return () => {
      if (timer.current) window.clearInterval(timer.current);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const act = async (a: Parameters<typeof api.pairAction>[0], okText?: string) => {
    setBusy(true);
    try {
      const res = (await api.pairAction(a)) as Record<string, unknown> | undefined;
      if (a.action === "pair_to") {
        const outcome = String(res?.outcome ?? "");
        if (outcome === "pending") {
          setNotice({ kind: "info", text: "配对请求已送达，请在对方设备上点「接受」" });
        } else if (outcome === "paired") {
          setNotice({ kind: "ok", text: "配对成功" });
        } else {
          setNotice({ kind: "err", text: "配对失败：配对码不正确，或对方未开启「开始配对」" });
        }
      } else if (okText) {
        setNotice({ kind: "ok", text: okText });
      }
      await refresh(true);
    } catch (e) {
      setNotice({ kind: "err", text: msgOf(e) });
    } finally {
      setBusy(false);
    }
  };

  const hasPaired = !!status && status.paired.length > 0;
  const pairing = status?.in_pairing_mode ?? false;
  const statusLine = error
    ? error
    : !status
      ? "连接中…"
      : hasPaired
        ? `已配对 ${status.paired.length} 台设备 · 剪贴板与词库自动互传`
        : "暂无已配对设备，按下方三步完成配对";

  const noticeCls =
    notice?.kind === "ok"
      ? "border-emerald-500/30 bg-emerald-500/10 text-emerald-700 dark:text-emerald-300"
      : notice?.kind === "err"
        ? "border-red-500/30 bg-red-500/10 text-red-700 dark:text-red-300"
        : "border-blue-500/30 bg-blue-500/10 text-blue-700 dark:text-blue-300";

  return (
    <div className="mx-auto w-full max-w-3xl space-y-6">
      <div className="flex items-center justify-between">
        <div>
          <h2 className="text-[26px] font-bold tracking-[-0.03em]">设备配对</h2>
          <p className="mt-0.5 text-sm text-muted-foreground">{statusLine}</p>
        </div>
        <Button
          variant="outline"
          size="sm"
          onClick={() => refresh()}
        >
          刷新
        </Button>
      </div>

      {notice && (
        <div className={cn("rounded-xl border px-3.5 py-2.5 text-sm", noticeCls)}>
          {notice.text}
        </div>
      )}

      {/* 本机信息 */}
      <CollapsibleCard title={'本机与配对模式'} desc={'两台设备都点「开始配对」，再互相输入对方的配对码'}>
        <CardContent className="space-y-4">
          <div className="flex items-center gap-2">
            <span className="w-20 shrink-0 text-sm text-muted-foreground">
              设备名称
            </span>
            <Input
              className="flex-1"
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="输入设备名称"
            />
            <Button
              size="sm"
              onClick={() => act({ action: "set_name", name }, "设备名称已保存")}
            >
              保存
            </Button>
          </div>
          <div className="flex items-center justify-between">
            <div className="min-w-0 flex-1">
              <div className="text-sm font-medium">设为主设备</div>
              <div className="mt-0.5 text-xs text-muted-foreground">
                词库/自学习以本机为权威
              </div>
            </div>
            <Switch
              checked={status?.is_master ?? false}
              onCheckedChange={(v) => act({ action: "set_master", master: v })}
            />
          </div>
          <div className="flex items-center gap-2">
            <span className="w-20 shrink-0 text-sm text-muted-foreground">
              配对码
            </span>
            <code className="flex-1 rounded-xl bg-muted px-3 py-2 font-mono text-xl tracking-[0.25em]">
              {status?.my_pairing_code || "····"}
            </code>
            <Button
              size="sm"
              variant="outline"
              onClick={() => act({ action: "reset_code" }, "已重新生成配对码")}
            >
              重新生成
            </Button>
            <Button
              size="sm"
              variant={pairing ? "destructive" : "default"}
              disabled={busy}
              onClick={() =>
                act(
                  { action: "toggle_mode", pairing },
                  pairing ? undefined : "已进入配对模式，正在搜索附近设备…",
                )
              }
            >
              {pairing ? "退出配对" : "开始配对"}
            </Button>
          </div>
          <div className="rounded-xl bg-muted/60 px-3.5 py-2.5 text-xs leading-relaxed text-muted-foreground">
            {pairing ? (
              <span className="text-primary">
                配对模式已开启：请在另一台设备上也点「开始配对」，在下方发现设备里选中本机并输入上面的配对码。
              </span>
            ) : (
              <>配对步骤：① 两台设备都点「开始配对」 → ② 在「发现设备」里选中对方，输入对方屏幕上的配对码 → ③ 对方点「接受」。配对后剪贴板与词库自动同步。</>
            )}
          </div>
        </CardContent>
      </CollapsibleCard>

      {/* 待确认请求 */}
      {status && status.pending_requests.length > 0 && (
        <CollapsibleCard title={'配对请求'} desc={'有设备请求与你配对，接受后完成配对'}>
          <CardContent className="space-y-2">
            {status.pending_requests.map((r) => (
              <div
                key={r.device_id}
                className="flex items-center justify-between rounded-xl border border-input px-3.5 py-2.5"
              >
                <div className="min-w-0">
                  <div className="text-sm font-medium">{r.device_name || "未命名设备"}</div>
                  <div className="text-xs text-muted-foreground">
                    配对码 {r.code}
                  </div>
                </div>
                <div className="flex shrink-0 gap-2">
                  <Button
                    size="sm"
                    disabled={busy}
                    onClick={() => act({ action: "pair_accept", device_id: r.device_id }, `已接受 ${r.device_name || "设备"} 的配对`)}
                  >
                    接受
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    disabled={busy}
                    onClick={() => act({ action: "pair_reject", device_id: r.device_id }, "已拒绝配对请求")}
                  >
                    拒绝
                  </Button>
                </div>
              </div>
            ))}
          </CardContent>
        </CollapsibleCard>
      )}

      {/* 发现设备 / 发起配对 */}
      <CollapsibleCard
        title={'发现设备'}
        desc={pairing ? '选择一台已发现的设备，输入对方配对码发起配对' : '先点上方「开始配对」，这里才会显示附近设备'}
      >
        <CardContent className="space-y-3">
          {status && status.devices.length === 0 && (
            <div className="py-6 text-center text-sm text-muted-foreground">
              {pairing
                ? "正在搜索附近设备…请确认对方也已点「开始配对」且在同一局域网"
                : "未开启配对模式，暂不搜索附近设备"}
            </div>
          )}
          {status?.devices.map((d, i) => (
            <div
              key={d.device_id + i}
              className={cn(
                "flex cursor-pointer items-center justify-between rounded-xl border px-3.5 py-2.5 transition-colors",
                selFound === i
                  ? "border-primary bg-primary/5"
                  : "border-input hover:bg-accent",
              )}
              onClick={() => setSelFound(i)}
            >
              <div className="min-w-0">
                <div className="text-sm font-medium">{d.device_name || "未命名设备"}</div>
                <div className="text-xs text-muted-foreground">
                  {d.device_type} · {d.addr}:{d.port}
                </div>
              </div>
            </div>
          ))}
          <div className="flex items-center gap-2 pt-1">
            <span className="w-20 shrink-0 text-sm text-muted-foreground">
              对方配对码
            </span>
            <Input
              className="flex-1 font-mono"
              value={peerCode}
              onChange={(e) => setPeerCode(e.target.value)}
              placeholder="输入对方屏幕上显示的 6 位配对码"
              disabled={!pairing}
            />
            <Button
              size="sm"
              disabled={busy || !pairing || selFound < 0 || !peerCode.trim()}
              onClick={() => {
                if (selFound >= 0 && status) {
                  const d = status.devices[selFound];
                  act({
                    action: "pair_to",
                    addr: d.addr,
                    port: d.port,
                    code: peerCode.trim(),
                  });
                  setPeerCode("");
                }
              }}
            >
              发起配对
            </Button>
          </div>
        </CardContent>
      </CollapsibleCard>

      {/* 已配对设备 */}
      <CollapsibleCard
        title={'已配对设备'}
        desc={status ? `共 ${status.paired.length} 台 · 词库自动双向合并` : "加载中…"}
      >
        <CardContent className="space-y-2">
          {status && status.paired.length === 0 && (
            <div className="py-6 text-center text-sm text-muted-foreground">
              暂无已配对设备
            </div>
          )}
          {status?.paired.map((d, i) => (
            <div
              key={d.device_id + i}
              className={cn(
                "flex cursor-pointer items-center justify-between gap-3 rounded-xl border px-3.5 py-2.5 transition-colors",
                selPaired === i
                  ? "border-primary bg-primary/5"
                  : "border-input hover:bg-accent",
              )}
              onClick={() => setSelPaired(i)}
            >
              <div className="min-w-0">
                <div className="text-sm font-medium">{d.device_name || "未命名设备"}</div>
                <div className="text-xs text-muted-foreground">
                  {d.device_type} · 配对码 {d.pairing_code || "—"}
                </div>
              </div>
              <Button
                size="sm"
                variant="ghost"
                className="shrink-0 text-destructive hover:text-destructive"
                disabled={busy}
                onClick={(e) => {
                  e.stopPropagation();
                  act(
                    { action: "remove_paired", device_id: d.device_id },
                    `已移除 ${d.device_name || "设备"}（对方也会同步移除本机）`,
                  );
                }}
              >
                移除
              </Button>
            </div>
          ))}
          {status && status.last_user_dict_sync_at ? (
            <div className="pt-1 text-xs text-muted-foreground">
              词库上次同步：{new Date(status.last_user_dict_sync_at * 1000).toLocaleString()}
            </div>
          ) : null}
        </CardContent>
      </CollapsibleCard>
    </div>
  );
}