#!/usr/bin/env python3
"""Draw the README charts from results of bench/bench.py.

    python3 charts/charts.py VERSION RUN [RUN]

VERSION is the measured release. Each RUN is a folder in bench/results, one per machine.
Writes speed.svg, tradeoff.svg, engines.svg and silesia.svg beside this script.
"""
import collections
import json
import math
import re
import statistics
import sys
from html import escape
from pathlib import Path

ENGINES = {"ferroflate": "ferroflate", "sirocco": "sirocco", "zlib-rs": "zlib-rs", "miniz": "miniz_oxide"}
UNPACK, PACK = ["unpack", "unzip", "idat"], ["package", "zip", "png"]
LEVELS = [1, 6, 9]
# Every engine in the benchmark: Rust first, then C.
ALL = ENGINES | {e: e for e in ["deflate-turbo", "zune-inflate", "zenflate", "zflate", "giong-flate", "fdeflate"]}
ALL |= {"zlib-ng": "zlib-ng (C)", "libdeflate": "libdeflate (C)"}

# The highlight belongs to the measured bar, never to an extension of it.
OIL = """<defs>
<linearGradient id="oil" x2="0" y2="1">
<stop stop-color="#050505"/><stop offset=".13" stop-color="#555"/>
<stop offset=".22" stop-color="#161616"/><stop offset=".53" stop-color="#030303"/>
<stop offset=".86" stop-color="#222"/><stop offset="1" stop-color="#080808"/>
</linearGradient>
<radialGradient id="bead" cx="29%" cy="21%" r="82%">
<stop stop-color="white"/><stop offset=".12" stop-color="#bbb"/>
<stop offset=".25" stop-color="#292929"/><stop offset=".59" stop-color="#010101"/>
<stop offset=".88" stop-color="#232323"/><stop offset="1" stop-color="#050505"/>
</radialGradient>
</defs>"""
STYLE = """
text { font: 13px -apple-system, BlinkMacSystemFont, "Segoe UI", Helvetica, Arial, sans-serif; fill: #222; font-variant-numeric: tabular-nums }
.title { font-size: 20px; font-weight: 700; letter-spacing: -0.4px; fill: #080808 }
.head { font-weight: 650 }
.small { font-size: 12px }
.soft { fill: #515151 }
.card { fill: #fff }
.grid { stroke: #e6e6e6 }
.axis { stroke: #888 }
.bar.ferroflate { fill: url(#oil) }
.sirocco { fill: #737373 }
.zlib-rs { fill: #aaa }
.miniz { fill: #ccc }
text.ferroflate { fill: #000; font-weight: 700 }
"""


def load(run, wanted="apps"):
    """The machine, the rounds, and {(engine, scenario, level): {file: (ns, raw, made)}}."""
    times, sizes = collections.defaultdict(list), {}
    for line in (run / "samples.tsv").read_text().splitlines():
        if line.startswith("#"):
            continue
        _, suite, engine, scenario, level, file, raw, made, _, _, ns = line.split("\t")
        if suite == wanted:
            key = engine, scenario, int(level), file
            times[key].append(int(ns))
            sizes[key] = int(raw), int(made)
    cases = collections.defaultdict(dict)
    for (*case, file), ns in times.items():
        cases[tuple(case)][file] = statistics.median(ns), *sizes[*case, file]
    cpu = json.loads((run / "environment.json").read_text())["cpu"]
    return re.sub(r" \d+-Core Processor$", "", cpu), max(map(len, times.values())), cases


def files(cases, engine, level):
    """Every file of the three tasks, for decompression if level is 0."""
    return {(s, f): v for s in (PACK if level else UNPACK) for f, v in cases[engine, s, level].items()}


def speedup(cases, engine, level):
    """How many times as fast as miniz_oxide, as a geometric mean over the files."""
    ours, base = files(cases, engine, level), files(cases, "miniz", level)
    assert ours.keys() == base.keys()
    return statistics.geometric_mean(base[f][0] / ours[f][0] for f in ours)


def text(x, y, content, kind="", anchor="start"):
    return f'<text x="{x:.1f}" y="{y:.1f}" class="{kind}" text-anchor="{anchor}">{escape(content)}</text>'


