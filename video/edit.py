#!/usr/bin/env python3
"""Builds the WireFerry video from video/clips and the narration (Kokoro voice af_heart by default) in
video/voice:  python video/edit.py [--skip-compose] [--only s3,s4]

Output: video/work/edit/wireferry.mp4 (1920x1080, 30 fps).

Steps, for each part:
  compose  the clips on the background (the demo windows side by side, idle
           stretches shrunk; your shot 1 and 2 clips cut and sped up), cached
           in work/edit/<part>-a.mp4 (--skip-compose reuses them);
  fit      sped up or slowed down to the part's length;
  animate  a camera that drifts and zooms in on what matters, captions that
           slide in, cards whose lines pop in one after another;
then all parts are joined with short transitions and the narration is laid
over them, each line starting just after its part comes in.
"""
import argparse
import os
import subprocess
from pathlib import Path

HERE = Path(__file__).resolve().parent
os.chdir(HERE)

FFBIN = Path("G:/ClaudeWorkspace/tools/ffmpeg/bin")
FF = str(FFBIN / "ffmpeg.exe")
FP = str(FFBIN / "ffprobe.exe")
FONTS = "../../../tools/fonts"  # relative: a drive letter's colon needs escaping in filters
SEMI = f"{FONTS}/Poppins-SemiBold.ttf"
BOLD = f"{FONTS}/Poppins-Bold.ttf"
REG = f"{FONTS}/Poppins-Regular.ttf"
W = Path("work/edit")
C = Path("clips")
FPS = 30
BG = "0x0c161b"
ACCENT = "0x26b5c4"
SOFT = "0xa9d6dc"
XFADE = 0.5  # transition length
ENC = ["-c:v", "libx264", "-crf", "14", "-preset", "veryfast", "-pix_fmt", "yuv420p", "-r", str(FPS)]


def ff(*args):
    subprocess.run([FF, "-hide_banner", "-loglevel", "error", "-y", *map(str, args)], check=True)


def dur(p):
    out = subprocess.check_output([FP, "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", str(p)])
    return float(out)


def script(name, graph):
    """Writes a filter graph to a file (no shell quoting to fight)."""
    p = W / f"{name}.filter"
    p.write_text(graph, encoding="utf-8")
    return p.as_posix()


def textfile(name, s):
    p = W / f"{name}.txt"
    p.write_text(s, encoding="utf-8")
    return p.as_posix()


def e(expr):
    """Escapes an expression for use as a filter option value."""
    return expr.replace("\\", "\\\\").replace(",", "\\,").replace(":", "\\:").replace("'", "\\'")


def ease(t0, t1, var="t"):
    """0 before t0, 1 after t1, smooth in between."""
    s = f"clip(({var}-({t0}))/({max(t1 - t0, 0.001)}),0,1)"
    return f"({s}*{s}*(3-2*{s}))"


def keyed(keys, i, var):
    """Smoothly interpolates column i of keyframes [(t, ...)] over var."""
    expr = str(keys[-1][i])
    for a, b in reversed(list(zip(keys, keys[1:]))):
        expr = f"if(lt({var},{b[0]}),{a[i]}+({b[i]}-({a[i]}))*{ease(a[0], b[0], var)},{expr})"
    return expr


def mask(name, w, h, r):
    """A white rounded rectangle on black, w x h, corner radius r."""
    out = W / f"mask-{name}.png"
    if out.exists():
        return out.as_posix()
    R = r
    lum = (
        f"255*not(lt(X,{R})*lt(Y,{R})*gt(hypot({R}-X,{R}-Y),{R})"
        f"+gt(X,W-1-{R})*lt(Y,{R})*gt(hypot(X-(W-1-{R}),{R}-Y),{R})"
        f"+lt(X,{R})*gt(Y,H-1-{R})*gt(hypot({R}-X,Y-(H-1-{R})),{R})"
        f"+gt(X,W-1-{R})*gt(Y,H-1-{R})*gt(hypot(X-(W-1-{R}),Y-(H-1-{R})),{R}))"
    )
    ff("-f", "lavfi", "-i", f"color=white:s={w}x{h},format=gray", "-/vf", script(f"mask-{name}", f"geq=lum={e(lum)}"), "-frames:v", "1", out)
    return out.as_posix()


# A still image repeated inside the filter, made only as fast as it's used.
HOLD = "loop=loop=-1:size=1,setpts=N/30/TB"


