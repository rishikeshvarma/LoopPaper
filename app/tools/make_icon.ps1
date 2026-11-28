# Draws the LoopPaper icon (rounded tile, loop arrow, play triangle) and writes a multi-size .ico.
param([string]$Out = "$PSScriptRoot\..\assets\app.ico")

Add-Type -AssemblyName System.Drawing
$src = @'
using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.IO;

public static class IconMaker
{
    static Bitmap Draw(int s)
    {
        var bmp = new Bitmap(s, s, PixelFormat.Format32bppArgb);
        using (var g = Graphics.FromImage(bmp))
        {
            g.SmoothingMode = SmoothingMode.AntiAlias;
            g.PixelOffsetMode = PixelOffsetMode.HighQuality;
            g.Clear(Color.Transparent);
            float r = s * 0.22f, pad = s * 0.04f;
            var rect = new RectangleF(pad, pad, s - 2 * pad, s - 2 * pad);
            using (var path = new GraphicsPath())
            {
                path.AddArc(rect.X, rect.Y, r * 2, r * 2, 180, 90);
                path.AddArc(rect.Right - r * 2, rect.Y, r * 2, r * 2, 270, 90);
                path.AddArc(rect.Right - r * 2, rect.Bottom - r * 2, r * 2, r * 2, 0, 90);
                path.AddArc(rect.X, rect.Bottom - r * 2, r * 2, r * 2, 90, 90);
                path.CloseFigure();
                using (var br = new LinearGradientBrush(rect, Color.FromArgb(255, 18, 32, 92), Color.FromArgb(255, 214, 24, 52), 45f))
                    g.FillPath(br, path);
            }
            float cx = s / 2f, cy = s / 2f, rad = s * 0.29f;
            float w = Math.Max(1.5f, s * 0.075f);
            using (var pen = new Pen(Color.FromArgb(235, 255, 255, 255), w))
            {
                pen.StartCap = LineCap.Round; pen.EndCap = LineCap.Round;
                g.DrawArc(pen, cx - rad, cy - rad, rad * 2, rad * 2, -60, 300);
            }
            // arrow head at the end of the loop arc
            double a = -60 * Math.PI / 180.0;
            float ax = cx + rad * (float)Math.Cos(a), ay = cy + rad * (float)Math.Sin(a);
            float h = s * 0.13f;
            using (var br = new SolidBrush(Color.FromArgb(235, 255, 255, 255)))
            {
                g.FillPolygon(br, new[] {
                    new PointF(ax + h * 0.9f, ay + h * 0.15f),
                    new PointF(ax - h * 0.35f, ay - h * 0.75f),
                    new PointF(ax - h * 0.25f, ay + h * 0.75f) });
                float t = s * 0.17f;
                g.FillPolygon(br, new[] {
                    new PointF(cx - t * 0.55f, cy - t * 0.8f),
                    new PointF(cx + t * 0.85f, cy),
                    new PointF(cx - t * 0.55f, cy + t * 0.8f) });
            }
        }
        return bmp;
    }

    static byte[] Dib(Bitmap b)
    {
        int s = b.Width;
        using (var ms = new MemoryStream())
        using (var w = new BinaryWriter(ms))
        {
            w.Write(40); w.Write(s); w.Write(s * 2); w.Write((short)1); w.Write((short)32);
            w.Write(0); w.Write(0); w.Write(0); w.Write(0); w.Write(0); w.Write(0);
            for (int y = s - 1; y >= 0; y--)
                for (int x = 0; x < s; x++)
                {
                    Color c = b.GetPixel(x, y);
                    w.Write(c.B); w.Write(c.G); w.Write(c.R); w.Write(c.A);
                }
            int maskRow = ((s + 31) / 32) * 4;
            w.Write(new byte[maskRow * s]);
            return ms.ToArray();
        }
    }

    public static void Make(string outPath)
    {
        int[] sizes = { 16, 20, 24, 32, 40, 48, 64, 256 };
        var images = new List<byte[]>();
        foreach (int s in sizes)
            using (var b = Draw(s))
            {
                if (s >= 256) { using (var ms = new MemoryStream()) { b.Save(ms, ImageFormat.Png); images.Add(ms.ToArray()); } }
                else images.Add(Dib(b));
            }
        using (var fs = File.Create(outPath))
        using (var w = new BinaryWriter(fs))
        {
            w.Write((short)0); w.Write((short)1); w.Write((short)sizes.Length);
            int offset = 6 + 16 * sizes.Length;
            for (int i = 0; i < sizes.Length; i++)
            {
                int s = sizes[i];
                w.Write((byte)(s >= 256 ? 0 : s)); w.Write((byte)(s >= 256 ? 0 : s));
                w.Write((byte)0); w.Write((byte)0); w.Write((short)1); w.Write((short)32);
                w.Write(images[i].Length); w.Write(offset);
                offset += images[i].Length;
            }
            foreach (var img in images) w.Write(img);
        }
        using (var b = Draw(512)) b.Save(Path.ChangeExtension(outPath, ".png"), ImageFormat.Png);
    }
}
'@
Add-Type -TypeDefinition $src -ReferencedAssemblies System.Drawing
[IconMaker]::Make((Resolve-Path (Split-Path $Out -Parent)).Path + "\" + (Split-Path $Out -Leaf))
Get-Item $Out | Select-Object Name, Length
