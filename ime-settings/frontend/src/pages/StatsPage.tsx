import { useEffect, useMemo, useRef, useState } from "react";
import { CollapsibleCard } from "@/components/ui/card";
import { Switch } from "@/components/ui/switch";
import { Button } from "@/components/ui/button";
import { api } from "@/lib/api";
import type { StatsSnapshot } from "@/types";
import { cn } from "@/lib/utils";

const POLL_MS = 5000;

const fmt = (n: number) => (n || 0).toLocaleString("zh-CN");

function pad(n: number) {
  return n < 10 ? `0${n}` : `${n}`;
}

/** 最近 n 天的日期键（本地时区，和后端 same 口径） */
function lastNDays(n: number): string[] {
  const now = new Date();
  const out: string[] = [];
  for (let i = n - 1; i >= 0; i--) {
    const d = new Date(now.getFullYear(), now.getMonth(), now.getDate() - i);
    out.push(`${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`);
  }
  return out;
}

function Kpi({
  label,
  value,
  unit,
  hint,
}: {
  label: string;
  value: string;
  unit?: string;
  hint?: string;
}) {
  return (
    <div className="rounded-2xl border border-border/50 bg-foreground/[0.04] px-4 py-3.5">
      <div className="text-xs text-muted-foreground">{label}</div>
      <div className="mt-1 flex items-baseline gap-1">
        <span className="text-2xl font-semibold tabular-nums leading-none">
          {value}
        </span>
        {unit && (
          <span className="text-xs text-muted-foreground">{unit}</span>
        )}
      </div>
      {hint && (
        <div className="mt-1.5 text-[11px] leading-snug text-muted-foreground">
          {hint}
        </div>
      )}
    </div>
  );
}

