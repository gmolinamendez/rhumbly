#!/usr/bin/env python3
"""Draws the README charts and the summary from the raw measurements of measure.py.

Usage: charts.py RESULTS_DIR ASSETS_DIR
"""
import json, math, statistics, sys
from collections import defaultdict
from pathlib import Path

THEMES = {
    "light": {"surface": "#ffffff", "ink": "#191919", "soft": "#666666", "grid": "#e7e7e7", "axis": "#c2c2c2", "one": "#0E847C"},
    "dark": {"surface": "#10171f", "ink": "#efefef", "soft": "#93a0aa", "grid": "#222d38", "axis": "#3a4a58", "one": "#2FB8AC"},
}
FONT = 'font-family="system-ui, -apple-system, Segoe UI, sans-serif"'
WIDTH = 840
BANDS = [("Under 10K lines", 0, 1e4), ("10K to 100K", 1e4, 1e5), ("100K to 1M", 1e5, 1e6)]
LABELS = {"itoa": (0, -12, "middle"), "django": (12, 14, "start"), "nx": (10, 14, "start"), "webpack": (-10, -9, "end")}
SEARCH_DEADLINE_MS = 10_000  # default --timeout of the query commands: the answer is then partial
COMMANDS = {"symbol": "Find a definition", "callers": "Find callers", "refs": "Find references", "search": "Search text"}


def percentile(values, share):
    """Nearest-rank percentile."""
    ordered = sorted(values)
    return ordered[max(0, math.ceil(share * len(ordered)) - 1)]


def duration(milliseconds):
    if milliseconds < 1000:
        return f"{milliseconds:.0f} ms"
    return f"{milliseconds / 1000:.1f} s" if milliseconds < 10000 else f"{milliseconds / 1000:.0f} s"


def text(x, y, content, color, size=13, anchor="start", weight=400):
    return f'<text x="{x:.1f}" y="{y:.1f}" fill="{color}" font-size="{size}" font-weight="{weight}" text-anchor="{anchor}" {FONT}>{content}</text>'


def line(x1, y1, x2, y2, color):
    return f'<line x1="{x1:.1f}" y1="{y1:.1f}" x2="{x2:.1f}" y2="{y2:.1f}" stroke="{color}" stroke-width="1"/>'


def bar(x, y, width, height, color):
    """A bar with a square baseline and a rounded data end."""
    r = min(4, width / 2)
    return f'<path d="M{x:.1f},{y:.1f}h{width - r:.1f}a{r:.1f},{r:.1f} 0 0 1 {r:.1f},{r:.1f}v{height - 2 * r:.1f}a{r:.1f},{r:.1f} 0 0 1 -{r:.1f},{r:.1f}h-{width - r:.1f}z" fill="{color}"/>'


def document(height, title, subtitle, body, theme):
    head = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {WIDTH} {height}" role="img" aria-label="{title}">',
            f'<rect width="{WIDTH}" height="{height}" rx="8" fill="{theme["surface"]}"/>',
            text(28, 38, title, theme["ink"], 18, weight=600), text(28, 60, subtitle, theme["soft"])]
    return "\n".join([*head, *body, "</svg>"]) + "\n"


def indexing_chart(rows, theme):
    """First index time against repository size, both on logarithmic axes."""
    left, right, top, bottom, height = 84, 800, 92, 392, 446
    x_low, x_high, y_low, y_high = 2.3, 6.5, 0.7, 5
    x = lambda lines: left + (math.log10(lines) - x_low) / (x_high - x_low) * (right - left)
    y = lambda ms: bottom - (math.log10(ms) - y_low) / (y_high - y_low) * (bottom - top)
    body = []
    for exponent, label in ((1, "10 ms"), (2, "100 ms"), (3, "1 s"), (4, "10 s"), (5, "100 s")):
        body += [line(left, y(10 ** exponent), right, y(10 ** exponent), theme["grid"]), text(left - 10, y(10 ** exponent) + 4, label, theme["soft"], 12, "end")]
    for exponent, label in ((3, "1K"), (4, "10K"), (5, "100K"), (6, "1M")):
        body.append(text(x(10 ** exponent), bottom + 22, label, theme["soft"], 12, "middle"))
    body.append(line(left, bottom, right, bottom, theme["axis"]))
    body.append(text((left + right) / 2, bottom + 43, "Lines of source code", theme["soft"], 12, "middle"))
    for row in rows:
        body.append(f'<circle cx="{x(row["source_lines"]):.1f}" cy="{y(row["first_index_ms"]):.1f}" r="5" fill="{theme["one"]}" stroke="{theme["surface"]}" stroke-width="2"/>')
    for row in rows:
        if row["id"] in LABELS:
            across, down, anchor = LABELS[row["id"]]
            body.append(text(x(row["source_lines"]) + across, y(row["first_index_ms"]) + down, f'{row["id"]}, {duration(row["first_index_ms"])}', theme["ink"], 12, anchor))
    return document(height, "First index time by repository size", f"{len(rows)} open source repositories, one dot each. Both axes are logarithmic.", body, theme)


