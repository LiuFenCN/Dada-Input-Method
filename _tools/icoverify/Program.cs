using System.Drawing;
using System.Drawing.Imaging;

namespace icoverify;

// 验证安装目录里的 .ico：用 System.Drawing Icon.ToBitmap()（已证明能正确
// 解出 PNG 压缩条目），输出各尺寸对照图。注意不要用 GetObjectW+GetDIBits ——
// 对 PNG 压缩的 32bpp 条目取不到像素（会得到全空图），曾误判"图标是空白"。
class Program
{
    static void Main(string[] args)
    {
        string dir = args.Length > 0 ? args[0] : @"D:\Program Files\DadaIME";
        string outDir = args.Length > 1 ? args[1] : @"F:\work\vswin\dadashurufa\_ico_verify";
        Directory.CreateDirectory(outDir);

        int[] show = { 16, 20, 24, 32, 48 };
        string[] files = { "dada_zh.ico", "dada_en.ico", "dada_zh_light.ico", "dada_zh_dark.ico", "dada_en_light.ico", "dada_en_dark.ico" };

        foreach (var dark in new[] { false, true })
        {
            int cell = 64, pad = 10, label = 0;
            int W = show.Length * (cell + pad) + pad + label;
            int H = (cell + pad) * 2 + pad + label;
            using var bmp = new Bitmap(W, H, PixelFormat.Format32bppArgb);
            using (var g = Graphics.FromImage(bmp))
            {
                g.Clear(dark ? Color.FromArgb(32, 32, 36) : Color.FromArgb(243, 243, 243));
                g.SmoothingMode = System.Drawing.Drawing2D.SmoothingMode.AntiAlias;
                g.InterpolationMode = System.Drawing.Drawing2D.InterpolationMode.NearestNeighbor;
                using var f = new Font("Segoe UI", 9f, FontStyle.Regular, GraphicsUnit.Pixel);
                using var fb = new SolidBrush(dark ? Color.White : Color.Black);
                g.DrawString("ZH", f, fb, 2, 4);
                g.DrawString("EN", f, fb, 2, cell + pad + 4);
                for (int i = 0; i < show.Length; i++)
                {
                    int s = show[i];
                    int x = label + pad + i * (cell + pad);
                    int y = label + pad;
                    Draw(g, dir, files, dark, false, s, x, y, cell);
                    Draw(g, dir, files, dark, true, s, x, y + cell + pad, cell);
                    using var f2 = new Font("Segoe UI", 8f, FontStyle.Regular, GraphicsUnit.Pixel);
                    g.DrawString(s.ToString(), f2, fb, x + cell / 2 - 6, y + cell + 1);
                }
            }
            string name = "verify_" + (dark ? "dark" : "light") + ".png";
            bmp.Save(Path.Combine(outDir, name), ImageFormat.Png);
            Console.WriteLine("wrote " + name);
        }
    }

    static void Draw(Graphics g, string dir, string[] files, bool dark, bool en, int s, int x, int y, int cell)
    {
        // 优先主题版，其次无后缀版（与运行时 icon_for 的回退顺序一致）
        string baseName = en ? "dada_en" : "dada_zh";
        string[] cands = dark
            ? new[] { baseName + "_dark.ico", baseName + ".ico" }
            : new[] { baseName + "_light.ico", baseName + ".ico" };
        foreach (var c in cands)
        {
            string p = Path.Combine(dir, c);
            if (!File.Exists(p)) continue;
            try
            {
                using var ic = new Icon(p, s, s);
                using var ib = ic.ToBitmap();
                g.DrawImage(ib, x + (cell - s) / 2, y + (cell - s) / 2, s, s);
                return;
            }
            catch { }
        }
    }
}
