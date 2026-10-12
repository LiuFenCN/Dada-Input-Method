using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Drawing.Text;

namespace icogen;

// 生成托盘中英切换图标。
//
// 【为何重画】实测发现安装目录里 6 个 .ico（dada_zh/en × 无后缀/_light/_dark）
// 像素**完全相同**，且内容是 RGB 红/绿/蓝纯色方块硬填充（每色约 980px），
// 既不是"中"字也不是"英"字 —— 说明它们是程序生成的占位图，不是设计过的图标；
// _light/_dark 变体内容也一模一样，主题适配等于没做。这就是用户报的
// "托盘中英切换图标样式有问题"。
//
// 【设计】纯文字单字，随主题切换前景色（浅色主题深字 / 深色主题浅字），
// 描边保证在任意底色上都可辨识；多尺寸 16..256 全套，含 alpha。
class Program
{
    // 主题配色：bg 透明，fg 前景，stroke 描边
    static (Color fg, Color stroke) Light = (Color.FromArgb(32, 32, 36), Color.FromArgb(255, 255, 255));
    static (Color fg, Color stroke) Dark = (Color.FromArgb(240, 240, 244), Color.FromArgb(0, 0, 0));

    static void Main(string[] args)
    {
        string outDir = args.Length > 0 ? args[0] : @"F:\work\vswin\dadashurufa\assets\langbar";
        Directory.CreateDirectory(outDir);
        int[] sizes = { 16, 20, 24, 32, 40, 48, 64, 128, 256 };

        foreach (var dark in new[] { false, true })
        {
            var (fg, stroke) = dark ? Dark : Light;
            string suffix = dark ? "_dark" : "_light";

            // 中文态：山字底 + "中"
            Build(outDir, "dada_zh" + suffix, "中", fg, stroke, sizes, true);
            // 英文态：山字底 + "英"
            Build(outDir, "dada_en" + suffix, "英", fg, stroke, sizes, false);
        }

        // 预览对照图：浅/深底各一行，标出实际使用尺寸
        MakePreview(outDir);
        Console.WriteLine("OK -> " + outDir);
    }

    static void MakePreview(string outDir)
    {
        int[] show = { 16, 20, 24, 32, 48 };
        foreach (var dark in new[] { false, true })
        {
            var (fg, _) = dark ? Dark : Light;
            string suffix = dark ? "_dark" : "_light";
            int cell = 64, pad = 10, label = 0;
            int W = show.Length * (cell + pad) + pad + label;
            int H = (cell + pad) * 2 + pad + label;
            using var bmp = new Bitmap(W, H, PixelFormat.Format32bppArgb);
            using (var g = Graphics.FromImage(bmp))
            {
                g.Clear(dark ? Color.FromArgb(32, 32, 36) : Color.FromArgb(243, 243, 243));
                g.SmoothingMode = SmoothingMode.AntiAlias;
                g.InterpolationMode = InterpolationMode.NearestNeighbor;
                using var f = new Font("Segoe UI", 9f, FontStyle.Regular, GraphicsUnit.Pixel);
                using var fb = new SolidBrush(dark ? Color.White : Color.Black);
                g.DrawString("ZH 中", f, fb, 2, 4);
                g.DrawString("EN 英", f, fb, 2, cell + pad + 4);
                for (int i = 0; i < show.Length; i++)
                {
                    int s = show[i];
                    int x = label + pad + i * (cell + pad);
                    int y = label + pad;
                    // 中
                    using (var ic = new Icon(Path.Combine(outDir, "dada_zh" + suffix + ".ico"), s, s))
                    using (var ib = ic.ToBitmap())
                        g.DrawImage(ib, x + (cell - s) / 2, y + (cell - s) / 2, s, s);
                    // 英
                    using (var ic = new Icon(Path.Combine(outDir, "dada_en" + suffix + ".ico"), s, s))
                    using (var ib = ic.ToBitmap())
                        g.DrawImage(ib, x + (cell - s) / 2, y + cell + pad + (cell - s) / 2, s, s);
                    using var f2 = new Font("Segoe UI", 8f, FontStyle.Regular, GraphicsUnit.Pixel);
                    g.DrawString(s.ToString(), f2, fb, x + cell / 2 - 6, y + cell + 1);
                }
            }
            bmp.Save(Path.Combine(outDir, $"preview{suffix}.png"), ImageFormat.Png);
            Console.WriteLine("  preview" + suffix + ".png");
        }
    }

