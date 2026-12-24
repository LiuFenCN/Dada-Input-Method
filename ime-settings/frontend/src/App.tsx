import { useEffect, useState } from "react";
import { cn } from "@/lib/utils";
import { api } from "@/lib/api";
import { applyThemeTokens } from "@/lib/themeTokens";
import type { AppState, NavKey } from "@/types";
import AppearancePage from "@/pages/AppearancePage";
import PhrasesPage from "@/pages/PhrasesPage";
import ShortcutsPage from "@/pages/ShortcutsPage";
import KeyvizPage from "@/pages/KeyvizPage";
import ClipboardPage from "@/pages/ClipboardPage";
import PairPage from "@/pages/PairPage";
import UserDictPage from "@/pages/UserDictPage";
import VaultPage from "@/pages/VaultPage";
import StatsPage from "@/pages/StatsPage";

type NavItem = {
  key: NavKey;
  label: string;
  /** 苹果「系统设置」式浅色图标底板 + 图标色 */
  tile: string;
};

const NAV_GROUPS: { label: string; items: NavItem[] }[] = [
  {
    label: "概览",
    items: [
      {
        key: "stats",
        label: "输入统计",
        tile: "bg-[#e8f2ff] text-[#0071e3] dark:bg-[#0a84ff]/20 dark:text-[#64b5ff]",
      },
    ],
  },
  {
    label: "输入",
    items: [
      {
        key: "appearance",
        label: "外观定制",
        tile: "bg-[#f0ebff] text-[#7c5cff] dark:bg-[#7c5cff]/20 dark:text-[#b3a1ff]",
      },
      {
        key: "phrases",
        label: "常用语",
        tile: "bg-[#e6f7ee] text-[#1d9a55] dark:bg-[#1d9a55]/20 dark:text-[#5fd08f]",
      },
      {
        key: "shortcuts",
        label: "快捷键",
        tile: "bg-[#fff2e0] text-[#d97706] dark:bg-[#d97706]/20 dark:text-[#f6b45c]",
      },
      {
        key: "keyviz",
        label: "按键提示",
        tile: "bg-[#ffe9ef] text-[#e5486b] dark:bg-[#e5486b]/20 dark:text-[#ff8ea6]",
      },
    ],
  },
  {
    label: "工具",
    items: [
      {
        key: "clipboard",
        label: "剪贴板",
        tile: "bg-[#e6f6fb] text-[#0891b2] dark:bg-[#0891b2]/20 dark:text-[#5ad6ef]",
      },
      {
        key: "pair",
        label: "设备配对",
        tile: "bg-[#eef1ff] text-[#4f6bed] dark:bg-[#4f6bed]/20 dark:text-[#93a7ff]",
      },
      {
        key: "userdict",
        label: "词库管理",
        tile: "bg-[#eceff3] text-[#5b6b7c] dark:bg-white/10 dark:text-[#b8c4d0]",
      },
      {
        key: "vault",
        label: "数字身份凭据",
        tile: "bg-[#f1ecf8] text-[#7a52cc] dark:bg-[#7a52cc]/20 dark:text-[#b89cf0]",
      },
    ],
  },
];

// 同一套 24px 线性图标，不引入图标库或额外资源请求。
const NAV_PATH: Record<NavKey, string> = {
  stats: "M4 4v16h16 M8 16v-4m5 4V7m5 9v-6",
  appearance: "M4 7h16M4 17h16 M8 4v6m8 4v6",
  phrases: "M4 4h16v12H9l-5 4z M8 8h8m-8 4h5",
  shortcuts: "M8 8h8v8H8z M8 8H6a2 2 0 1 1 2-2zm8 0V6a2 2 0 1 1 2 2zm0 8h2a2 2 0 1 1-2 2zm-8 0v2a2 2 0 1 1-2-2z",
  keyviz: "M3 6h18v12H3z M6 10h1m3 0h1m3 0h1m3 0h.1M7 14h10",
  clipboard: "M9 5H5v16h14V5h-4 M9 3h6v4H9z M8 12h8m-8 4h5",
  pair: "M3 5h13v9H3z M7 18h5m-3-4v4 M16 10h5v11h-5z",
  userdict: "M12 6c-3-2-6-2-9-1v14c3-1 6-1 9 1 3-2 6-2 9-1V5c-3-1-6-1-9 1zm0 0v14",
  vault: "M5 10h14v11H5z M8 10V7a4 4 0 1 1 8 0v3m-4 4v3",
};

function applyTheme(mode: number) {
  const dark =
    mode === 1 ||
    (mode === 2 &&
      window.matchMedia("(prefers-color-scheme: dark)").matches);
  document.documentElement.classList.toggle("dark", dark);
}