def shadowed_bg(name, boxes):
    """The background with a soft shadow under each (x, y, w, h, r) box."""
    out = W / f"bg-{name}.png"
    if out.exists():
        return out.as_posix()
    inputs = ["-i", W / "bg.png"]
    graph = [f"color=black@0:s=1920x1080:d=1,format=rgba[c0]"]
    for k, (x, y, w, h, r) in enumerate(boxes):
        inputs += ["-i", mask(f"{w}x{h}r{r}", w, h, r)]
        graph.append(f"color=black:s={w}x{h}:d=1,format=rgba[k{k}];[{k + 1}:v]format=gray[m{k}];[k{k}][m{k}]alphamerge,colorchannelmixer=aa=0.7[s{k}];[c{k}][s{k}]overlay={x}:{y + 12}[c{k + 1}]")
    graph.append(f"[c{len(boxes)}]gblur=sigma=22[b];[0:v][b]overlay[o]")
    ff(*inputs, "-/filter_complex", script(f"bg-{name}", ";".join(graph)), "-map", "[o]", "-frames:v", "1", out)
    return out.as_posix()


# ---------------------------------------------------------------- compose

DEMO_W, DEMO_H, DEMO_Y = 838, 880, 170
SHRINK = "mpdecimate=max=12,setpts=N/30/TB"


def compose_demo(name, clips, spans=None):
    """The demo windows (944x992 captures) side by side: idle stretches shrunk,
    or only the given [(start, end, speed)] spans of the recording."""
    xs = [98, 984] if len(clips) == 2 else [541]
    bg = shadowed_bg(f"demo{len(clips)}", [(x, DEMO_Y, DEMO_W, DEMO_H, 16) for x in xs])
    m = mask(f"{DEMO_W}x{DEMO_H}r16", DEMO_W, DEMO_H, 16)
    n = len(clips)
    inputs = []
    for c in clips:
        inputs += ["-i", C / c]
    inputs += ["-i", bg, "-i", m]
    g = [f"[{n + 1}:v]format=gray,{HOLD},split={n}" + "".join(f"[m{i}]" for i in range(n))]
    for i in range(n):
        g.append(f"[{i}:v]fps=30,scale={DEMO_W}:{DEMO_H}:flags=lanczos,format=rgba[a{i}];[a{i}][m{i}]alphamerge=shortest=1[w{i}]")
    g.append(f"[{n}:v]{HOLD}[b0]")
    for i in range(n):
        g.append(f"[b{i}][w{i}]overlay={xs[i]}:{DEMO_Y}:shortest=1[b{i + 1}]")
    if spans:
        g.append(pieces(f"[b{n}]", spans).replace("[cut]", "[c]") + ";[c]format=yuv420p[v]")
    else:
        g.append(f"[b{n}]{SHRINK},format=yuv420p[v]")
    if spans:
        inputs += ["-t", f"{sum((b - a) / sp for a, b, sp in spans):.3f}"]
    ff(*inputs, "-/filter_complex", script(f"{name}-compose", ";".join(g)), "-map", "[v]", *ENC, W / f"{name}-a.mp4")


def pieces(src, spans):
    """Cuts [(start, end, speed)] out of stream src and joins them."""
    g, labels = [], []
    g.append(f"{src}split={len(spans)}" + "".join(f"[p{i}]" for i in range(len(spans))))
    for i, (a, b, sp) in enumerate(spans):
        g.append(f"[p{i}]trim=start={a}:end={b},setpts=(PTS-STARTPTS)/{sp}[q{i}]")
        labels.append(f"[q{i}]")
    g.append("".join(labels) + f"concat=n={len(spans)}:v=1,fps=30[cut]")
    return ";".join(g)


# Shot 1: your PC (1280x720) and phone (720x1610) clips. The phone recording
# runs 8.3 s behind the PC's; the transfer starts on the PC at 9.5 s and
# takes 27 s.
S1_START, S1_END, S1_PHONE_LAG, S1_T0, S1_SECS = 7.5, 39.0, 8.3, 9.5, 27
S1_SPANS = [(0, 2.6, 1), (2.6, 27.5, 6), (27.5, 31.5, 1)]  # after the cut at S1_START
PC_CROP = (30, 62, 1212, 508)  # Explorer and the WireFerry window
PC_W, PC_H, PC_X, PC_Y = 1330, 557, 70, 300
PH_W, PH_H, PH_X, PH_Y = 394, 880, 1460, 170