export default function StatsPage() {
  const [snap, setSnap] = useState<StatsSnapshot | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const timer = useRef<number | null>(null);

  const load = () => {
    api
      .stats()
      .then((s) => {
        setSnap(s);
        setError(null);
      })
      .catch((e) => setError(String(e)));
  };

  useEffect(() => {
    load();
    timer.current = window.setInterval(load, POLL_MS);
    return () => {
      if (timer.current) window.clearInterval(timer.current);
    };
  }, []);

  const days30 = useMemo(() => {
    const keys = lastNDays(30);
    const map = new Map((snap?.days ?? []).map((d) => [d.date, d]));
    return keys.map((k) => ({
      date: k,
      chars: map.get(k)?.chars ?? 0,
      estimated: !!map.get(k)?.estimated,
    }));
  }, [snap]);

  const maxDay = Math.max(1, ...days30.map((d) => d.chars));

  const toggle = async (enabled: boolean) => {
    setBusy(true);
    try {
      await api.statsEnabled(enabled);
      load();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const clear = async () => {
    if (!window.confirm("清空全部输入统计？此操作不可撤销。")) return;
    setBusy(true);
    try {
      await api.statsClear();
      load();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  /**
   * 按历史词库快照推算「统计上线之前」的每日数据。
   * 明确告诉用户这是推算：真实逐键记录只有统计上线那天之后才有。
   */
  const backfill = async () => {
    if (
      !window.confirm(
        "用词库历史备份推算统计上线之前的每日数据？\n" +
          "这些天会标记为「推算」，与真实记录分开显示，不会覆盖真实数据。",
      )
    )
      return;
    setBusy(true);
    try {
      const r = await api.statsBackfill();
      if (!r.ok) {
        setError(r.reason || "推算失败");
        setNote(null);
      } else {
        setError(null);
        setNote(
          `已推算 ${r.from} ~ ${r.to} 共 ${r.days} 天（约 ${r.chars.toLocaleString(
            "zh-CN",
          )} 字，依据 ${r.snapshots} 份词库快照）`,
        );
      }
      load();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  if (!snap) {
    return (
      <div className="w-full space-y-4">
        <div className="text-lg font-semibold">输入统计</div>
        <div className="text-sm text-muted-foreground">
          {error ? `读取失败：${error}` : "加载中…"}
        </div>
      </div>
    );
  }

  const avgPerDay = snap.span_days > 0 ? snap.total_chars / snap.span_days : 0;
  const keysPerChar =
    snap.today.chars > 0 ? snap.today.keys / snap.today.chars : 0;
  const hitRate =
    snap.today.commits > 0 ? snap.today.selections / snap.today.commits : 0;
  const hours = snap.today.hours ?? [];
  const maxHour = Math.max(1, ...hours);
  const topWords = snap.words.slice(0, 20);
  const maxWord = Math.max(1, ...topWords.map((w) => w.count));
  const firstDay = snap.first_ms
    ? new Date(snap.first_ms).toLocaleDateString("zh-CN")
    : "—";

  return (
    <div className="w-full space-y-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <div className="text-lg font-semibold">输入统计</div>
          <div className="mt-0.5 text-xs text-muted-foreground">
            只记在本机 data/input_stats.json，不采集内容、不上传、不参与多设备同步
          </div>
        </div>
        <div className="flex items-center gap-3">
          <div className="flex items-center gap-2 text-xs text-muted-foreground">
            <span>记录统计</span>
            <Switch
              checked={snap.enabled}
              disabled={busy}
              onCheckedChange={toggle}
            />
          </div>
          <Button variant="outline" size="sm" disabled={busy} onClick={backfill}>
            按词库补全历史
          </Button>
          <Button variant="outline" size="sm" disabled={busy} onClick={clear}>
            清空
          </Button>
        </div>
      </div>

      {error && (
        <div className="rounded-xl border border-destructive/40 bg-destructive/10 px-3 py-2 text-xs text-destructive">
          {error}
        </div>
      )}

      {note && (
        <div className="rounded-xl border border-border/60 bg-foreground/[0.04] px-3 py-2 text-xs text-muted-foreground">
          {note}
        </div>
      )}

      {!snap.enabled && (
        <div className="rounded-xl border border-border/60 bg-foreground/[0.04] px-3 py-2 text-xs text-muted-foreground">
          统计已关闭：当前不记任何按键与上屏内容，历史数据仍保留在本机。
        </div>
      )}

      <div className="grid grid-cols-2 gap-3 lg:grid-cols-4">
        <Kpi
          label="今日字数"
          value={fmt(snap.today.chars)}
          unit="字"
          hint={`今日 ${fmt(snap.today.commits)} 次上屏`}
        />
        <Kpi
          label="累计字数"
          value={fmt(snap.total_chars)}
          unit="字"
          hint={`自 ${firstDay} 起 · 共 ${fmt(snap.total_commits)} 次上屏${
            snap.estimated_days
              ? ` · 其中 ${fmt(snap.estimated_days)} 天按词库推算`
              : ""
          }`}
        />
        <Kpi
          label="实时速度"
          value={fmt(snap.live.cpm)}
          unit="字/分"
          hint={`今日峰值 ${fmt(snap.today.peak_cpm)} 字/分 · 近 60 秒 ${fmt(
            snap.live.chars_last_60s,
          )} 字`}
        />
        <Kpi
          label="连续输入"
          value={fmt(snap.streak)}
          unit="天"
          hint={`日均 ${avgPerDay.toFixed(0)} 字 · 本次已输入 ${fmt(
            snap.live.session_chars,
          )} 字`}
        />
      </div>

      <CollapsibleCard
        title="近 30 天"
        desc={`单日最多 ${fmt(maxDay)} 字 · 斜纹柱为按词库推算`}
      >
        <div className="flex h-[150px] items-end gap-[3px]">
          {days30.map((d) => {
            const h = Math.max(2, Math.round((d.chars / maxDay) * 120));
            const isToday = d.date === snap.today.date;
            return (
              <div
                key={d.date}
                className="group relative flex flex-1 flex-col items-center justify-end"
                title={`${d.date} · ${fmt(d.chars)} 字${
                  d.estimated ? "（按词库推算，非真实逐键记录）" : ""
                }`}
              >
                <div
                  className={cn(
                    "w-full rounded-t-[3px] transition-colors",
                    isToday
                      ? "bg-primary"
                      : d.estimated
                        ? "bg-primary/20 ring-1 ring-inset ring-primary/40"
                        : "bg-primary/35 group-hover:bg-primary/60",
                  )}
                  style={{ height: `${h}px` }}
                />
              </div>
            );
          })}
        </div>
        <div className="mt-1.5 flex justify-between text-[10px] text-muted-foreground">
          <span>{days30[0]?.date.slice(5)}</span>
          <span>{days30[Math.floor(days30.length / 2)]?.date.slice(5)}</span>
          <span>{days30[days30.length - 1]?.date.slice(5)}</span>
        </div>
      </CollapsibleCard>

      <div className="grid gap-4 lg:grid-cols-2">
        <CollapsibleCard title="今日时段分布" desc="0-23 点各时段字数">
          <div className="flex h-[120px] items-end gap-[3px]">
            {hours.map((v, i) => {
              const h = v === 0 ? 2 : Math.max(3, Math.round((v / maxHour) * 96));
              return (
                <div
                  key={i}
                  className="group flex flex-1 flex-col items-center justify-end"
                  title={`${i}:00 · ${fmt(v)} 字`}
                >
                  <div
                    className={cn(
                      "w-full rounded-t-[3px]",
                      v === 0 ? "bg-foreground/10" : "bg-primary/55",
                    )}
                    style={{ height: `${h}px` }}
                  />
                </div>
              );
            })}
          </div>
          <div className="mt-1.5 flex justify-between text-[10px] text-muted-foreground">
            <span>0 点</span>
            <span>6 点</span>
            <span>12 点</span>
            <span>18 点</span>
            <span>23 点</span>
          </div>
        </CollapsibleCard>

        <CollapsibleCard title="今日效率" desc="按键、选词与命中率">
          <div className="space-y-3 text-sm">
            {[
              {
                label: "平均每字按键",
                value: keysPerChar ? keysPerChar.toFixed(2) : "—",
                hint: "按键数 / 上屏字数，衡量输入经济性",
              },
              {
                label: "候选命中率",
                value: hitRate ? `${(hitRate * 100).toFixed(0)}%` : "—",
                hint: "点选次数 / 上屏次数，越高说明首屏越准",
              },
              {
                label: "今日按键",
                value: fmt(snap.today.keys),
                hint: "引擎收到的全部 KeyDown",
              },
              {
                label: "今日点选",
                value: fmt(snap.today.selections),
                hint: "候选被选中的次数",
              },
            ].map((r) => (
              <div
                key={r.label}
                className="flex items-start justify-between gap-4 border-b border-border/40 pb-2.5 last:border-0 last:pb-0"
              >
                <div className="min-w-0">
                  <div className="text-sm font-medium">{r.label}</div>
                  <div className="mt-0.5 text-[11px] text-muted-foreground">
                    {r.hint}
                  </div>
                </div>
                <div className="shrink-0 text-lg font-semibold tabular-nums">
                  {r.value}
                </div>
              </div>
            ))}
          </div>
        </CollapsibleCard>
      </div>

      <CollapsibleCard
        title="高频词 Top 20"
        desc="按一次上屏为一个词条统计，只用来观察输入习惯"
      >
        {topWords.length === 0 ? (
          <div className="text-sm text-muted-foreground">
            还没有记录。打几个词再回来看。
          </div>
        ) : (
          <div className="space-y-1.5">
            {topWords.map((w, i) => (
              <div key={w.word} className="flex items-center gap-2.5">
                <span className="w-5 shrink-0 text-right text-xs tabular-nums text-muted-foreground">
                  {i + 1}
                </span>
                <span className="w-20 shrink-0 truncate text-sm">{w.word}</span>
                <div className="relative h-5 flex-1 overflow-hidden rounded-md bg-foreground/[0.06]">
                  <div
                    className="h-full rounded-md bg-primary/45"
                    style={{ width: `${(w.count / maxWord) * 100}%` }}
                  />
                </div>
                <span className="w-12 shrink-0 text-right text-xs tabular-nums text-muted-foreground">
                  {fmt(w.count)}
                </span>
              </div>
            ))}
          </div>
        )}
      </CollapsibleCard>

      <div className="rounded-xl border border-border/40 bg-foreground/[0.03] px-3 py-2.5 text-[11px] leading-relaxed text-muted-foreground">
        统计口径：字数 = 上屏文本里的非空白字符（空格、换行不计）；词频按一次上屏为一个词条；
        速度 = 最近 60 秒的字符量折算成「字/分钟」；连续天数在今天没打字时从昨天往回数。
        数据文件：data/input_stats.json（本机，可关闭、可清空）。
        <br />
        <span className="text-foreground/70">
          「按词库补全历史」是推算：真实逐键记录只有统计上线当天之后才有；
          更早的日子用 user_dict 历史备份里「同一批词计数涨了多少」反推，再按实测字/词比换算，
          全部标记为 estimated，与真实数据分开显示，且绝不覆盖真实记录。
        </span>
      </div>
    </div>
  );
}