def line(x1, y1, x2, y2, kind):
    return f'<line x1="{x1:.1f}" y1="{y1:.1f}" x2="{x2:.1f}" y2="{y2:.1f}" class="{kind}"/>'


def bar(x, y, width, height, kind):
    ours = kind == "ferroflate"
    radius = height / 2 if ours else 2
    rect = f'<rect x="{x}" y="{y}" width="{width:.1f}" height="{height}" rx="{radius}" class="bar {kind}"/>'
    if not ours or width < 42:
        return rect
    # Five tips sit inside the right endpoint, leaving the value label clear.
    tips = []
    for i, rise in enumerate((2, 4, 6, 3, 2)):
        cx = x + width - 10 - i * 6
        tips.append(f'<path transform="translate({cx:.1f} {y})" d="M-3 1 Q-1 0 0 -{rise} Q1 0 3 1Z" fill="#080808"/>')
    return rect + "".join(tips)


def write(name, height, title, desc, body, extra_style="", header=72):
    path = Path(__file__).with_name(f"{name}.svg")
    size = f'viewBox="0 0 840 {height}" width="840" height="{height}"'
    path.write_text("\n".join([
        f'<svg xmlns="http://www.w3.org/2000/svg" {size} role="img" aria-labelledby="{name}-title {name}-desc">',
        f'<title id="{name}-title">{escape(title)}</title>', f'<desc id="{name}-desc">{escape(desc)}</desc>',
        OIL, f"<style>{STYLE}{extra_style}</style>",
        f'<rect x="0.5" y="0.5" width="839" height="{height - 1}" class="card"/>',
        line(1, header, 839, header, "grid"),
        *body, "</svg>", ""]))
    print(path)


def speed(runs, note):
    left, gap, width, top = [136, 492], 20, 280, 108
    scale = width / 5
    title = "Speed compared with miniz_oxide"
    body = [text(24, 36, title, "title"),
            text(24, 58, "How many times as fast as flate2's default engine. Longer bars are faster.", "soft")]
    desc = []
    for x, (cpu, _, cases) in zip(left, runs):
        body.append(text(x, 88, cpu, "head"))
        y = top
        for level in [0] + LEVELS:
            task = f"Compress, level {level}" if level else "Decompress"
            if x == left[0]:
                body.append(text(24, y + 12, task, "head"))
            y += 22
            body.append(line(x + scale, y - 3, x + scale, y + 4 * gap - 3, "axis"))
            found = []
            for engine, name in ENGINES.items():
                times = speedup(cases, engine, level)
                found.append(f"{name} {times:.2f}x")
                if x == left[0]:
                    body.append(text(24, y + 11, name, "ferroflate" if engine == "ferroflate" else ""))
                body.append(bar(x, y, times * scale, 14, engine))
                body.append(text(x + times * scale + 6, y + 11, f"{times:.2f}x", "ferroflate" if engine == "ferroflate" else "soft"))
                y += gap
            desc.append(f"{cpu}, {task}: {', '.join(found)}.")
            y += 14
    body.append(text(24, y + 12, note, "soft small"))
    write("speed", y + 30, title, " ".join(desc), body)


# Use distinct silhouettes and open markers instead of relying on hue.
MARKS = {
    "ferroflate": "circle", "sirocco": "open-circle",
    "zlib-rs": "square", "miniz": "diamond",
    "zlib-ng": "cross", "deflate-turbo": "open-diamond",
    "zune-inflate": "down", "zenflate": "triangle",
    "zflate": "open-square", "giong-flate": "times",
    "fdeflate": "open-triangle", "libdeflate": "open-down",
}
SHAPES = {
    "circle": '<circle r="4.5"/>',
    "square": '<rect x="-4" y="-4" width="8" height="8"/>',
    "diamond": '<path d="M0 -6 L6 0 0 6 -6 0Z"/>',
    "triangle": '<path d="M0 -6 L5 4 -5 4Z"/>',
    "down": '<path d="M0 6 L5 -4 -5 -4Z"/>',
    "times": '<path d="M-4 -4 L4 4 M-4 4 L4 -4" style="stroke:#666;stroke-width:2.5"/>',
    "cross": '<path d="M-5 -1.5 H-1.5 V-5 H1.5 V-1.5 H5 V1.5 H1.5 V5 H-1.5 V1.5 H-5Z"/>',
}
PLOT_STYLE = """
.dot { fill: #666; stroke: #fff; stroke-width: 0.8 }
.dot.open { fill: #fff; stroke: #555; stroke-width: 1.6 }
.dot.ferroflate { fill: url(#bead); stroke: #141414; stroke-width: .6 }
.path { stroke: #aaa; stroke-width: 1.5; fill: none }
.path.ferroflate { stroke: #111; stroke-width: 2 }
.ring, .front { fill: none; stroke: #111; stroke-width: 1.6 }
.front { stroke-dasharray: 4 4; stroke-width: 1.2 }
.label { paint-order: stroke; stroke: #fff; stroke-width: 4; stroke-linejoin: round }
"""