def compose_shot1():
    bg = shadowed_bg("shot1", [(PC_X, PC_Y, PC_W, PC_H, 14), (PH_X, PH_Y, PH_W, PH_H, 36)])
    mpc = mask(f"{PC_W}x{PC_H}r14", PC_W, PC_H, 14)
    mph = mask(f"{PH_W}x{PH_H}r36", PH_W, PH_H, 36)
    cx, cy, cw, ch = PC_CROP
    t0 = S1_T0 - S1_START
    timer = textfile("s1-timer", f"%{{eif:floor(clip(t-{t0},0,{S1_SECS})):d}}.%{{eif:mod(floor(10*clip(t-{t0},0,{S1_SECS})),10):d}} s")
    # The file's name (a downloaded video's title) is blurred where it shows:
    # blurred crops laid back over the frame. PC: (x, y, w, h); phone: also
    # the phone-clip seconds it shows for.
    pc_blur = [(330, 185, 74, 92), (984, 176, 218, 20), (553, 232, 114, 17)]
    ph_blur = [(146, 376, 420, 44, 0, 999), (0, 40, 720, 290, 0.8, 4.2)]
    g = [f"[3:v]format=gray,{HOLD}[mpc]", f"[4:v]format=gray,{HOLD}[mph]"]
    g.append(f"[0:v]trim=start={S1_START}:end={S1_END},setpts=PTS-STARTPTS,fps=30,split={len(pc_blur) + 1}[pc0]" + "".join(f"[pb{i}]" for i in range(len(pc_blur))))
    last = "[pc0]"
    for i, (x, y, w, h) in enumerate(pc_blur):
        g.append(f"[pb{i}]crop={w}:{h}:{x}:{y},gblur=sigma=7:steps=3[pbb{i}];{last}[pbb{i}]overlay={x}:{y}[pc{i + 1}]")
        last = f"[pc{i + 1}]"
    g.append(f"{last}crop={cw}:{ch}:{cx}:{cy},scale={PC_W}:{PC_H}:flags=lanczos,format=rgba[pca];[pca][mpc]alphamerge=shortest=1[pcw]")
    # The phone clip starts S1_PHONE_LAG s after the PC's; hold its first frame until then.
    lead = S1_PHONE_LAG - S1_START
    g.append(f"[1:v]fps=30,trim=end={S1_END - S1_PHONE_LAG},setpts=PTS-STARTPTS,split={len(ph_blur) + 1}[ph0]" + "".join(f"[qb{i}]" for i in range(len(ph_blur))))
    last = "[ph0]"
    for i, (x, y, w, h, a, b) in enumerate(ph_blur):
        g.append(f"[qb{i}]crop={w}:{h}:{x}:{y},gblur=sigma=14:steps=3[qbb{i}];{last}[qbb{i}]overlay={x}:{y}:enable='between(t,{a},{b})'[ph{i + 1}]")
        last = f"[ph{i + 1}]"
    g.append(f"{last}tpad=start_duration={lead}:start_mode=clone,scale={PH_W}:{PH_H}:flags=lanczos,format=rgba[pha];[pha][mph]alphamerge=shortest=1[phw]")
    g.append(f"[2:v]{HOLD}[b0];[b0][pcw]overlay={PC_X}:{PC_Y}:shortest=1[b1];[b1][phw]overlay={PH_X}:{PH_Y}:eof_action=repeat[b2]")
    # The timer under the PC, counting the real seconds until the file is there.
    g.append(f"[b2]drawtext=fontfile={BOLD}:textfile={timer}:fontsize=104:fontcolor={ACCENT}:x={PC_X}+({PC_W}-tw)/2:y=880:alpha='{e(ease(t0 - 0.6, t0))}'[b3]")
    g.append(pieces("[b3]", S1_SPANS).replace("[cut]", "[v]"))
    ff("-i", C / "shot1-PC.mp4", "-i", C / "shot1-Phone.mp4", "-i", bg, "-i", mpc, "-i", mph,
       "-/filter_complex", script("s1-compose", ";".join(g)), "-map", "[v]",
       "-t", f"{sum((b - a) / s for a, b, s in S1_SPANS):.3f}", *ENC, W / "s1-a.mp4")


# Shot 2: your install clip (1280x720): the website, the installer, the app
# finding your phone. The SmartScreen warning and the download wait are cut.
S2_SPANS = [(6.0, 16.5, 3), (53.0, 81.5, 7), (82.5, 88.2, 2.2), (88.2, 92.5, 1.2)]
S2_W, S2_H, S2_X, S2_Y = 1600, 900, 160, 160


