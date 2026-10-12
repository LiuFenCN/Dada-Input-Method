using System.Runtime.InteropServices;

namespace icoview;

// 渲染 .ico 各尺寸为 PNG，并额外输出「深色/浅色背景」对照图，
// 用于检查托盘中英切换图标在两种任务栏主题下的可辨识度。
class Program
{
    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern IntPtr LoadImageW(IntPtr hinst, string name, uint type, int cx, int cy, uint flags);

    const uint IMAGE_ICON = 1;
    const uint LR_LOADFROMFILE = 0x10;
    const uint LR_DEFAULTCOLOR = 0x40;

    [DllImport("gdi32.dll")]
    static extern bool DeleteObject(IntPtr ho);

    [DllImport("user32.dll")]
    static extern IntPtr GetDC(IntPtr hwnd);

    [DllImport("user32.dll")]
    static extern int ReleaseDC(IntPtr hwnd, IntPtr hdc);

    [StructLayout(LayoutKind.Sequential)]
    struct ICONINFO
    {
        public bool fIcon;
        public int xHotspot, yHotspot;
        public IntPtr hbmMask, hbmColor;
    }

    [DllImport("gdi32.dll", CharSet = CharSet.Unicode)]
    static extern int GetObjectW(IntPtr h, int size, out ICONINFO ii);

    [DllImport("gdi32.dll")]
    static extern IntPtr CreateCompatibleDC(IntPtr hdc);

    [DllImport("gdi32.dll")]
    static extern IntPtr SelectObject(IntPtr hdc, IntPtr obj);

    [StructLayout(LayoutKind.Sequential)]
    struct BITMAPINFOHEADER
    {
        public int biSize, biWidth, biHeight;
        public ushort biPlanes, biBitCount;
        public int biCompression, biSizeImage;
        public int biXPelsPerMeter, biYPelsPerMeter;
        public int biClrUsed, biClrImportant;
    }

    [DllImport("gdi32.dll")]
    static extern int GetDIBits(IntPtr hdc, IntPtr hbm, uint start, uint cLines, byte[] lpvBits, ref BITMAPINFOHEADER lpbmi, uint usage);

