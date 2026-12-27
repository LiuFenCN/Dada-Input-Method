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
  extra,
}: {
  label: string;
  value: string;
  unit?: string;
  hint?: string;
  extra?: string;
}) {
  return (
    <div className="flex h-full flex-col rounded-2xl border border-border/50 bg-foreground/[0.04] px-4 py-3.5">
      <div className="text-xs text-muted-foreground">{label}</div>
      <div className="mt-1 flex items-baseline gap-1">
        <span className="text-2xl font-semibold tabular-nums leading-none">
          {value}
        </span>
        {unit && (
          <span className="text-xs text-muted-foreground">{unit}</span>
        )}
      </div>
      {extra && (
        <div
          className={cn(
            "text-[11px] leading-snug text-primary/90",
            hint ? "mt-1" : "mt-auto pt-2",
          )}
        >
          {extra}
        </div>
      )}
      {hint && (
        <div className="mt-auto pt-2 text-[11px] leading-snug text-muted-foreground">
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
        <div className="text-[26px] font-bold tracking-[-0.03em]">输入统计</div>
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

  // 一句话对比：取「字数 ≤ 累计」里最长的一本，写成「相当于一本《XX》」。
  const bookHit = BOOKS.filter((b) => snap.total_chars >= b.chars).pop();
  const bookLine = bookHit
    ? `相当于一本《${bookHit.name}》`
    : `还没到一本《${BOOKS[0].name}》`;

  return (
    <div className="w-full space-y-4">
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <div className="text-[26px] font-bold tracking-[-0.03em]">输入统计</div>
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
          extra={bookLine}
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

      <CollapsibleCard title="近 30 天" desc={`单日最多 ${fmt(maxDay)} 字`}>
        <div className="flex h-[150px] items-end gap-[3px]">
          {days30.map((d) => {
            const h = Math.max(2, Math.round((d.chars / maxDay) * 120));
            const isToday = d.date === snap.today.date;
            return (
              <div
                key={d.date}
                className="group relative flex flex-1 flex-col items-center justify-end"
                title={`${d.date} · ${fmt(d.chars)} 字`}
              >
                <div
                  className={cn(
                    "w-full rounded-t-[3px] transition-colors",
                    isToday
                      ? "bg-primary"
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
        title="准确率与智能排序"
        desc="自学习词库与 P1 重排（本地小模型重排）的实际生效结果"
      >
        <div className="space-y-3 text-sm">
          {(
            [
              {
                label: "首选命中率",
                value:
                  (snap.today.picks ?? 0) > 0
                    ? `${(((snap.today.top_picks ?? 0) / (snap.today.picks ?? 1)) * 100).toFixed(1)}%`
                    : "—",
                hint: `今日选词 ${fmt(snap.today.picks ?? 0)} 次，直接选中第 1 候选 ${fmt(snap.today.top_picks ?? 0)} 次`,
              },
              {
                label: "自学习词命中率",
                value:
                  (snap.today.picks ?? 0) > 0
                    ? `${(((snap.today.learned_picks ?? 0) / (snap.today.picks ?? 1)) * 100).toFixed(1)}%`
                    : "—",
                hint: "选中的词在本次选择前已在个人自学习词库中（自学习排序确实帮上了忙）",
              },
              {
                label: "误选纠正",
                value: fmt(snap.today.misselects ?? 0),
                hint: "30 秒内同一输入码改选别的词，前一次选择被判定误选并自动降权",
              },
              ...(snap.rerank_supported
                ? [
                    {
                      label: "P1 重排触发",
                      value: fmt(snap.today.rerank_triggers ?? 0),
                      hint: "小模型重排把非首位的候选提到第一位（有把握时才触发）",
                    },
                    {
                      label: "P1 重排采纳率",
                      value:
                        (snap.today.rerank_triggers ?? 0) > 0
                          ? `${(((snap.today.rerank_hits ?? 0) / (snap.today.rerank_triggers ?? 1)) * 100).toFixed(1)}%`
                          : "—",
                      hint: `被重排提上来的词最终被采纳上屏 ${fmt(snap.today.rerank_hits ?? 0)} 次`,
                    },
                  ]
                : []),
            ] as { label: string; value: string; hint: string }[]
          ).map((r) => (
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
          <div className="pt-0.5 text-[11px] text-muted-foreground">
            累计：选词 {fmt(snap.total_picks ?? 0)} 次 · 首选命中率{" "}
            {(snap.total_picks ?? 0) > 0
              ? `${(((snap.total_top_picks ?? 0) / (snap.total_picks ?? 1)) * 100).toFixed(1)}%`
              : "—"}{" "}
            · 自学习命中率{" "}
            {(snap.total_picks ?? 0) > 0
              ? `${(((snap.total_learned_picks ?? 0) / (snap.total_picks ?? 1)) * 100).toFixed(1)}%`
              : "—"}
          </div>
        </div>
      </CollapsibleCard>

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
        速度 = 最近 60 秒的字符量折算成「字/分钟」；连续天数在今天没打字时从昨天往回数；
        首选命中率 = 选中第 1 候选次数 / 有效选词次数；自学习词命中率 = 选中的词在本次选择前已在个人自学习词库中的次数 / 有效选词次数；
        重排触发 = P1 小模型把非首位候选提到第一位的次数，重排采纳 = 被提上来的词最终上屏的次数。
        数据文件：data/input_stats.json（本机，可关闭、可清空）。
      </div>
    </div>
  );
}