def compose_shot2():
    bg = shadowed_bg("shot2", [(S2_X, S2_Y, S2_W, S2_H, 16)])
    m = mask(f"{S2_W}x{S2_H}r16", S2_W, S2_H, 16)
    g = [f"[0:v]fps=30,scale={S2_W}:{S2_H}:flags=lanczos,format=rgba[a]", f"[2:v]format=gray,{HOLD}[m]", "[a][m]alphamerge=shortest=1[w]",
         f"[1:v]{HOLD}[b];[b][w]overlay={S2_X}:{S2_Y}:shortest=1[c]", pieces("[c]", S2_SPANS).replace("[cut]", "[v]")]
    ff("-i", C / "shot2-PC.mp4", "-i", bg, "-i", m, "-/filter_complex", script("s2-compose", ";".join(g)), "-map", "[v]",
       "-t", f"{sum((b - a) / s for a, b, s in S2_SPANS):.3f}", *ENC, W / "s2-a.mp4")


# ---------------------------------------------------------------- fit and animate

def fit(name, T):
    """Speeds the composed shot up (or slows it by up to 1.8x, then holds the
    last frame) to last T seconds."""
    d = dur(W / f"{name}-a.mp4")
    f = min(T / d, 1.8)
    ff("-i", W / f"{name}-a.mp4", "-vf", f"setpts=PTS*{f:.4f},tpad=stop_mode=clone:stop_duration={T},trim=duration={T},setpts=PTS-STARTPTS",
       "-an", *ENC, W / f"{name}-b.mp4")
    print(f"  {name}: {d:.1f} s of action -> {T} s (x{1 / f:.2f})")


def camera(keys):
    """zoompan following keyframes [(t, zoom, cx, cy)] in 1920x1080 coordinates.
    The frame is doubled first so slow moves don't jitter by whole pixels."""
    T = "(in/30)"
    z = keyed(keys, 1, T)
    cx = keyed(keys, 2, T)
    cy = keyed(keys, 3, T)
    x = f"clip(2*({cx})-iw/zoom/2,0,iw-iw/zoom)"
    y = f"clip(2*({cy})-ih/zoom/2,0,ih-ih/zoom)"
    return f"scale=3840:2160:flags=bicubic,zoompan=z='{e(z)}':x='{e(x)}':y='{e(y)}':d=1:s=1920x1080:fps=30"


_tf_count = [0]


def tf(text):
    """A text file for drawtext (no escaping to get wrong)."""
    _tf_count[0] += 1
    return textfile(f"t{_tf_count[0]:03d}", text)


def text_w(text, font, size):
    """How wide `text` comes out in `font` at `size`, in pixels."""
    from PIL import ImageFont
    return ImageFont.truetype(font, size).getlength(text)


def words_in(text, font, size, color, cx, y, at, end=None, stagger=0.07, rise=26, shadow=False):
    """`text` centred on cx, its words rising and fading in one after another
    from time `at`; all fading out together just before `end`."""
    words = text.split(" ")
    x0 = cx - text_w(text, font, size) / 2
    out = []
    for i, w in enumerate(words):
        x = x0 + (text_w(" ".join(words[:i]) + " ", font, size) if i else 0)
        a = at + stagger * i
        alpha = ease(a, a + 0.35) + (f"*(1-{ease(end - 0.35, end)})" if end else "")
        yy = f"{y}+{rise}*(1-{ease(a, a + 0.45)})"
        sh = ":shadowcolor=black@0.45:shadowy=3" if shadow else ""
        out.append(f"drawtext=fontfile={font}:textfile={tf(w)}:fontsize={size}:fontcolor={color}{sh}:y_align=font:"
                   f"x={x:.1f}:y='{e(yy)}':alpha='{e(alpha)}'")
    return out


def caption_filters(caps, T):
    """Captions [(text, start, end)] that build up word by word and fade out."""
    out = []
    for text, a, b in caps:
        out += words_in(text, SEMI, 54, "white", 960, 58, a, min(b, T), shadow=True)
    return out


def pop(text, font, size, color, x, y, at, name):
    """A line that rises a little and fades in at time `at`."""
    return (f"drawtext=fontfile={font}:textfile={textfile(name, text)}:fontsize={size}:fontcolor={color}:x={x}:"
            f"y='{e(f'{y}+36*(1-{ease(at, at + 0.5)})')}':alpha='{e(ease(at, at + 0.4))}'")


