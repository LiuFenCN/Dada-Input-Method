import { useEffect, useMemo, useRef, useState } from "react";
import { cn } from "@/lib/utils";

/** 可滚轮滚动的系统字体下拉（原生 select 弹层在 WebView2 里滚轮不可靠） */
export function FontPicker({
  value,
  fonts,
  onChange,
  className,
}: {
  value: string;
  fonts: string[];
  onChange: (v: string) => void;
  className?: string;
}) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const boxRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const onDocDown = (e: MouseEvent) => {
      if (boxRef.current && !boxRef.current.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    const onEsc = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpen(false);
    };
    document.addEventListener("mousedown", onDocDown);
    document.addEventListener("keydown", onEsc);
    return () => {
      document.removeEventListener("mousedown", onDocDown);
      document.removeEventListener("keydown", onEsc);
    };
  }, [open]);

  useEffect(() => {
    if (open) setQuery("");
  }, [open]);

  const list = useMemo(() => {
    const q = query.trim().toLowerCase();
    if (!q) return fonts;
    return fonts.filter((f) => f.toLowerCase().includes(q));
  }, [fonts, query]);

  const shown = value || "Microsoft YaHei UI";

  return (
    <div ref={boxRef} className={cn("relative w-48", className)}>
      <button
        type="button"
        onClick={() => setOpen((o) => !o)}
        className="glass-field flex h-8 w-full items-center justify-between gap-2 rounded-[8px] px-3 text-left text-[13px] focus-visible:outline-none"
      >
        <span className="truncate">{shown}</span>
        <svg
          width="13"
          height="13"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          strokeWidth="2.2"
          strokeLinecap="round"
          strokeLinejoin="round"
          className="shrink-0 text-muted-foreground"
        >
          <path d="m6 9 6 6 6-6" />
        </svg>
      </button>
      {open && (
        <div className="absolute right-0 z-50 mt-1 w-64 overflow-hidden rounded-[10px] border border-border bg-card text-foreground shadow-xl">
          <div className="border-b border-border p-2">
            <input
              autoFocus
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="搜索字体…"
              className="h-7 w-full rounded-md border border-input bg-transparent px-2 text-xs outline-none focus:border-primary"
            />
          </div>
          <div
            className="max-h-64 overflow-y-auto overscroll-contain p-1"
            onWheel={(e) => e.stopPropagation()}
          >
            {list.length === 0 ? (
              <div className="px-2 py-3 text-center text-xs text-muted-foreground">
                没有匹配的字体
              </div>
            ) : (
              list.map((f) => (
                <button
                  type="button"
                  key={f}
                  onClick={() => {
                    onChange(f);
                    setOpen(false);
                  }}
                  className={cn(
                    "flex w-full items-center justify-between gap-2 rounded-md px-2 py-1.5 text-left text-[13px] hover:bg-accent",
                    f === value && "bg-accent/70 font-medium",
                  )}
                >
                  <span
                    className="truncate"
                    style={{ fontFamily: `"${f}"` }}
                    title={f}
                  >
                    {f}
                  </span>
                  {f === value && (
                    <span className="shrink-0 text-xs text-primary">✓</span>
                  )}
                </button>
              ))
            )}
          </div>
          <div className="border-t border-border px-2 py-1 text-[11px] text-muted-foreground">
            共 {fonts.length} 个已安装字体 · 滚轮或搜索查找
          </div>
        </div>
      )}
    </div>
  );
}