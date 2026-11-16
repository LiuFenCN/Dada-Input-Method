import { useEffect, useRef, useState } from "react";
import { CardContent, CollapsibleCard } from "@/components/ui/card";
import { Switch } from "@/components/ui/switch";
import { Input } from "@/components/ui/input";
import { Button } from "@/components/ui/button";
import { api } from "@/lib/api";
import type { AppState, PairStatus } from "@/types";
import { cn } from "@/lib/utils";

const msgOf = (e: unknown) => (e instanceof Error ? e.message : String(e));

export default function PairPage({ state: _state }: { state: AppState }) {
  const [status, setStatus] = useState<PairStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [name, setName] = useState("");
  const [peerCode, setPeerCode] = useState("");
  const [selPaired, setSelPaired] = useState(-1);
  const [selFound, setSelFound] = useState(-1);
  const timer = useRef<number | null>(null);

  const refresh = async (silent = false) => {
    try {
      const s = await api.pairStatus();
      setStatus(s);
      setError(null);
      // 首次加载设备名
      setName((old) => (old === "" && s.device_name ? s.device_name : old));
      if (s.paired.length <= selPaired) setSelPaired(-1);
      if (s.devices.length <= selFound) setSelFound(-1);
    } catch (e) {
      if (!silent) setError(msgOf(e));
    }
  };

  useEffect(() => {
    // 首屏不能静默：同步服务没起来时要直接把原因显示出来，
    // 否则永远停在"连接中…"，看起来像界面卡住。
    refresh(false);
    timer.current = window.setInterval(() => refresh(true), 3000);
    return () => {
      if (timer.current) window.clearInterval(timer.current);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const act = async (a: Parameters<typeof api.pairAction>[0]) => {
    try {
      await api.pairAction(a);
      window.setTimeout(() => refresh(true), 400);
    } catch (e) {
      setError(msgOf(e));
    }
  };

  const hasPaired = !!status && status.paired.length > 0;
  const statusLine = error
    ? error
    : !status
      ? "连接中…"
      : hasPaired
        ? `已配对 ${status.paired.length} 台设备，剪贴板自动互传`
        : "暂无已配对设备，可发起配对或等待对方请求";

  return (
    <div className="mx-auto w-full max-w-3xl space-y-6">
      <div className="flex items-center justify-between">
        <div>
          <h2 className="text-xl font-semibold">设备配对</h2>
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

      {/* 本机信息 */}
      <CollapsibleCard title={'本机信息'} desc={'设置本机在局域网内的显示名称与配对口令'}>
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
              onClick={() => act({ action: "set_name", name })}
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
            <code className="flex-1 rounded-md bg-muted px-3 py-2 font-mono text-lg tracking-widest">
              {status?.my_pairing_code || "····"}
            </code>
            <Button
              size="sm"
              variant="outline"
              onClick={() => act({ action: "reset_code" })}
            >
              重新生成
            </Button>
            <Button
              size="sm"
              variant={status?.in_pairing_mode ? "destructive" : "default"}
              onClick={() => act({ action: "toggle_mode", pairing: status?.in_pairing_mode })}
            >
              {status?.in_pairing_mode ? "退出配对" : "开始配对"}
            </Button>
          </div>
          <p className="text-xs text-muted-foreground">
            在另一台设备输入上方配对码完成配对；配对后剪贴板自动互传
          </p>
        </CardContent>
      </CollapsibleCard>

      {/* 已配对设备 */}
      <CollapsibleCard
        title={'已配对设备'}
        desc={status ? `共 ${status.paired.length} 台` : "加载中…"}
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
                "flex cursor-pointer items-center justify-between rounded-md border px-3 py-2 transition-colors",
                selPaired === i
                  ? "border-primary bg-primary/5"
                  : "border-input hover:bg-accent",
              )}
              onClick={() => setSelPaired(i)}
            >
              <div className="min-w-0">
                <div className="text-sm font-medium">{d.device_name || "未命名设备"}</div>
                <div className="text-xs text-muted-foreground">
                  {d.device_type} · 配对码 {d.pairing_code}
                </div>
              </div>
            </div>
          ))}
          {status && status.paired.length > 0 && (
            <div className="flex justify-end gap-2 pt-1">
              <Button
                size="sm"
                variant="destructive"
                disabled={selPaired < 0}
                onClick={() => {
                  if (selPaired >= 0 && status) {
                    act({
                      action: "remove_paired",
                      device_id: status.paired[selPaired].device_id,
                    });
                  }
                }}
              >
                移除所选
              </Button>
            </div>
          )}
        </CardContent>
      </CollapsibleCard>

      {/* 待确认请求 */}
      {status && status.pending_requests.length > 0 && (
        <CollapsibleCard title={'配对请求'} desc={'有设备请求与你配对'}>
          <CardContent className="space-y-2">
            {status.pending_requests.map((r) => (
              <div
                key={r.device_id}
                className="flex items-center justify-between rounded-md border border-input px-3 py-2"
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
                    onClick={() => act({ action: "pair_accept", device_id: r.device_id })}
                  >
                    接受
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    onClick={() => act({ action: "pair_reject", device_id: r.device_id })}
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
      <CollapsibleCard title={'发现设备'} desc={'在下方选择一台已发现的设备，输入其配对码发起配对'}>
        <CardContent className="space-y-3">
          {status && status.devices.length === 0 && (
            <div className="py-6 text-center text-sm text-muted-foreground">
              未发现附近设备，可让对端「开始配对」后刷新
            </div>
          )}
          {status?.devices.map((d, i) => (
            <div
              key={d.device_id + i}
              className={cn(
                "flex cursor-pointer items-center justify-between rounded-md border px-3 py-2 transition-colors",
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
              placeholder="输入对端显示的配对码"
            />
            <Button
              size="sm"
              disabled={selFound < 0 || !peerCode.trim()}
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
    </div>
  );
}
