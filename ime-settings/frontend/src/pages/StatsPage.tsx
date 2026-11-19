import { useEffect, useMemo, useRef, useState } from "react";
import { CollapsibleCard } from "@/components/ui/card";
import { Switch } from "@/components/ui/switch";
import { Button } from "@/components/ui/button";
import { api } from "@/lib/api";
import type { StatsSnapshot } from "@/types";
import { cn } from "@/lib/utils";

const POLL_MS = 5000;

/**
 * 书籍字数表：写够一本书的字数就点亮一本，只做「我现在写到哪一步」的参照，不折算「等于几本」。
 *
 * 同名书按版本不同字数差很多（《红楼梦》有 73 万 / 86 万 / 107 万几种口径），
 * 这里一本只取一个值，取最常见的那个，卡片里标明「约」。
 * 出处：《道德经》五千余言、《孙子兵法》约 6 千、《论语》约 1.6 万（通行本约数）；
 * 《小王子》41,289（人文社 2018）；《活着》12 万（余华自述）；《三体I》189,106（微信读书）；
 * 《围城》23.89 万（QQ 阅读）；《白鹿原》476,597（微信读书）；《红楼梦》731,017 /
 * 《三国演义》734,321 / 《西游记》82 万 / 《水浒传》96 万（通行本字数表）；《三体》三部曲 88.11 万（QQ 阅读）；
 * 《平凡的世界》104 万（新华网）；《明朝那些事儿》147.2 万（起点全集）。
 */
const BOOKS: { name: string; chars: number }[] = [
  { name: "道德经", chars: 5_000 },
  { name: "孙子兵法", chars: 6_000 },
  { name: "论语", chars: 16_000 },
  { name: "小王子", chars: 41_289 },
  { name: "活着", chars: 120_000 },
  { name: "三体I·地球往事", chars: 189_106 },
  { name: "围城", chars: 238_900 },
  { name: "白鹿原", chars: 476_597 },
  { name: "红楼梦", chars: 731_017 },
  { name: "三国演义", chars: 734_321 },
  { name: "西游记", chars: 820_000 },
  { name: "三体（三部曲）", chars: 881_100 },
  { name: "水浒传", chars: 960_000 },
  { name: "平凡的世界", chars: 1_040_000 },
  { name: "明朝那些事儿", chars: 1_472_000 },
];

/** 字数 → 读者口径（不足一万报字，一万以上报万字） */
function wan(n: number): string {
  if (n >= 10_000) {
    const w = n / 10_000;
    return `${w >= 100 ? w.toFixed(0) : w.toFixed(1)} 万字`;
  }
  return `${fmt(n)} 字`;
}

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

  // 写够一本书的字数就算「写完这本」；只关心达成到哪一本、下一本还差多少，
  // 不做「相当于几本」的折算。
  const booksDone = BOOKS.filter((b) => snap.total_chars >= b.chars);
  const bookNext = BOOKS.find((b) => snap.total_chars < b.chars);
  const bookLast = booksDone.length ? booksDone[booksDone.length - 1] : null;
  const bookPct = bookNext
    ? Math.max(
        0,
        Math.min(
          100,
          ((snap.total_chars - (bookLast?.chars ?? 0)) /
            (bookNext.chars - (bookLast?.chars ?? 0))) *
            100,
        ),
      )
    : 100;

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
        title="写到哪本书了"
        desc="累计字数够一本书的字数，就点亮一本 · 字数取常见版本"
      >
        <div className="flex flex-wrap items-baseline gap-x-2">
          <span className="text-2xl font-semibold tabular-nums">
            {booksDone.length}
          </span>
          <span className="text-sm text-muted-foreground">
            本已写完
            {bookLast && booksDone.length > 0 && (
              <span className="text-foreground"> · 最长一本《{bookLast.name}》</span>
            )}
          </span>
        </div>
        <div className="mt-1 text-xs text-muted-foreground">
          {booksDone.length === 0
            ? `第一本《${BOOKS[0].name}》还差 ${wan(BOOKS[0].chars - snap.total_chars)}`
            : bookNext
              ? `下一本《${bookNext.name}》（${wan(bookNext.chars)}）还差 ${wan(
                  bookNext.chars - snap.total_chars,
                )}`
              : "表里最长的一本也写完了"}
        </div>
        <div className="mt-3 h-1.5 w-full overflow-hidden rounded-full bg-foreground/10">
          <div
            className="h-full rounded-full bg-primary/70"
            style={{ width: `${bookPct}%` }}
          />
        </div>

        <div className="mt-3 space-y-0.5">
          {BOOKS.map((b) => {
            const reached = snap.total_chars >= b.chars;
            return (
              <div
                key={b.name}
                className={cn(
                  "flex items-center gap-2 rounded-lg px-2 py-1 text-xs",
                  reached && "bg-primary/[0.07]",
                )}
              >
                <span
                  className={cn(
                    "w-3 shrink-0 text-center",
                    reached ? "text-primary" : "text-muted-foreground/40",
                  )}
                >
                  {reached ? "✓" : "·"}
                </span>
                <span
                  className={cn(
                    "flex-1 truncate",
                    reached ? "text-foreground" : "text-muted-foreground",
                  )}
                >
                  《{b.name}》
                </span>
                <span className="w-16 shrink-0 text-right tabular-nums text-muted-foreground">
                  {wan(b.chars)}
                </span>
                <span
                  className={cn(
                    "w-24 shrink-0 text-right tabular-nums",
                    reached ? "text-primary" : "text-muted-foreground/70",
                  )}
                >
                  {reached ? "已写完" : `还差 ${wan(b.chars - snap.total_chars)}`}
                </span>
              </div>
            );
          })}
        </div>

        <div className="mt-2 text-[11px] leading-snug text-muted-foreground">
          同一本书按版本不同字数有差异，这里一本只取一个常见值，作参照用，不当精确字数。
        </div>
      </CollapsibleCard>

      <CollapsibleCard
        title="近 30 天"
        desc={`单日最多 ${fmt(maxDay)} 字 · 描边柱为按词库推算`}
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
          标注为「推算」的日子不是逐键记录：真实计数只有统计上线当天之后才有；
          更早的日子用 user_dict 历史备份里「同一批词计数涨了多少」反推，再按实测字/词比换算，
          全部标记为 estimated，与真实数据分开显示，且绝不覆盖真实记录。
        </span>
      </div>
    </div>
  );
}