def mark(x, y, engine, on_front=False, hint=""):
    kind, _, shape = MARKS[engine].rpartition("-")
    classes = "dot ferroflate" if engine == "ferroflate" else "dot open" if kind else "dot"
    ring = '<circle r="7.5" class="ring"/>' if on_front else ""
    title = f"<title>{escape(hint)}</title>" if hint else ""
    return (f'<g transform="translate({x:.2f} {y:.2f})" class="{classes}">'
            f'{title}{ring}{SHAPES[shape]}</g>')

def compression(cases, names, silesia):
    """Compare identical input bytes. Keep the output byte counts exact for dominance."""
    points = {}
    inputs = None
    for engine in names:
        for level in ([1] if engine == "fdeflate" else LEVELS):
            done = cases[engine, "encode", level] if silesia else files(cases, engine, level)
            raw = {f: size for f, (_, size, _) in done.items()}
            if inputs is None:
                inputs = raw
            if not raw or raw != inputs:
                raise ValueError(f"unmatched inputs for {engine} level {level}")
            speed = statistics.geometric_mean(size * 1000 / ns for ns, size, _ in done.values())
            points[engine, level] = speed, sum(made for _, _, made in done.values())
    return points, sum(inputs.values())

def frontier(points):
    """Keep exact ties. A point must be strictly better on at least one axis to dominate."""
    return {key for key, (speed, size) in points.items()
            if not any(v >= speed and n <= size and (v > speed or n < size) for v, n in points.values())}

