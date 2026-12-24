import { useEffect, useState } from "react";
import { CollapsibleCard, CardContent } from "@/components/ui/card";
import { Input } from "@/components/ui/input";
import { Button } from "@/components/ui/button";
import { api } from "@/lib/api";

type AccessResult = {
  request_id: string;
  id: string;
  username: string | null;
  password: string | null;
  totp_secret: string | null;
};

/** 凭据走 ime-core 的敏感剪贴板：不进 Win+V、不上云、不参与局域网同步，45 秒自动清空。 */
async function copySecret(text: string): Promise<string> {
  await api.copySensitive(text);
  return "已复制；不进剪贴板历史，也不参与设备同步，45 秒后自动清空";
}

export default function VaultPage() {
  const [hint, setHint] = useState("");
  const [pending, setPending] = useState(false);
  const [access, setAccess] = useState<AccessResult | null>(null);
  const [showPassword, setShowPassword] = useState(false);
  const [copied, setCopied] = useState({ username: false, password: false });
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");

  const clearAccess = () => {
    setAccess(null);
    setShowPassword(false);
    setCopied({ username: false, password: false });
    setNotice("");
    void api.clearSensitiveClipboard().catch(() => {});
  };

  useEffect(() => {
    if (!access) return;
    const needsUsername = !!access.username;
    const needsPassword = !!access.password;
    const done = (!needsUsername || copied.username) && (!needsPassword || copied.password);
    if (!done) return;
    const timer = window.setTimeout(() => {
      setAccess(null);
      setShowPassword(false);
      void api.clearSensitiveClipboard().catch(() => {});
      setNotice("这次凭据已自动清除，需要时请重新向数字身份申请");
    }, 60_000);
    return () => window.clearTimeout(timer);
  }, [access, copied]);

  const requestAccess = async () => {
    const value = hint.trim();
    setPending(true);
    setAccess(null);
    setCopied({ username: false, password: false });
    setError("");
    setNotice("已向数字身份发出申请，请切到 DAA 窗口选择要授权的资产…");
    try {
      const r = await api.vaultDaaRequest(value);
      setAccess(r);
      setShowPassword(false);
      setNotice("授权成功。这次凭据只留在当前页面，不会写进输入法自己的库。");
    } catch (e) {
      setNotice("");
      setError(String(e instanceof Error ? e.message : e));
    } finally {
      setPending(false);
    }
  };

  const doCopy = async (text: string, field: "username" | "password") => {
    try {
      const msg = await copySecret(text);
      setCopied((c) => ({ ...c, [field]: true }));
      setNotice(msg);
    } catch (e) {
      setError(String(e instanceof Error ? e.message : e));
    }
  };

  return (
    <div className="mx-auto w-full max-w-4xl space-y-4">
      <div>
        <h2 className="text-[26px] font-bold tracking-[-0.03em]">凭据保险箱</h2>
        <p className="mt-0.5 text-sm text-muted-foreground">
          唯一密码库是「数字身份 DAA」。输入法不再保存密码，只按场景向 DAA 申请，由你在 DAA 里确认授权。
        </p>
      </div>

      {error && (
        <div className="rounded-lg border border-destructive/30 bg-destructive/10 px-4 py-2.5 text-sm text-destructive">
          {error}
        </div>
      )}

      <CollapsibleCard
        title="向数字身份申请凭据"
        desc="输入要填充的域名或应用；申请里不包含条目 ID，也不会带上密码"
        defaultOpen
      >
        <CardContent className="space-y-3">
          <div className="flex flex-wrap items-center gap-2">
            <Input
              className="w-72"
              placeholder="可选：域名或应用，例如 github.com / 微信"
              value={hint}
              onChange={(e) => setHint(e.target.value)}
              onKeyDown={(e) => e.key === "Enter" && !pending && requestAccess()}
            />
            <Button size="sm" onClick={requestAccess} disabled={pending}>
              {pending ? "等待 DAA 确认…" : "发起申请"}
            </Button>
          </div>
          <p className="text-xs text-muted-foreground">
            留空也可以：DAA 会列出最近资产，由你选择授权哪一项。输入域名只用于让 DAA 更快命中候选。
          </p>

          {pending && (
            <div className="rounded-lg border border-amber-500/30 bg-amber-500/10 px-4 py-2.5 text-sm text-amber-700 dark:text-amber-400">
              DAA 会弹出「凭据授权请求」。如果没看到，请切到数字身份窗口；DAA 锁定时需要先输入主密码解锁。
            </div>
          )}

          {notice && !pending && (
            <div className="rounded-lg border border-emerald-500/30 bg-emerald-500/10 px-4 py-2.5 text-sm text-emerald-700 dark:text-emerald-400">
              {notice}
            </div>
          )}

          {access && (
            <div className="space-y-2.5 rounded-lg border border-border/60 bg-muted/30 p-3 text-sm">
              <div className="flex items-center justify-between gap-2">
                <span className="text-xs font-medium text-muted-foreground">这次授权只在本页保留</span>
                <Button size="sm" variant="ghost" onClick={clearAccess}>
                  清除这次凭据
                </Button>
              </div>
              {access.username && (
                <div className="flex flex-wrap items-center gap-2">
                  <span className="w-14 shrink-0 text-muted-foreground">账号</span>
                  <span className="min-w-0 break-all font-mono">{access.username}</span>
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={copied.username}
                    onClick={() => doCopy(access.username!, "username")}
                  >
                    {copied.username ? "已复制" : "复制一次"}
                  </Button>
                </div>
              )}
              {access.password && (
                <div className="flex flex-wrap items-center gap-2">
                  <span className="w-14 shrink-0 text-muted-foreground">密码</span>
                  <span className="min-w-0 break-all font-mono">
                    {showPassword ? access.password : "••••••••••••"}
                  </span>
                  <Button size="sm" variant="ghost" onClick={() => setShowPassword((v) => !v)}>
                    {showPassword ? "隐藏" : "显示"}
                  </Button>
                  <Button
                    size="sm"
                    variant="outline"
                    disabled={copied.password}
                    onClick={() => doCopy(access.password!, "password")}
                  >
                    {copied.password ? "已复制" : "复制一次"}
                  </Button>
                </div>
              )}
              {access.totp_secret && (
                <div className="text-xs text-muted-foreground">
                  已授权动态口令种子；输入法只在本机计算 6 位码，不显示种子本身。
                </div>
              )}
              {!access.username && !access.password && !access.totp_secret && (
                <div className="text-muted-foreground">DAA 返回了空字段，请确认授权时勾选了要交付的字段。</div>
              )}
              <p className="text-xs text-muted-foreground">
                每个字段只能复制一次；剪贴板不进 Win+V、不上云、不参与设备同步，45 秒后自动清空。账号和密码都复制后，这次授权会在 60 秒后自动清除。
              </p>
            </div>
          )}
        </CardContent>
      </CollapsibleCard>

      <CollapsibleCard
        title="授权是怎么发生的"
        desc="没有统一申请密码，也不会因为知道某个口令就放行全部资产"
        defaultOpen
      >
        <CardContent className="space-y-3 text-sm">
          <ol className="list-decimal space-y-2 pl-5 text-muted-foreground">
            <li>输入法只发送 hint（域名或应用名），不指定资产，也不接触 DAA 的主密码。</li>
            <li>DAA 在自己的窗口里列出候选条目，由你勾选具体资产和允许的字段（账号 / 密码 / 动态口令）。</li>
            <li>你点「允许这一次」后，DAA 才把所选字段返回给输入法；拒绝或 180 秒未确认都会失败。</li>
          </ol>
          <div className="rounded-lg border border-border/60 bg-muted/30 px-4 py-3 text-xs text-muted-foreground">
            授权记录在 DAA 侧完成人机确认；输入法拿到的只是这一次的字段值，不落盘、不写入本地保险箱。
          </div>
        </CardContent>
      </CollapsibleCard>

      <CollapsibleCard
        title="为什么不在这里建保险箱"
        desc="两套密码库会带来两份主密码、两份备份和两条可被绕过的读取路径"
        defaultOpen={false}
      >
        <CardContent className="space-y-2 text-sm text-muted-foreground">
          <p>· 密码、密钥、银行卡、身份证、通讯录只在 DAA 里维护和加密。</p>
          <p>· 输入法不再创建 KDBX 文件，也不提供本地条目列表和导入导出。</p>
          <p>· 需要新条目时，请在数字身份桌面端添加；输入法只负责发起申请。</p>
          <p className="text-xs">
            当前设置页是申请链路的测试入口；密码框获得焦点时自动发起申请仍在接入中。
          </p>
        </CardContent>
      </CollapsibleCard>
    </div>
  );
}