def typewriter(text, font, size, color, y, at, dt=0.055, caret_for=1.4):
    """`text` typed out one character at a time from `at`, centred, with a
    blinking caret that goes away after a moment."""
    x0 = (1920 - text_w(text, font, size)) / 2
    n = len(text)
    out = []
    for k in range(1, n + 1):
        a, b = at + (k - 1) * dt, at + k * dt
        when = f"gte(t,{a:.3f})" if k == n else f"between(t,{a:.3f},{b:.3f})"
        out.append(f"drawtext=fontfile={font}:textfile={tf(text[:k])}:fontsize={size}:fontcolor={color}:y_align=font:"
                   f"x={x0:.1f}:y={y}:enable='{when}'")
        cx = x0 + text_w(text[:k], font, size) + 4
        stop = at + n * dt + caret_for if k == n else b
        blink = "lt(mod(t*2.4,1),0.55)" if k == n else "1"
        out.append(f"drawbox=x={cx:.0f}:y={y + 6}:w=4:h={int(size * 1.05)}:color={color}:t=fill:"
                   f"enable='{e(f'between(t,{a:.3f},{stop:.3f})*{blink}')}'")
    return out


def callout_png(text):
    """A dark pill with an accent dot and `text`, for a label in the corner."""
    from PIL import Image, ImageDraw, ImageFont
    out = W / f"callout-{abs(hash(text)) % 10**8}.png"
    font = ImageFont.truetype(SEMI, 40)
    h, pad_l, pad_r = 84, 62, 36
    w = int(pad_l + font.getlength(text) + pad_r)
    scale = 3  # drawn larger, then shrunk, for smooth edges
    im = Image.new("RGBA", (w * scale, h * scale), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)
    d.rounded_rectangle([0, 0, w * scale - 1, h * scale - 1], radius=h * scale // 2, fill=(12, 22, 27, 230),
                        outline=(38, 181, 196, 150), width=2 * scale)
    r = 9 * scale
    cy = h * scale // 2
    d.ellipse([30 * scale - r, cy - r, 30 * scale + r, cy + r], fill=(38, 181, 196, 255))
    im = im.resize((w, h), Image.LANCZOS)
    d = ImageDraw.Draw(im)
    d.text((pad_l, h / 2), text, font=font, fill=(255, 255, 255, 255), anchor="lm")
    im.save(out)
    return out


CALLOUT_X, CALLOUT_Y = 110, 950


def top_shade():
    """Black fading to clear over the top 260 px, so captions read over anything."""
    out = W / "shade.png"
    if not out.exists():
        ff("-f", "lavfi", "-i", "color=black:s=1920x260,format=rgba", "-/vf",
           script("shade", f"geq=r=0:g=0:b=0:a={e('170*pow(1-Y/H,1.6)')}"), "-frames:v", "1", out)
    return out


def animate(name, T, keys, caps, extra=(), callouts=()):
    """Camera, captions, labels in the corner (slide in from the left, fade out)."""
    inputs = ["-i", W / f"{name}-b.mp4", "-i", top_shade()]
    g = [f"[0:v]{camera(keys)}[c0]", f"[1:v]format=rgba,{HOLD}[s]", "[c0][s]overlay=0:0:shortest=1[c1]"]
    last = "[c1]"
    for k, (text, a, b) in enumerate(callouts):
        inputs += ["-i", callout_png(text)]
        g.append(f"[{k + 2}:v]format=rgba,{HOLD},fade=t=in:st={a}:d=0.3:alpha=1,fade=t=out:st={b - 0.3}:d=0.3:alpha=1[l{k}]")
        x = f"{CALLOUT_X}-60*(1-{ease(a, a + 0.5)})"
        g.append(f"{last}[l{k}]overlay=x='{e(x)}':y={CALLOUT_Y}:shortest=1:enable='between(t,{a},{b})'[c{k + 2}]")
        last = f"[c{k + 2}]"
    g.append(last + ",".join([*caption_filters(caps, T), *extra, "format=yuv420p"]) + "[v]")
    ff(*inputs, "-/filter_complex", script(f"{name}-animate", ";".join(g)), "-map", "[v]", *ENC, W / f"{name}.mp4")


