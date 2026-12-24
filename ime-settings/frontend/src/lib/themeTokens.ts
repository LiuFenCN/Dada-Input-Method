/**
 * 设置页与候选窗共用玻璃「物理参数」（模糊/通透度），但不复用候选窗的强调色：
 * 【v388 Apple 设计语言】设置页固定使用 macOS 中性底色 + 系统蓝强调色，
 * 候选窗的配色方案（如橙色高亮）只影响输入法候选窗，不把设置界面染成别的色。
 * 候选窗为纯色背景（bg_style === 0）时，设置页保留自己的轻玻璃默认值。
 */
type ThemeTokens = {
  scheme: string;
  bg_style: number;
  glass_alpha: number;
};

export async function applyThemeTokens(): Promise<void> {
  try {
    const res = await fetch("/api/theme");
    if (!res.ok) return;
    const t = (await res.json()) as ThemeTokens;
    const root = document.documentElement;
    if (t.bg_style === 0) {
      // 纯色候选窗：不改设置页默认的苹果中性玻璃令牌
      root.style.removeProperty("--glass-a-top");
      root.style.removeProperty("--glass-a-bot");
      root.style.removeProperty("--glass-blur");
      return;
    }
    const a = Math.min(0.9, Math.max(0.55, (t.glass_alpha || 210) / 255));
    root.style.setProperty("--glass-a-top", a.toFixed(3));
    root.style.setProperty("--glass-a-bot", Math.max(0.44, a - 0.12).toFixed(3));
    root.style.setProperty("--glass-blur", "24px");
  } catch {
    // 拉不到就用 CSS 里的默认值，不阻塞启动
  }
}