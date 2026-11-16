/**
 * 【v293】设置程序的主题 token 来自「主题中心」，不再写死在 index.css 里。
 *
 * 之前的问题：候选窗从注册表读 ColorData / BgStyle / GlassAlpha，设置程序却把
 * `--glass-tint`、`--glass-a-top`、`--glass-blur` 写死在 CSS 里 —— 同一个主题，
 * 两个界面各画一套，改主题只有键盘变了、设置页还是老样子。
 *
 * 现在：开机拉一次 /api/theme（值就是候选窗用的那份），把结果灌进 :root 的 CSS 变量：
 *   - --glass-tint      ← 方案底色 back_color 的 RGB 三元组
 *   - --glass-a-top/bot ← GlassAlpha（255 = 完全不透明）
 *   - --glass-edge      ← 文字色（深色主题下描边才看得见）
 *   - --primary         ← hilited_back_color 的 HSL 三元组
 */

type ThemeTokens = {
  scheme: string;
  bg_style: number;
  glass_alpha: number;
  back: string;
  text: string;
  accent: string;
  colors: Record<string, string>;
};

/** #RRGGBB / #RGB / 0xRRGGBB → [r, g, b] */
function parseRgb(input: string): [number, number, number] | null {
  if (!input) return null;
  let hex = input.trim();
  if (hex.startsWith("0x") || hex.startsWith("0X")) hex = hex.slice(2);
  hex = hex.replace("#", "");
  if (hex.length === 3) {
    hex = hex
      .split("")
      .map((c) => c + c)
      .join("");
  }
  if (hex.length !== 6 || !/^[0-9a-fA-F]{6}$/.test(hex)) return null;
  const n = parseInt(hex, 16);
  return [(n >> 16) & 0xff, (n >> 8) & 0xff, n & 0xff];
}

/** [r, g, b] → "h s% l%"（shadcn 的 CSS 变量格式） */
function toHsl([r, g, b]: [number, number, number]): string {
  const rn = r / 255;
  const gn = g / 255;
  const bn = b / 255;
  const max = Math.max(rn, gn, bn);
  const min = Math.min(rn, gn, bn);
  const l = (max + min) / 2;
  let h = 0;
  let s = 0;
  if (max !== min) {
    const d = max - min;
    s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
    if (max === rn) h = (gn - bn) / d + (gn < bn ? 6 : 0);
    else if (max === gn) h = (bn - rn) / d + 2;
    else h = (rn - gn) / d + 4;
    h *= 60;
  }
  return `${Math.round(h)} ${Math.round(s * 100)}% ${Math.round(l * 100)}%`;
}

export async function applyThemeTokens(): Promise<void> {
  try {
    const res = await fetch("/api/theme");
    if (!res.ok) return;
    const t = (await res.json()) as ThemeTokens;
    const root = document.documentElement;
    const rgb = parseRgb(t.back) ?? [30, 30, 36];
    const txt = parseRgb(t.text);
    const acc = parseRgb(t.accent);

    // 【v293 关键修正】设置程序的明暗（浅色/深色/跟随系统）和候选窗的配色方案是
    // **两条独立的轴**：本机候选窗用深色方案 dada_endfield，而设置页跟随系统是浅色。
    // 把深色主题的底色硬灌进浅色页面，结果就是上一次实测那种"发灰发绿的脏玻璃、字看不清"。
    // 所以：只在明暗一致时共享色相；不一致时只共享"玻璃的物理参数"（浓度/模糊），
    // 底色仍由本页面自己的浅/深色规范决定。
    const pageDark = root.classList.contains("dark");
    const themeDark = luminance(rgb) < 0.5;
    if (pageDark === themeDark) {
      root.style.setProperty("--glass-tint", `${rgb[0]} ${rgb[1]} ${rgb[2]}`);
      if (txt) {
        // 描边用正文色：亮底上浅描边、暗底上亮描边
        root.style.setProperty("--glass-edge", `${txt[0]} ${txt[1]} ${txt[2]}`);
      }
      if (acc) root.style.setProperty("--primary", toHsl(acc));
    } else {
      root.style.removeProperty("--glass-tint");
      root.style.removeProperty("--glass-edge");
      root.style.removeProperty("--primary");
    }

    // 纯色（0）时不做透明玻璃：alpha 顶到 1，模糊归零
    const solid = t.bg_style === 0;
    const a = (t.glass_alpha || 210) / 255;
    root.style.setProperty("--glass-a-top", solid ? "1" : Math.min(1, a).toFixed(3));
    root.style.setProperty(
      "--glass-a-bot",
      solid ? "0.98" : Math.max(0.12, a - 0.12).toFixed(3),
    );
    root.style.setProperty("--glass-blur", solid ? "0px" : "26px");
  } catch {
    // 拉不到就用 CSS 里的默认值，不阻塞启动
  }
}

/** 相对亮度（0 黑 ~ 1 白），用来判断主题是深色调还是浅色调 */
function luminance([r, g, b]: [number, number, number]): number {
  return (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255;
}