def tradeoff(runs, version, silesia=False):
    names = ALL if silesia else ENGINES | {"zlib-ng": ALL["zlib-ng"]}
    panels = [compression(cases, names, silesia) for _, _, cases in runs]
    title = "Compression: " + ("12 engines on Silesia" if silesia else "5 engines on 84 real files")
    body = [text(24, 36, title, "title"),
            text(24, 60, "Right is faster. Up is smaller. Rings mark the Pareto frontier across the tested settings.", "soft")]
    desc = []
    # Two magnifications keep the closely spaced high levels legible. All rows share the speed axis.
    ticks = [25, 50, 100, 200, 500, 1000, 2000] if silesia else [40, 60, 100, 200, 400, 600, 1000]
    bands = []
    for levels, top, height in [((9, 6), 140, 168), ((1,), 356, 128)]:
        values = [100 * (1 - size / total) for points, total in panels
                  for (engine, level), (_, size) in points.items() if level in levels and engine != "fdeflate"]
        step = next(s for s in (0.1, 0.2, 0.5, 1, 2, 5, 10, 20) if max(values) - min(values) <= 5 * s)
        bottom = (math.floor(min(values) / step) - 0.5) * step
        ceiling = (math.ceil(max(values) / step) + 0.5) * step
        bands.append((levels, top, height, bottom, ceiling, step))
    rates = [speed for points, _ in panels for speed, _ in points.values()]
    lo = math.log(min(min(rates), ticks[0]) / 1.14)
    hi = math.log(max(max(rates), ticks[-1]) * 1.14)
    width = 332 if len(runs) == 2 else 744
    base = 540 if silesia else 484
    for x, (cpu, rounds, _), (points, total) in zip([68, 480], runs, panels):
        def across(speed):
            return x + width * (math.log(speed) - lo) / (hi - lo)

        body += [text(x, 96, cpu, "head"), text(x + width, 96, f"{rounds} rounds", "soft small", "end")]
        best = frontier(points)
        saved = {key: 100 * (1 - size / total) for key, (_, size) in points.items()}
        positions = {}
        for levels, top, height, bottom, ceiling, step in bands:
            label = "Level 1" if levels == (1,) else "Levels 9 and 6"
            body.append(text(x, top - 12, f"{label}  ·  space saved", "soft small"))
            for j in range(math.ceil(bottom / step), math.floor(ceiling / step) + 1):
                part = j * step
                y = top + height * (ceiling - part) / (ceiling - bottom)
                body += [line(x, y, x + width, y, "grid"), text(x - 8, y + 4, f"{part:g}%", "soft small", "end")]
            for tick in ticks:
                a = across(tick)
                body.append(line(a, top, a, top + height, "grid"))
            for key, part in saved.items():
                engine, level = key
                if level in levels and engine != "fdeflate":
                    positions[key] = across(points[key][0]), top + height * (ceiling - part) / (ceiling - bottom)
            if 9 in levels:
                for engine in names:
                    if engine != "fdeflate":
                        a, b = positions[engine, 9]
                        c, d = positions[engine, 6]
                        kind = "path ferroflate" if engine == "ferroflate" else "path"
                        body.append(f'<path d="M{a:.2f} {b:.2f} L{c:.2f} {d:.2f}" class="{kind}"/>')
            row = sorted(positions[k] for k in best if k[1] in levels and k[0] != "fdeflate")
            for (a, b), (c, d) in zip(row, row[1:]):
                body.append(f'<path d="M{a:.2f} {b:.2f} V{d:.2f} H{c:.2f}" class="front"/>')
        if silesia:
            # fdeflate expands this corpus. Show its exact position on a separate, labeled row.
            key = "fdeflate", 1
            positions[key] = across(points[key][0]), 520
            body += [line(x, 520, x + width, 520, "grid"),
                     text(x - 8, 524, f"{saved[key]:.1f}%", "soft small", "end")]
        for key in sorted(points, key=lambda k: k in best):
            engine, level = key
            a, b = positions[key]
            name = names[engine] + (f" {level}" if engine != "fdeflate" else " (single setting)")
            hint = f"{name}: {points[key][0]:.1f} MB/s, {saved[key]:.3f}% saved"
            if key in best:
                hint += " (Pareto frontier)"
            desc.append(f"{cpu}, {hint}.")
            body.append(mark(a, b, engine, key in best, hint))
            if key in best:
                left = engine == "fdeflate" or a + 84 > x + width
                dy = 4
                if level == 1 and engine != "fdeflate":
                    dy = 16 if silesia and engine == "ferroflate" else -8
                body.append(text(a + (-12 if left else 12), b + dy, name,
                                 "label small " + ("ferroflate" if engine == "ferroflate" else "head"),
                                 "end" if left else "start"))
        body.append(line(x, base, x + width, base, "axis"))
        for tick in ticks:
            body.append(text(across(tick), base + 20, str(tick), "soft small", "middle"))
        body.append(text(x + width / 2, base + 44, "Input MB/s (log scale)", "soft small", "middle"))
    body.append(line(24, base + 64, 816, base + 64, "grid"))
    cols = 6 if silesia else 5
    for i, (engine, name) in enumerate(names.items()):
        a, b = 32 + i % cols * (792 / cols), base + 88 + 24 * (i // cols)
        body += [mark(a, b, engine), text(a + 12, b + 4, name, "ferroflate" if engine == "ferroflate" else "small")]
    note = f"ferroflate {version}, 1 thread. Lines pair levels 9 and 6. Each row has its own vertical scale."
    body.append(text(24, b + 32, note, "soft small"))
    write("silesia" if silesia else "tradeoff", b + 52, title, " ".join(desc), body, PLOT_STYLE)


def engines(folders, version):
    runs = [load(run, "engines") for run in folders]
    rust = {json.loads((run / "environment.json").read_text())["rustc"].split()[1] for run in folders}
    left, gap, width, top = [136, 492], 18, 220, 146
    tasks = [("Decompress", "decode", 0, "")] + [(f"Compress, level {l}", "encode", l, "") for l in LEVELS]
    tasks.append(("Decompress 4 KiB pieces", "decode-pieces", 0, "@4096"))

    def compare(cases, engine, scenario, level, end):
        """Speed against miniz_oxide, and for compression how much larger the output is. None without this level."""
        ours, base = ({f: v for f, v in cases[e, scenario, level].items() if f.endswith(end)} for e in (engine, "miniz"))
        if engine == "fdeflate" and level in (6, 9):
            return None
        if len(base) != 12 or ours.keys() != base.keys():
            raise ValueError(f"incomplete Silesia results for {engine} {scenario} {level} {end}")
        return (statistics.geometric_mean(base[f][0] / ours[f][0] for f in ours),
                level and sum(v[2] for v in ours.values()) / sum(v[2] for v in base.values()) - 1)

    found = [[[compare(cases, engine, *task[1:]) for engine in ALL] for task in tasks]
             for *_, cases in runs]
    scale = width / max(result[0] for panel in found for group in panel for result in group if result)
    title = "Twelve DEFLATE engines on the Silesia files"
    body = [text(24, 36, title, "title"),
            text(24, 58, "How many times as fast as miniz_oxide, flate2's default engine. Longer bars are faster.", "soft"),
            text(24, 76, "For compression, the percentage compares the output size with miniz_oxide's. Below zero is smaller.", "soft"),
            text(24, 94, "The same level can mean a different amount of work in each engine.", "soft")]
    desc = []
    for x, (cpu, *_), panel in zip(left, runs, found):
        body.append(text(x, 126, cpu, "head"))
        y = top
        for (task, _, level, _), group in zip(tasks, panel):
            if x == left[0]:
                body.append(text(24, y + 12, task, "head"))
            y += 22
            body.append(line(x + scale, y - 3, x + scale, y + len(group) * gap - 3, "axis"))
            said = []
            for (engine, name), result in zip(ALL.items(), group):
                kind = "ferroflate" if engine == "ferroflate" else ""
                if x == left[0]:
                    body.append(text(24, y + 11, name, kind))
                if result:
                    times, grew = result
                    label, end = f"{times:.2f}x" + (f", {grew:+.1%}" if level else ""), x + times * scale
                    body.append(bar(x, y, times * scale, 13, kind or "zlib-rs"))
                else:
                    label, end = f"no level {level}", x + scale
                said.append(f"{name} {label}")
                body.append(text(end + 6, y + 11, label, kind or "soft"))
                y += gap
            desc.append(f"{cpu}, {task}: {'; '.join(said)}.")
            y += 14
    rounds = " and ".join(f"{n} rounds on the {cpu}" for cpu, n, _ in runs)
    body += [text(24, y + 12, "Through flate2: ferroflate, sirocco, zlib-rs, miniz_oxide and zlib-ng. The other seven are called directly.", "soft small"),
             text(24, y + 30, f"fdeflate has a single compression level, shown as level 1. ferroflate {version}, Rust {', '.join(sorted(rust))}, 1 thread.", "soft small"),
             text(24, y + 48, f"Geometric mean over 12 files, {rounds}.", "soft small")]
    write("engines", y + 66, title, " ".join(desc), body, header=108)
    tradeoff(runs, version, silesia=True)


def main():
    if len(sys.argv) not in (3, 4):
        sys.exit(__doc__)
    runs = [load(Path(run)) for run in sys.argv[2:]]
    count = {len(files(cases, "ferroflate", level)) for *_, cases in runs for level in [0] + LEVELS}
    assert len(count) == 1, "the runs cover different files"
    rounds = " and ".join(str(rounds) for _, rounds, _ in runs)
    note = (f"ferroflate {sys.argv[1]} through flate2, {count.pop()} real files (packages, ZIP files and PNG images), "
            f"1 thread, {rounds} rounds.")
    speed(runs, note)
    tradeoff(runs, sys.argv[1])
    engines([Path(run) for run in sys.argv[2:]], sys.argv[1])


main()