export default function App() {
  const [state, setState] = useState<AppState | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [page, setPage] = useState<NavKey>("appearance");

  useEffect(() => {
    api
      .state()
      .then((s) => {
        setState(s);
        applyTheme(s.theme_mode);
      })
      .catch((e) => setError(String(e)));
  }, []);

  // 【v293】主题 token（玻璃浓度/底色/强调色）跟着主题配置走；改了主题或背景样式后重新套
  const scheme = state?.color_scheme;
  useEffect(() => {
    if (scheme !== undefined) void applyThemeTokens();
  }, [scheme, state?.bg_style, state?.theme_mode]);

  // 跟随系统时响应系统主题切换
  useEffect(() => {
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const onChange = () => {
      if (state?.theme_mode === 2) {
        applyTheme(2);
        // 明暗变了 → 主题 token 的"要不要共享色相"判断也要重算
        applyThemeTokens();
      }
    };
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, [state?.theme_mode]);

  return (
    <div className="relative flex h-screen overflow-hidden bg-background text-foreground">
      <div className="glass-bg" aria-hidden="true" />
      <aside className="glass-panel relative z-10 flex w-[228px] shrink-0 flex-col">
        <div className="flex items-center gap-3 px-4 pb-2 pt-5">
          <div className="flex h-9 w-9 items-center justify-center rounded-[10px] bg-gradient-to-b from-[#45a5ff] to-[#0071e3] text-[15px] font-bold text-white shadow-[inset_0_1px_0_rgba(255,255,255,.35),0_4px_12px_-4px_rgba(0,113,227,.55)]">
            哒
          </div>
          <div className="min-w-0">
            <div className="truncate text-[14px] font-semibold leading-tight tracking-[-0.015em]">
              哒哒输入法
            </div>
            <div className="mt-0.5 text-[11px] leading-tight text-muted-foreground">
              设置
            </div>
          </div>
        </div>
        <nav aria-label="设置导航" className="min-h-0 flex-1 overflow-y-auto px-2.5 pb-3">
          {NAV_GROUPS.map((group) => (
            <div key={group.label}>
              <div className="px-2.5 pb-1.5 pt-4 text-[11px] font-medium tracking-[0.02em] text-muted-foreground/80">
                {group.label}
              </div>
              <div className="space-y-0.5">
                {group.items.map((item) => {
                  const active = page === item.key;
                  return (
                    <button
                      key={item.key}
                      onClick={() => setPage(item.key)}
                      aria-current={active ? "page" : undefined}
                      className={cn(
                        "flex w-full items-center gap-2.5 rounded-[10px] px-2 py-1.5 text-left text-[13px] font-medium transition-colors duration-150 focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-ring motion-reduce:transition-none",
                        active
                          ? "bg-foreground/[0.075] text-foreground shadow-[inset_0_0_0_0.5px_rgba(0,0,0,0.05)] dark:bg-white/[0.09] dark:shadow-none"
                          : "text-foreground/70 hover:bg-foreground/[0.045] hover:text-foreground dark:hover:bg-white/[0.05]",
                      )}
                    >
                      <span
                        className={cn(
                          "flex h-[25px] w-[25px] shrink-0 items-center justify-center rounded-[7px]",
                          item.tile,
                        )}
                      >
                        <svg
                          aria-hidden="true"
                          width="15"
                          height="15"
                          viewBox="0 0 24 24"
                          fill="none"
                          stroke="currentColor"
                          strokeWidth="1.8"
                          strokeLinecap="round"
                          strokeLinejoin="round"
                        >
                          <path d={NAV_PATH[item.key]} />
                        </svg>
                      </span>
                      <span className="truncate">{item.label}</span>
                    </button>
                  );
                })}
              </div>
            </div>
          ))}
        </nav>
        <div className="border-t px-3.5 py-3">
          <div className="text-[11px] font-medium text-muted-foreground">数据目录</div>
          <div
            className="mt-1 break-all font-mono text-[10.5px] leading-snug text-muted-foreground/80"
            title={state?.data_dir}
          >
            {state?.data_dir ?? "…"}
          </div>
        </div>
      </aside>
      <main className="relative z-10 flex min-w-0 flex-1 flex-col overflow-hidden">
        {error ? (
          <div className="flex flex-1 items-center justify-center p-8 text-sm text-destructive">
            后端连接失败：{error}
          </div>
        ) : !state ? (
          <div className="flex flex-1 flex-col gap-4 p-7">
            <div className="h-8 w-36 animate-pulse rounded-lg bg-foreground/[0.06]" />
            <div className="h-4 w-56 animate-pulse rounded-md bg-foreground/[0.04]" />
            <div className="mt-2 h-44 w-full animate-pulse rounded-2xl bg-foreground/[0.05]" />
            <div className="h-32 w-full animate-pulse rounded-2xl bg-foreground/[0.04]" />
          </div>
        ) : (
          <div key={page} className="page-enter flex flex-1 overflow-y-auto p-7">
            {page === "stats" && <StatsPage />}
            {page === "appearance" && (
              <AppearancePage
                state={state}
                // 同时更新 state.theme_mode：否则「跟随系统」的监听仍按旧模式判断，
                // 用户切到跟随系统后系统主题变化不会即时生效（要重开设置页才生效）。
                onThemeChange={(m) => {
                  applyTheme(m);
                  setState((s) => (s ? { ...s, theme_mode: m } : s));
                }}
              />
            )}
            {page === "phrases" && <PhrasesPage state={state} />}
            {page === "shortcuts" && <ShortcutsPage state={state} />}
            {page === "keyviz" && <KeyvizPage state={state} />}
            {page === "clipboard" && <ClipboardPage state={state} />}
            {page === "pair" && <PairPage state={state} />}
            {page === "userdict" && <UserDictPage state={state} />}
            {page === "vault" && <VaultPage />}
          </div>
        )}
      </main>
    </div>
  );
}