def query_chart(rows, theme):
    """Median time of each command by repository size."""
    left, bar_height, body, y = 190, 18, [], 92
    values = {(c, name): statistics.median(q["ms"] for r in rows if low <= r["source_lines"] < high for q in r["queries"] if q["command"] == c and q["exit"] == 0)
              for c in COMMANDS for name, low, high in BANDS}
    longest = max(values.values())
    scale = lambda ms: ms / longest * (WIDTH - left - 90)
    for command, label in COMMANDS.items():
        body.append(text(28, y + 14, label, theme["ink"], 14, weight=600))
        y += 24
        for name, _, _ in BANDS:
            value = values[command, name]
            body += [text(left - 12, y + 13, name, theme["soft"], 12, "end"), bar(left, y, scale(value), bar_height, theme["one"]), text(left + scale(value) + 8, y + 13, duration(value), theme["ink"], 12)]
            y += bar_height + 4
        body.append(line(left, y - len(BANDS) * (bar_height + 4) - 2, left, y - 2, theme["axis"]))
        y += 14
    return document(y + 6, "Median query time by repository size", "Whole CLI process, start to exit. Repositories up to 1 million lines.", body, theme), values


def speed_chart(rows, theme):
    """Median indexing speed by main language."""
    names = {"rust": "Rust", "csharp": "C#", "php": "PHP", "typescript": "TypeScript", "javascript": "JavaScript", "python": "Python", "go": "Go"}
    speeds = defaultdict(list)
    for row in rows:
        speeds[names[row["language"]]].append(row["source_lines"] / row["first_index_ms"] * 1000)
    ranked = sorted(((statistics.median(v), n, len(v)) for n, v in speeds.items()), reverse=True)
    left, body, y = 190, [], 86
    for speed, name, count in ranked:
        width = speed / ranked[0][0] * (WIDTH - left - 90)
        body += [text(left - 12, y + 15, f"{name} ({count})", theme["soft"], 13, "end"), bar(left, y, width, 20, theme["one"]), text(left + width + 8, y + 15, f"{speed / 1000:.0f}K", theme["ink"], 13)]
        y += 30
    body.append(line(left, 82, left, y - 6, theme["axis"]))
    return document(y + 14, "Lines indexed per second, by main language", "Median of the first index. The number of repositories is in brackets.", body, theme), ranked


def fully_extracted(row):
    """False when the index run reached a limit and left files without structural facts."""
    return row["first_index_exit"] == 0 and row["index_report"]["extraction_skipped"] == 0


def main():
    results, assets = Path(sys.argv[1]), Path(sys.argv[2])
    everything = [json.loads(l) for l in (results / "raw.jsonl").read_text().splitlines()]
    rows = [r for r in everything if fully_extracted(r)]
    left_out = [{"id": r["id"], "source_lines": r["source_lines"], "first_index_ms": r["first_index_ms"], "files_without_facts": r["index_report"]["extraction_skipped"]} for r in everything if r["first_index_exit"] == 0 and not fully_extracted(r)]
    large = [r for r in rows if r["source_lines"] >= 1e6]
    for name, theme in THEMES.items():
        (assets / f"indexing-{name}.svg").write_text(indexing_chart(rows, theme))
        chart, medians = query_chart(rows, theme)
        (assets / f"queries-{name}.svg").write_text(chart)
        chart, ranked = speed_chart(rows, theme)
        (assets / f"languages-{name}.svg").write_text(chart)
    queries = [q for r in everything for q in r["queries"]]
    band = lambda low, high: [r for r in rows if low <= r["source_lines"] < high]
    summary = {
        "repositories": len(everything), "index_failures": [r["id"] for r in everything if r["first_index_exit"] != 0],
        "fully_indexed": len(rows), "not_fully_indexed": left_out, "queries": len(queries), "query_failures": sum(q["exit"] != 0 for q in queries),
        "queries_at_deadline": sum(q["ms"] >= SEARCH_DEADLINE_MS for q in queries),
        "over_1m_lines": {r["id"]: {"first_index_ms": r["first_index_ms"], "search_ms_median": statistics.median(q["ms"] for q in r["queries"] if q["command"] == "search")} for r in large},
        "bands": {n: {"repositories": len(band(l, h)), "first_index_ms": {"median": statistics.median(r["first_index_ms"] for r in band(l, h)), "slowest": max(r["first_index_ms"] for r in band(l, h))},
                      "unchanged_index_ms_median": statistics.median(r["unchanged_index_ms"] for r in band(l, h)),
                      "queries_ms": {c: {"median": medians[c, n], "p95": percentile([q["ms"] for r in band(l, h) for q in r["queries"] if q["command"] == c and q["exit"] == 0], 0.95)} for c in COMMANDS}} for n, l, h in BANDS},
        "lines_per_second": {n: round(s) for s, n, _ in ranked}}
    (results / "summary.json").write_text(json.dumps(summary, indent=1) + "\n")
    print(json.dumps(summary, indent=1))


if __name__ == "__main__":
    main()