    static void Main(string[] args)
    {
        string dir = args.Length > 0 ? args[0] : @"D:\Program Files\DadaIME";
        string outDir = args.Length > 1 ? args[1] : @"F:\work\vswin\dadashurufa\_ico_preview";
        Directory.CreateDirectory(outDir);

        int[] sizes = { 16, 20, 24, 32, 48 };
        string[] files = { "dada_zh.ico", "dada_en.ico", "dada_zh_light.ico", "dada_zh_dark.ico", "dada_en_light.ico", "dada_en_dark.ico" };

        foreach (var f in files)
        {
            string src = Path.Combine(dir, f);
            if (!File.Exists(src)) { Console.WriteLine($"MISS {f}"); continue; }
            foreach (var s in sizes)
            {
                IntPtr hIcon = LoadImageW(IntPtr.Zero, src, IMAGE_ICON, s, s, LR_LOADFROMFILE | LR_DEFAULTCOLOR);
                if (hIcon == IntPtr.Zero) { Console.WriteLine($"  FAIL {f} @{s} err={Marshal.GetLastWin32Error()}"); continue; }
                ICONINFO ii;
                GetObjectW(hIcon, Marshal.SizeOf<ICONINFO>(), out ii);
                int w = s, h = s;
                int maskStride = ((w + 31) / 32) * 4;
                byte[] mask = new byte[maskStride * h];
                BITMAPINFOHEADER mih = new BITMAPINFOHEADER();
                mih.biSize = Marshal.SizeOf(mih);
                mih.biWidth = w;
                mih.biHeight = h;
                mih.biPlanes = 1;
                mih.biBitCount = 1;
                mih.biCompression = 0;
                IntPtr hdcScreen = GetDC(IntPtr.Zero);
                IntPtr tmpdc = CreateCompatibleDC(hdcScreen);
                IntPtr old = SelectObject(tmpdc, ii.hbmMask);
                GetDIBits(tmpdc, ii.hbmMask, 0, (uint)h, mask, ref mih, 0);
                SelectObject(tmpdc, old);
                tmpdc = CreateCompatibleDC(hdcScreen);
                old = SelectObject(tmpdc, ii.hbmColor);
                byte[] bgra = new byte[w * h * 4];
                mih.biBitCount = 32;
                mih.biHeight = -h;
                GetDIBits(tmpdc, ii.hbmColor, 0, (uint)h, bgra, ref mih, 0);
                SelectObject(tmpdc, old);
                ReleaseDC(IntPtr.Zero, hdcScreen);

                for (int y = 0; y < h; y++)
                {
                    for (int x = 0; x < w; x++)
                    {
                        int i = y * w + x;
                        byte a = bgra[i * 4 + 3];
                        int bit = (mask[y * maskStride + (x / 8)] >> (7 - (x % 8))) & 1;
                        if (a == 0) a = (byte)(bit == 1 ? 0 : 255);
                        bgra[i * 4 + 3] = a;
                    }
                }

                using var bmp = new System.Drawing.Bitmap(w, h, System.Drawing.Imaging.PixelFormat.Format32bppArgb);
                var bd = bmp.LockBits(new System.Drawing.Rectangle(0, 0, w, h), System.Drawing.Imaging.ImageLockMode.WriteOnly, System.Drawing.Imaging.PixelFormat.Format32bppArgb);
                System.Runtime.InteropServices.Marshal.Copy(bgra, 0, bd.Scan0, bgra.Length);
                bmp.UnlockBits(bd);

                int pad = 8;
                using var cmp = new System.Drawing.Bitmap(w * 2 + pad, h * 2 + pad, System.Drawing.Imaging.PixelFormat.Format32bppArgb);
                using (var g = System.Drawing.Graphics.FromImage(cmp))
                {
                    g.FillRectangle(System.Drawing.Brushes.White, 0, 0, w, h);
                    g.FillRectangle(System.Drawing.Brushes.Black, w + pad, 0, w, h);
                    g.FillRectangle(System.Drawing.Brushes.White, 0, h + pad, w, h);
                    g.FillRectangle(System.Drawing.Brushes.Black, w + pad, h + pad, w, h);
                }
                using (var g = System.Drawing.Graphics.FromImage(cmp))
                {
                    g.DrawImage(bmp, 0, 0, w, h);
                    g.DrawImage(bmp, w + pad, 0, w, h);
                    g.DrawImage(bmp, 0, h + pad, w, h);
                    g.DrawImage(bmp, w + pad, h + pad, w, h);
                }
                cmp.Save(Path.Combine(outDir, $"{Path.GetFileNameWithoutExtension(f)}_{s}.png"), System.Drawing.Imaging.ImageFormat.Png);

                using (var big = new System.Drawing.Bitmap(w * 8, h * 8, System.Drawing.Imaging.PixelFormat.Format32bppArgb))
                {
                    using var gg = System.Drawing.Graphics.FromImage(big);
                    gg.Clear(System.Drawing.Color.FromArgb(210, 210, 210));
                    gg.InterpolationMode = System.Drawing.Drawing2D.InterpolationMode.NearestNeighbor;
                    gg.PixelOffsetMode = System.Drawing.Drawing2D.PixelOffsetMode.Half;
                    gg.DrawImage(bmp, 0, 0, w * 8, h * 8);
                    big.Save(Path.Combine(outDir, $"{Path.GetFileNameWithoutExtension(f)}_{s}_big.png"), System.Drawing.Imaging.ImageFormat.Png);
                }
                DeleteObject(hIcon);
                DeleteObject(ii.hbmColor);
                DeleteObject(ii.hbmMask);
            }
            Console.WriteLine($"OK {f}");
        }
        Console.WriteLine("OUT " + outDir);
    }
}
