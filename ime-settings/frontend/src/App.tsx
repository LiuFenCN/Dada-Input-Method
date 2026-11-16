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

const NAV_ITEMS: { key: NavKey; label: string }[] = [
  { key: "appearance", label: "外观定制" },
  { key: "phrases", label: "常用语" },
  { key: "shortcuts", label: "快捷键" },
  { key: "keyviz", label: "按键提示" },
  { key: "clipboard", label: "剪贴板" },
  { key: "pair", label: "设备配对" },
  { key: "userdict", label: "词库管理" },
  { key: "vault", label: "密码保险箱" },
];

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
  useEffect(() => {
    applyThemeTokens();
  }, [state?.color_scheme, state?.bg_style]);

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

  if (error) {
    return (
      <div className="flex h-screen items-center justify-center p-8 text-destructive">
        后端连接失败：{error}
      </div>
    );
  }
  if (!state) {
    return (
      <div className="flex h-screen items-center justify-center text-muted-foreground">
        加载中…
      </div>
    );
  }

  return (
    <div className="relative flex h-screen overflow-hidden text-foreground">
      {/* 液态玻璃装饰层：玻璃卡片的 backdrop-filter 就靠模糊这三团光斑产生质感。
          没有它，玻璃只会模糊到「一片纯色」，看着像半透明塑料。 */}
      <div className="glass-bg" aria-hidden="true">
        <span className="blob-1" />
        <span className="blob-2" />
        <span className="blob-3" />
      </div>
      <aside className="glass-panel relative z-10 flex w-56 shrink-0 flex-col">
        <div className="flex h-16 items-center gap-2.5 px-5">
          <div className="flex h-8 w-8 items-center justify-center rounded-xl bg-primary/90 text-sm font-bold text-primary-foreground shadow-[inset_0_1px_0_rgba(255,255,255,.35),0_4px_14px_-6px_hsl(var(--primary))]">
            哒
          </div>
          <div>
            <div className="text-sm font-semibold leading-tight">哒哒输入法</div>
            <div className="text-xs text-muted-foreground">设置</div>
          </div>
        </div>
        <nav className="flex-1 space-y-0.5 px-3 py-2">
          {NAV_ITEMS.map((item) => {
            const active = page === item.key;
            return (
              <button
                key={item.key}
                onClick={() => setPage(item.key)}
                className={cn(
                  "relative flex w-full items-center rounded-lg px-3 py-2 text-left text-sm transition-all",
                  active
                    ? "bg-primary/15 font-medium text-foreground shadow-[inset_0_1px_0_rgba(255,255,255,.12)]"
                    : "text-muted-foreground hover:bg-foreground/5 hover:text-foreground",
                )}
              >
                {active && (
                  <span className="absolute left-0 top-1/2 h-4 w-0.5 -translate-y-1/2 rounded-full bg-primary" />
                )}
                {item.label}
              </button>
            );
          })}
        </nav>
        <div className="border-t p-4 text-xs text-muted-foreground">
          <div>数据目录</div>
          <div className="mt-0.5 break-all font-mono text-[11px] leading-snug">
            {state.data_dir}
          </div>
        </div>
      </aside>
      <main className="relative z-10 flex flex-1 flex-col overflow-hidden">
        <div className="flex flex-1 overflow-y-auto p-6">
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
      </main>
    </div>
  );
}