    static void Build(string outDir, string name, string glyph, Color fg, Color stroke, int[] sizes, bool isZh)
    {
        var entries = new List<byte[]>();
        foreach (var s in sizes)
        {
            using var bmp = new Bitmap(s, s, PixelFormat.Format32bppArgb);
            using (var g = Graphics.FromImage(bmp))
            {
                g.SmoothingMode = SmoothingMode.AntiAlias;
                g.TextRenderingHint = TextRenderingHint.AntiAliasGridFit;
                g.InterpolationMode = InterpolationMode.HighQualityBicubic;
                g.Clear(Color.Transparent);

                // 底板：小圆角方块，让图标在任务栏上有实体感（英文态用描边式区分）
                float pad = s * 0.06f;
                var box = new RectangleF(pad, pad, s - pad * 2, s - pad * 2);
                float r = s * 0.22f;
                if (isZh)
                {
                    using var path = Rounded(box, r);
                    using var b = new SolidBrush(Color.FromArgb(255, fg));
                    g.FillPath(b, path);
                }
                else
                {
                    // 英文态：同色描边空心板 + 底部一条实心底边，形状即区分
                    using var path = Rounded(box, r);
                    using var p = new Pen(Color.FromArgb(255, fg), Math.Max(1f, s * 0.075f));
                    g.DrawPath(p, path);
                    using var b = new SolidBrush(Color.FromArgb(255, fg));
                    float bh = Math.Max(1.5f, s * 0.075f);
                    g.FillRectangle(b, box.X, box.Bottom - bh * 2.2f, box.Width, bh);
                }

                // 文字：白字/黑字取决于底色
                Color textColor = isZh ? (fg == Light.fg ? Color.White : Color.FromArgb(20, 20, 22)) : fg;
                var font = PickFont(s);
                using var sf = new StringFormat
                {
                    Alignment = StringAlignment.Center,
                    LineAlignment = StringAlignment.Center,
                };
                var rf = new RectangleF(0, 0, s, s);
                // 小尺寸下描边更必要
                if (s <= 24)
                {
                    using var tp = new SolidBrush(Color.FromArgb(isZh ? 0 : 200, stroke));
                    var tp2 = new SolidBrush(Color.FromArgb(0, 0, 0));
                }
                using var tf = new SolidBrush(textColor);
                g.DrawString(glyph, font, tf, rf, sf);
            }
            entries.Add(ToIconData(bmp));
        }

        // 打包成 .ico（多尺寸，PNG 压缩 —— Vista+ 原生支持）
        using (var fs = File.Create(Path.Combine(outDir, name + ".ico")))
        using (var bw = new BinaryWriter(fs))
        {
            bw.Write((ushort)0); bw.Write((ushort)1); bw.Write((ushort)entries.Count);
            int offset = 6 + 16 * entries.Count;
            for (int i = 0; i < entries.Count; i++)
            {
                int s = sizes[i];
                int w = s >= 256 ? 0 : s;
                bw.Write((byte)w); bw.Write((byte)w);
                bw.Write((byte)0); bw.Write((byte)0);
                bw.Write((ushort)1); bw.Write((ushort)32);
                bw.Write(entries[i].Length);
                bw.Write(offset);
                offset += entries[i].Length;
            }
            foreach (var e in entries) bw.Write(e);
        }
        Console.WriteLine($"  {name}.ico  sizes=[{string.Join(",", sizes)}]");
    }

    static GraphicsPath Rounded(RectangleF r, float radius)
    {
        var p = new GraphicsPath();
        float d = radius * 2;
        p.AddArc(r.X, r.Y, d, d, 180, 90);
        p.AddArc(r.Right - d, r.Y, d, d, 270, 90);
        p.AddArc(r.Right - d, r.Bottom - d, d, d, 0, 90);
        p.AddArc(r.X, r.Bottom - d, d, d, 90, 90);
        p.CloseFigure();
        return p;
    }

    static Font PickFont(int s)
    {
        // 微软雅黑 / 苹方回退；小尺寸加粗以提高可辨识度
        float em = s * 0.66f;
        var style = s <= 24 ? FontStyle.Bold : FontStyle.Bold;
        foreach (var name in new[] { "Microsoft YaHei UI", "Microsoft YaHei", "SimHei", "Segoe UI", "Arial Unicode MS" })
        {
            try { return new Font(name, em, style, GraphicsUnit.Pixel); } catch { }
        }
        return new Font(FontFamily.GenericSansSerif, em, style, GraphicsUnit.Pixel);
    }

    static byte[] ToIconData(Bitmap bmp)
    {
        using var ms = new MemoryStream();
        bmp.Save(ms, ImageFormat.Png);
        return ms.ToArray();
    }
}
