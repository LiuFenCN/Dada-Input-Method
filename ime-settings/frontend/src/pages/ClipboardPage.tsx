import { useState } from "react";
import { CardContent, CollapsibleCard } from "@/components/ui/card";
import { Switch } from "@/components/ui/switch";
import { Input } from "@/components/ui/input";
import { Button } from "@/components/ui/button";
import { api } from "@/lib/api";
import type { AppState } from "@/types";
import { cn } from "@/lib/utils";

export default function ClipboardPage({ state }: { state: AppState }) {
  const [enabled, setEnabled] = useState(state.clipboard_enabled);
  const [port, setPort] = useState(String(state.clipboard_port));
  const [portError, setPortError] = useState<string | null>(null);
  const [receiveDir, setReceiveDir] = useState(state.clipboard_receive_dir || "");
  const [dirError, setDirError] = useState<string | null>(null);
  const [dirDirty, setDirDirty] = useState(false);
  const [saved, setSaved] = useState(false);
  const [dirty, setDirty] = useState(false);

  const flash = () => {
    setSaved(true);
    window.setTimeout(() => setSaved(false), 1500);
  };

  const toggle = (v: boolean) => {
    setEnabled(v);
    api
      .clipboard({ enabled: v })
      .then(flash)
      .catch(() => flash());
  };

  const savePort = async () => {
    const p = Number(port);
    if (!Number.isInteger(p) || p < 1024 || p > 65535) {
      setPortError("端口需为 1024~65535 的整数");
      return;
    }
    setPortError(null);
    setDirty(false);
    try {
      await api.clipboard({ port: p });
      setPort(String(p));
      flash();
    } catch (e) {
      setPortError(String(e));
    }
  };

  const saveReceiveDir = async () => {
    const dir = receiveDir.trim();
    setDirError(null);
    try {
      await api.clipboard({ receive_dir: dir });
      setReceiveDir(dir);
      setDirDirty(false);
      flash();
    } catch (e) {
      setDirError(String(e));
    }
  };

  return (
    <div className="mx-auto w-full max-w-3xl space-y-6">
      <div className="flex items-center justify-between">
        <div>
          <h2 className="text-[26px] font-bold tracking-[-0.03em]">剪贴板</h2>
          <p className="mt-0.5 text-sm text-muted-foreground">
            同一局域网内 Win 端与安卓端自动同步剪贴板内容
          </p>
        </div>
        <span
          className={cn(
            "rounded-full px-3 py-1 text-xs font-medium transition-all",
            saved
              ? "bg-primary/15 text-primary"
              : "bg-muted text-muted-foreground",
          )}
        >
          {saved ? "已保存" : "自动保存"}
        </span>
      </div>

      <CollapsibleCard title={'跨设备剪贴板同步'} desc={'需先完成设备配对；文本与图片内容将自动同步到系统剪贴板'}>
        <CardContent className="divide-y">
          <div className="flex items-center justify-between gap-6 py-3">
            <div className="min-w-0 flex-1">
              <div className="text-sm font-medium">启用跨设备剪贴板同步</div>
              <div className="mt-0.5 text-xs text-muted-foreground">
                配对成功后自动开启
              </div>
            </div>
            <Switch checked={enabled} onCheckedChange={toggle} />
          </div>
          <div className="flex items-center justify-between gap-6 py-3">
            <div className="min-w-0 flex-1">
              <div className="text-sm font-medium">同步端口</div>
              <div className="mt-0.5 text-xs text-muted-foreground">
                端口范围 1024~65535，两端需保持一致
              </div>
            </div>
            <div className="flex shrink-0 items-center gap-2">
              <Input
                className="w-28 text-right font-mono"
                value={port}
                onChange={(e) => {
                  setPort(e.target.value.replace(/[^0-9]/g, ""));
                  setDirty(true);
                  setPortError(null);
                }}
                onKeyDown={(e) => e.key === "Enter" && savePort()}
              />
              <Button
                size="sm"
                disabled={!dirty}
                onClick={savePort}
              >
                保存
              </Button>
            </div>
          </div>
          {portError && (
            <div className="pt-1 text-sm text-destructive">{portError}</div>
          )}
        </CardContent>
      </CollapsibleCard>

      <CollapsibleCard title={'文件接收目录'} desc={'从其他设备（如安卓手机）传来的图片与文件保存到该目录，并自动进入本机剪贴板'}>
        <CardContent className="divide-y">
          <div className="py-3">
            <div className="mb-1.5 text-sm font-medium">接收目录</div>
            <div className="mb-2 text-xs text-muted-foreground">
              留空则使用默认目录（%APPDATA%\Rime\transfers）。推荐设置为某个
              常用文件夹（如 D:\Downloads），这样手机传文件/图片过来时能直接
              落到文件夹里，避免“文件粘贴不到文件夹”的问题。
            </div>
            <div className="flex items-center gap-2">
              <Input
                className="w-full font-mono text-xs"
                placeholder="例如 D:\Downloads"
                value={receiveDir}
                onChange={(e) => {
                  setReceiveDir(e.target.value);
                  setDirDirty(true);
                  setDirError(null);
                }}
                onKeyDown={(e) => e.key === "Enter" && saveReceiveDir()}
                onBlur={() => dirDirty && saveReceiveDir()}
              />
              <Button
                size="sm"
                disabled={!dirDirty}
                onClick={saveReceiveDir}
              >
                保存
              </Button>
            </div>
            {dirError && (
              <div className="mt-1 text-sm text-destructive">{dirError}</div>
            )}
          </div>
        </CardContent>
      </CollapsibleCard>
    </div>
  );
}