def card_platforms(T):
    """Windows · Mac · Linux · Android, popping in one by one."""
    words = ["Windows", "Mac", "Linux", "Android"]
    cols = [420, 800, 1120, 1500]
    f = [f"{HOLD},trim=duration={T}", camera([(0, 1.0, 960, 540), (T, 1.06, 1000, 520)])]
    for k, (w, cx) in enumerate(zip(words, cols)):
        f.append(pop(w, BOLD, 92, "white", f"{cx}-tw/2", 410, 0.35 + 0.28 * k, f"card-w{k}"))
    f += words_in("Every app talks to every other one", REG, 44, SOFT, 960, 560, 1.6, stagger=0.09)
    # A thin accent line that grows out from the middle under the words.
    grow = ease(2.2, 2.8)
    f.append(f"drawbox=x='{e(f'960-200*{grow}')}':y=650:w=400:h=4:color={ACCENT}:t=fill:enable='gte(t,2.2)'")
    f.append("format=yuv420p")
    ff("-i", W / "bg.png", "-/vf", script("c7-animate", ",".join(f)), *ENC, W / "c7.mp4")


def card_end(T):
    """The icon, the name, what it is, and where to get it typed out."""
    g = [f"[0:v]{HOLD},trim=duration={T},{camera([(0, 1.04, 960, 540), (T, 1.0, 960, 540)])}[b]",
         f"[1:v]scale=200:200:flags=lanczos,format=rgba,{HOLD},trim=duration={T},fade=t=in:st=0.2:d=0.5:alpha=1[i]",
         f"[b][i]overlay=(W-w)/2:'{e(f'230+40*(1-{ease(0.2, 0.75)})')}'[c]",
         "[c]" + ",".join([
             pop("WireFerry", BOLD, 100, "white", "(w-tw)/2", 470, 0.6, "end1"),
             *words_in("Free and open source", REG, 46, SOFT, 960, 610, 1.0, stagger=0.1),
             *typewriter("wireferry.drhost.in", SEMI, 54, ACCENT, 700, 1.7),
             "format=yuv420p"]) + "[v]"]
    ff("-i", W / "bg.png", "-i", "../website/icon-180.png", "-/filter_complex", script("s8-animate", ";".join(g)), "-map", "[v]", *ENC, W / "s8.mp4")


# ---------------------------------------------------------------- the parts

def drift(T, z0=1.0, z1=1.05, cx=960, cy=600):
    return [(0, z0, cx, cy), (T, z1, cx, cy)]


