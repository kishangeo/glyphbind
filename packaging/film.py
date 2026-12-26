"""Makes a GIF and an MP4 from the frames that a demo build of Glyphbind saved.

Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

    cargo build -p glyphbind-app --features demo
    (run it with GLYPHBIND_PLAY=script.txt and GLYPHBIND_REC=frames; see glyphbind-app/src/demo.rs)
    python packaging/film.py frames out/citations [width]

Needs Pillow. The MP4 (H.264) is written by Windows itself, so on other systems only the GIF is made.
"""
import os
import pathlib
import subprocess
import sys
import tempfile

from PIL import Image

FPS = 15
PS = r"""
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$null = [Windows.Media.Editing.MediaComposition, Windows.Media.Editing, ContentType = WindowsRuntime]
$null = [Windows.Storage.StorageFile, Windows.Storage, ContentType = WindowsRuntime]
$null = [Windows.Media.MediaProperties.MediaEncodingProfile, Windows.Media.MediaProperties, ContentType = WindowsRuntime]
$null = [Windows.Media.Transcoding.TranscodeFailureReason, Windows.Media.Transcoding, ContentType = WindowsRuntime]
$ext = [System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object { $_.Name -eq 'AsTask' -and $_.IsGenericMethod }
$one = $ext | Where-Object { $_.GetGenericArguments().Count -eq 1 -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' } | Select-Object -First 1
$two = $ext | Where-Object { $_.GetGenericArguments().Count -eq 2 -and $_.GetParameters().Count -eq 1 } | Select-Object -First 1
$add = [System.Collections.Generic.ICollection[Windows.Media.Editing.MediaClip]].GetMethod('Add')
function Wait-One($op, $type) { $t = $one.MakeGenericMethod($type).Invoke($null, @($op)); $t.Wait(); $t.Result }
$film = New-Object Windows.Media.Editing.MediaComposition
foreach ($line in Get-Content -Encoding UTF8 (Join-Path $env:FILM_DIR 'list.txt')) {
    $n, $name = $line -split ' ', 2
    $f = Wait-One ([Windows.Storage.StorageFile]::GetFileFromPathAsync((Join-Path $env:FILM_DIR $name))) ([Windows.Storage.StorageFile])
    $clip = (Wait-One ([Windows.Media.Editing.MediaClip]::CreateFromImageFileAsync($f, [TimeSpan]::FromTicks([long]([double]$n * 10000000 / __FPS__)))) ([Windows.Media.Editing.MediaClip]))
    $null = $add.Invoke($film.Clips, @($clip))
}
$dir = Wait-One ([Windows.Storage.StorageFolder, Windows.Storage, ContentType = WindowsRuntime]::GetFolderFromPathAsync($env:FILM_DIR)) ([Windows.Storage.StorageFolder])
$out = Wait-One ($dir.CreateFileAsync('film.mp4', [Windows.Storage.CreationCollisionOption]::ReplaceExisting)) ([Windows.Storage.StorageFile])
$p = [Windows.Media.MediaProperties.MediaEncodingProfile]::CreateMp4([Windows.Media.MediaProperties.VideoEncodingQuality]::HD720p)
$p.Video.Width = [uint32]$env:FILM_W; $p.Video.Height = [uint32]$env:FILM_H; $p.Video.Bitrate = 450000
$p.Video.FrameRate.Numerator = 30; $p.Video.FrameRate.Denominator = 1; $p.Audio = $null
$t = $two.MakeGenericMethod([Windows.Media.Transcoding.TranscodeFailureReason], [double]).Invoke($null, @($film.RenderToFileAsync($out, [Windows.Media.Editing.MediaTrimmingPreference]::Precise, $p)))
$t.Wait(); if ("$($t.Result)" -ne 'None') { throw "$($t.Result)" }
"""


def frames(folder):
    """The pictures with the number of frames each stays on screen."""
    out = []
    last = None
    for f in sorted(pathlib.Path(folder).glob("*.rgba")):
        data = f.read_bytes()
        if data == last:
            out[-1][1] += 1
            continue
        last = data
        w, h = map(int, f.stem.split("_")[-1].split("x"))
        out.append([Image.frombytes("RGBA", (w, h), data).convert("RGB"), 1])
    return out


def main():
    folder, target = sys.argv[1], pathlib.Path(sys.argv[2])
    width = int(sys.argv[3]) if len(sys.argv) > 3 else 880
    shots = frames(folder)
    if not shots:
        sys.exit("no frames in " + folder)
    target.parent.mkdir(parents=True, exist_ok=True)
    w, h = shots[0][0].size
    shots[-1][1] += FPS * 2  # The end stays for two seconds before it starts again.

    small = [(i.resize((width, round(h * width / w)), Image.LANCZOS), n) for i, n in shots]
    # One palette for the whole film, made from pictures all along it, so that nothing flickers.
    some = [i for i, _ in small[:: max(1, len(small) // 8)]]
    sheet = Image.new("RGB", (width, some[0].height * len(some)))
    for k, i in enumerate(some):
        sheet.paste(i, (0, k * i.height))
    pal = sheet.quantize(256, method=Image.Quantize.MAXCOVERAGE, dither=Image.Dither.NONE)
    gif = [i.quantize(palette=pal, dither=Image.Dither.NONE) for i, _ in small]
    gif[0].save(target.with_suffix(".gif"), save_all=True, append_images=gif[1:], duration=[round(n * 100 / FPS) * 10 for _, n in small], loop=0, optimize=True)
    small[-1][0].save(target.with_suffix(".webp"), quality=85)

    if sys.platform == "win32":
        with tempfile.TemporaryDirectory() as d:
            d = pathlib.Path(d).resolve()
            w, h = w // 2 * 2, h // 2 * 2
            lines = []
            for k, (i, n) in enumerate(shots):
                i.crop((0, 0, w, h)).save(d / f"{k:05}.png", compress_level=1)
                lines.append(f"{n} {k:05}.png")
            (d / "list.txt").write_text("\n".join(lines), encoding="utf8")
            (d / "film.ps1").write_text(PS.replace("__FPS__", str(FPS)), encoding="utf8")
            env = dict(os.environ, FILM_DIR=str(d), FILM_W=str(w), FILM_H=str(h))
            subprocess.run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(d / "film.ps1")], env=env, check=True)
            target.with_suffix(".mp4").write_bytes((d / "film.mp4").read_bytes())
    print(target, len(shots), "pictures,", round(sum(n for _, n in shots) / FPS, 1), "s")


if __name__ == "__main__":
    main()
