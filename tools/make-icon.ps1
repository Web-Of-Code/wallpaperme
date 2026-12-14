# Builds assets/wallpaperme.ico from "WallpaperME Logo.png":
# removes the white background around the rounded square (flood fill from the corners,
# so the white play triangle stays), crops to the square, and packs 16-256 px PNG frames.
param(
    [string]$Source = "$PSScriptRoot\..\WallpaperME Logo.png",
    [string]$Out = "$PSScriptRoot\..\assets\wallpaperme.ico"
)
Add-Type -AssemblyName System.Drawing
# Run with Windows PowerShell 5.1 (powershell.exe): System.Drawing is one assembly there.
Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @"
using System; using System.Collections.Generic; using System.Drawing; using System.Drawing.Imaging;
using System.IO; using System.Runtime.InteropServices;
public static class IconMaker {
    public static Bitmap Clean(string path) {
        var src = new Bitmap(path);
        var bmp = new Bitmap(src.Width, src.Height, PixelFormat.Format32bppArgb);
        using (var g = Graphics.FromImage(bmp)) g.DrawImage(src, 0, 0, src.Width, src.Height);
        src.Dispose();
        int w = bmp.Width, h = bmp.Height;
        var data = bmp.LockBits(new Rectangle(0, 0, w, h), ImageLockMode.ReadWrite, PixelFormat.Format32bppArgb);
        var px = new int[w * h];
        Marshal.Copy(data.Scan0, px, 0, px.Length);
        var seen = new bool[w * h];
        var q = new Queue<int>();
        foreach (var s in new[] { 0, w - 1, (h - 1) * w, h * w - 1 }) { q.Enqueue(s); seen[s] = true; }
        while (q.Count > 0) {
            int i = q.Dequeue(); int c = px[i];
            int r = (c >> 16) & 255, gg = (c >> 8) & 255, b = c & 255;
            int m = Math.Min(r, Math.Min(gg, b));
            if (m < 200) continue;                       // reached the coloured square
            int a = Math.Max(0, Math.Min(255, (255 - m) * 255 / 55)); // soft anti-aliased edge
            px[i] = (a << 24) | (c & 0xFFFFFF);
            if (m < 235) continue;                       // edge pixel: keep, stop spreading
            int x = i % w, y = i / w;
            if (x > 0 && !seen[i - 1]) { seen[i - 1] = true; q.Enqueue(i - 1); }
            if (x < w - 1 && !seen[i + 1]) { seen[i + 1] = true; q.Enqueue(i + 1); }
            if (y > 0 && !seen[i - w]) { seen[i - w] = true; q.Enqueue(i - w); }
            if (y < h - 1 && !seen[i + w]) { seen[i + w] = true; q.Enqueue(i + w); }
        }
        // Bounding box of opaque content.
        int x0 = w, y0 = h, x1 = 0, y1 = 0;
        for (int y = 0; y < h; y++) for (int x = 0; x < w; x++)
            if (((px[y * w + x] >> 24) & 255) > 16) { x0 = Math.Min(x0, x); x1 = Math.Max(x1, x); y0 = Math.Min(y0, y); y1 = Math.Max(y1, y); }
        Marshal.Copy(px, 0, data.Scan0, px.Length);
        bmp.UnlockBits(data);
        int side = Math.Max(x1 - x0, y1 - y0) + 1;
        var sq = new Bitmap(side, side, PixelFormat.Format32bppArgb);
        using (var g = Graphics.FromImage(sq)) {
            g.Clear(Color.Transparent);
            g.DrawImage(bmp, new Rectangle((side - (x1 - x0 + 1)) / 2, (side - (y1 - y0 + 1)) / 2, x1 - x0 + 1, y1 - y0 + 1),
                new Rectangle(x0, y0, x1 - x0 + 1, y1 - y0 + 1), GraphicsUnit.Pixel);
        }
        bmp.Dispose();
        return sq;
    }
    public static void WriteIco(Bitmap master, string outPath, int[] sizes) {
        var frames = new List<byte[]>();
        foreach (var s in sizes) {
            using (var f = new Bitmap(s, s, PixelFormat.Format32bppArgb))
            using (var g = Graphics.FromImage(f)) {
                g.InterpolationMode = System.Drawing.Drawing2D.InterpolationMode.HighQualityBicubic;
                g.PixelOffsetMode = System.Drawing.Drawing2D.PixelOffsetMode.HighQuality;
                g.DrawImage(master, 0, 0, s, s);
                using (var ms = new MemoryStream()) { f.Save(ms, ImageFormat.Png); frames.Add(ms.ToArray()); }
            }
        }
        using (var o = new BinaryWriter(File.Create(outPath))) {
            o.Write((short)0); o.Write((short)1); o.Write((short)sizes.Length);
            int offset = 6 + 16 * sizes.Length;
            for (int i = 0; i < sizes.Length; i++) {
                o.Write((byte)(sizes[i] >= 256 ? 0 : sizes[i])); o.Write((byte)(sizes[i] >= 256 ? 0 : sizes[i]));
                o.Write((byte)0); o.Write((byte)0); o.Write((short)1); o.Write((short)32);
                o.Write(frames[i].Length); o.Write(offset); offset += frames[i].Length;
            }
            foreach (var f in frames) o.Write(f);
        }
    }
}
"@
New-Item -ItemType Directory -Force (Split-Path $Out) | Out-Null
$master = [IconMaker]::Clean((Resolve-Path $Source))
[IconMaker]::WriteIco($master, $Out, @(16, 20, 24, 32, 40, 48, 64, 256))
$master.Save(($Out -replace '\.ico$', '-preview.png'), [System.Drawing.Imaging.ImageFormat]::Png)
"wrote $Out ($((Get-Item $Out).Length) bytes)"
# Usage: powershell.exe -NoProfile -ExecutionPolicy Bypass -File tools\make-icon.ps1