# Each part: length, narration, captions, camera. Camera keyframes are
# (time, zoom, centre x, centre y) in the part's own time.
PARTS = [
    dict(id="s1", T=11.5, voice="01", compose=compose_shot1,
         caps=[("1 GB from my PC to my phone", 0.2, 11.5)],
         keys=[(0, 1.0, 960, 540), (2.4, 1.0, 960, 540), (3.6, 1.07, 990, 575), (8.4, 1.07, 990, 575), (9.3, 1.0, 960, 540), (11.5, 1.02, 960, 540)],
         extra=lambda: [pop("1017 MB in 27 seconds, over Wi-Fi", SEMI, 46, "white", f"{PC_X}+({PC_W}-tw)/2", 1005, 9.0, "s1-done")]),
    dict(id="s2", T=13, voice="02", compose=compose_shot2,
         caps=[("Download, install, done", 0.2, 7.0), ("No account · No internet · No cloud", 7.4, 13)],
         callouts=[("Setup takes a few clicks", 3.6, 6.9), ("Your phone shows up by itself", 9.9, 12.8)],
         keys=[(0, 1.0, 960, 610), (0.8, 1.0, 960, 610), (1.8, 1.35, 640, 700), (3.2, 1.35, 640, 700), (4.1, 1.0, 960, 610),
               (7.0, 1.02, 960, 610), (8.0, 1.3, 920, 570), (13, 1.34, 900, 560)]),
    dict(id="s3", T=11, voice="03", clips=("shot3-Office.mkv", "shot3-Laptop.mkv"),
         caps=[("A chat for every device", 0.2, 11)],
         callouts=[("Messages", 1.6, 4.6), ("Files", 5.9, 8.6), ("Whole folders", 8.9, 10.8)],
         keys=[(0, 1.0, 960, 560), (1.2, 1.0, 960, 560), (2.4, 1.14, 960, 500), (9.0, 1.17, 960, 510), (10.4, 1.02, 960, 560), (11, 1.02, 960, 560)]),
    dict(id="s4", T=8.5, voice="04", clips=("shot4-Office.mkv", "shot4-Laptop.mkv"),
         caps=[("Thousands of files, no pauses", 0.2, 8.5)],
         callouts=[("2,500 files", 1.6, 5.0), ("Done in seconds", 5.3, 8.2)],
         keys=[(0, 1.0, 960, 560), (1.0, 1.0, 960, 560), (2.2, 1.4, 1000, 500), (6.8, 1.4, 1000, 500), (8.0, 1.05, 960, 560), (8.5, 1.05, 960, 560)]),
    dict(id="s5", T=8.5, voice="05", clips=("shot5-Office.mkv",),
         caps=[("Picks up where it stopped", 0.2, 8.5)],
         callouts=[("Connection lost", 2.3, 4.7), ("Picked up, not restarted", 5.0, 8.2)],
         keys=[(0, 1.0, 960, 560), (0.8, 1.0, 960, 560), (2.0, 1.8, 1100, 420), (7.2, 1.8, 1100, 420), (8.3, 1.08, 960, 560), (8.5, 1.08, 960, 560)]),
    # Office hides itself (Settings), drops off Laptop's list, asks Laptop to
    # be a contact and is back as one.
    dict(id="s6", T=11, voice="06", clips=("shot6-Office.mkv", "shot6-Laptop.mkv"),
         spans=[(2.5, 10.8, 1.6), (15.0, 18.0, 1.0), (30.0, 32.0, 1.5), (37.6, 42.0, 1.0)],
         caps=[("Encrypted · No servers in between", 0.2, 4.6), ("Hidden from everyone but your contacts", 4.9, 11)],
         callouts=[("Only contacts", 1.8, 4.6), ("Gone from other PCs", 5.1, 7.0), ("Contacts still see it", 8.3, 10.8)],
         keys=[(0, 1.0, 960, 560), (0.6, 1.0, 960, 560), (1.4, 1.55, 560, 600), (4.4, 1.55, 560, 600),
               (5.2, 1.7, 1200, 460), (7.4, 1.7, 1200, 460), (8.3, 1.0, 960, 560), (11, 1.03, 960, 560)]),
    dict(id="c7", T=5.5, voice="07", card=card_platforms),
    dict(id="s7", T=7.5, voice=None, clips=("shot7-Office.mkv", "shot7-Laptop.mkv"),
         caps=[("Co-work: one folder, two PCs", 0.2, 7.5)],
         callouts=[("Accept on the other PC", 2.6, 4.8), ("Up to date on both", 5.4, 7.4)],
         keys=[(0, 1.0, 960, 560), (2.2, 1.0, 960, 560), (3.0, 1.45, 1400, 620), (4.6, 1.45, 1400, 620), (5.6, 1.5, 940, 330), (7.5, 1.55, 940, 320)]),
    dict(id="s8", T=8, voice="08", card=card_end),
]


def join_video(parts):
    """Joins the parts with transitions into work/edit/video.mp4 (no sound)."""
    inputs, g = [], []
    for p in parts:
        inputs += ["-i", W / f"{p['id']}.mp4"]
    starts, t = [], 0.0
    for k, p in enumerate(parts):
        starts.append(t)
        t += p["T"] - XFADE
    total = t + XFADE
    last = "[0:v]"
    for k in range(1, len(parts)):
        kind = "fade" if parts[k].get("card") or parts[k - 1].get("card") else "smoothleft"
        g.append(f"{last}[{k}:v]xfade=transition={kind}:duration={XFADE}:offset={starts[k]:.3f}[x{k}]")
        last = f"[x{k}]"
    g.append(f"{last}format=yuv420p[v]")
    ff(*inputs, "-/filter_complex", script("join", ";".join(g)), "-map", "[v]",
       "-c:v", "libx264", "-crf", "17", "-preset", "slow", "-pix_fmt", "yuv420p", "-movflags", "+faststart", W / "video.mp4")
    return starts, total


def voice_slots(parts, starts, total):
    """For each narrated part: (line number, when the line starts, seconds it may take)."""
    voiced = [(k, p["voice"]) for k, p in enumerate(parts) if p.get("voice")]
    slots = []
    for i, (k, v) in enumerate(voiced):
        at = starts[k] + XFADE + 0.15
        end = starts[voiced[i + 1][0]] + XFADE if i + 1 < len(voiced) else total - 0.4
        slots.append((v, at, end - at - 0.1))
    return slots


KOKORO = Path("G:/ClaudeWorkspace/tools/kokoro-tts")


def say(args):
    subprocess.run([str(KOKORO / "venv/Scripts/python.exe"), "say.py", *map(str, args)], cwd=KOKORO, check=True,
                   stdout=subprocess.DEVNULL)


def make_voice(voice, slots):
    """voice/<voice>/01.wav..., each line sped up just enough to fit its part."""
    d = (HERE / "voice" / voice)
    d.mkdir(parents=True, exist_ok=True)
    lines = [l for l in (HERE / "voice/lines.txt").read_text(encoding="utf-8").splitlines() if l.strip()]
    if any(not (d / f"{v}.wav").exists() for v, _, _ in slots):
        say(["-f", HERE / "voice/lines.txt", "-o", d, "-v", voice])
    for v, _, room in slots:
        f = d / f"{v}.wav"
        if dur(f) > room:
            speed = min(dur(f) / room * 1.03, 1.3)
            say([lines[int(v) - 1], "-o", f, "-v", voice, "-s", f"{speed:.3f}"])
            print(f"  {voice} line {v}: sped up x{speed:.2f} to fit ({dur(f):.1f} s of {room:.1f})")


def mix_voice(voice, slots, total):
    """The narration in `voice` over video.mp4, at YouTube's loudness."""
    d = HERE / "voice" / voice
    inputs, g = [], []
    for j, (v, at, _) in enumerate(slots):
        inputs += ["-i", d / f"{v}.wav"]
        g.append(f"[{j}:a]aresample=48000,adelay={int(at * 1000)}:all=1[a{j}]")
    g.append("".join(f"[a{j}]" for j in range(len(slots))) + f"amix=inputs={len(slots)}:normalize=0,"
             f"pan=stereo|c0=c0|c1=c0,apad,atrim=0:{total:.3f}[a]")
    mix = W / f"mix-{voice}.wav"
    ff(*inputs, "-/filter_complex", script(f"mix-{voice}", ";".join(g)), "-map", "[a]", mix)
    level = integrated(mix)
    out = W / f"wireferry-{voice}.mp4"
    ff("-i", W / "video.mp4", "-i", mix, "-map", "0:v", "-map", "1:a", "-c:v", "copy",
       "-af", f"volume={-14 - level:.2f}dB,alimiter=limit=0.89", "-c:a", "aac", "-b:a", "192k",
       "-movflags", "+faststart", "-shortest", out)
    print(f"  {out.name}: loudness {integrated(out):.1f} LUFS")


def integrated(p):
    """The integrated loudness of a file's sound, in LUFS."""
    r = subprocess.run([FF, "-hide_banner", "-nostats", "-i", str(p), "-af", "ebur128", "-f", "null", "-"],
                       capture_output=True, text=True)
    return float(r.stderr.rsplit("I:", 1)[1].split("LUFS")[0])


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--skip-compose", action="store_true")
    ap.add_argument("--only", help="comma-separated part ids to rebuild before joining")
    ap.add_argument("--voices", default="af_heart", help="comma-separated Kokoro voices; one video each")
    ap.add_argument("--sound-only", action="store_true", help="reuse video.mp4, only redo the narration")
    args = ap.parse_args()
    only = set(args.only.split(",")) if args.only else None
    W.mkdir(parents=True, exist_ok=True)
    if not args.sound_only:
        for p in PARTS:
            if only and p["id"] not in only:
                continue
            print(f"{p['id']}...")
            if p.get("card"):
                p["card"](p["T"])
                continue
            if not args.skip_compose or not (W / f"{p['id']}-a.mp4").exists():
                if p.get("compose"):
                    p["compose"]()
                else:
                    compose_demo(p["id"], p["clips"], p.get("spans"))
            fit(p["id"], p["T"])
            extra = p["extra"]() if p.get("extra") else []
            animate(p["id"], p["T"], p["keys"], p["caps"], extra, p.get("callouts", ()))
        starts, total = join_video(PARTS)
    else:
        starts, total = [], 0.0
        for p in PARTS:
            starts.append(total)
            total += p["T"] - XFADE
        total += XFADE
    slots = voice_slots(PARTS, starts, total)
    for voice in args.voices.split(","):
        make_voice(voice, slots)
        mix_voice(voice, slots, total)
    print(f"Done ({total:.1f} s)")
    for p, s in zip(PARTS, starts):
        print(f"  {int(s // 60)}:{s % 60:04.1f}  {p['id']}")


if __name__ == "__main__":
    main()
