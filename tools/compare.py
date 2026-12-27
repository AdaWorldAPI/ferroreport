#!/usr/bin/env python3
"""Compares ferroreport against JasperReports on every fixture.

For each directory in fixtures/ containing report.jrxml (+ optional data.json, params.json):
  1. renders it with the reference JasperReports engine (tools/oracle) -> jasper.pdf
  2. renders it with ferroreport                                      -> ferroreport.pdf
  3. rasterizes both at the same DPI and compares them pixel by pixel.

A page "matches" when the share of differing pixels is below the threshold. Fixtures with an
APPROXIMATE file (charts, which follow JFreeChart's look without copying it pixel for pixel)
only need the same page count; they are reported as APPROX. Diff images
(red = only in Jasper, blue = only in ferroreport) are written next to the PDFs.

With --explain, a fixture that differs also lists the words only one of the two printed there
(page, position in points, text): enough to see what moved without opening the pictures.

Usage: tools/compare.py [--oracle PATH] [--dpi N] [--only NAME[,NAME...]] [--out DIR] [--explain]
"""

import argparse
import json
import os
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import numpy as np
from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
MATCH_THRESHOLD = 0.0015  # share of pixels allowed to differ (anti-aliasing noise)


# What pdftoppm says when the PDF names a font that is not embedded and the machine has no
# font for it: it draws the text in a fallback, which can hide differences in its glyphs (#299).
FONT_DIAGNOSTIC = re.compile(r"No display font for|Couldn't find a font for|font substitut", re.I)


def rasterize_with_diagnostics(pdf: Path, dpi: int, prefix: Path) -> tuple:
    """The page pictures of a PDF, and the font messages pdftoppm wrote while drawing them
    (each once, in order)."""
    p = subprocess.run(["pdftoppm", "-r", str(dpi), "-gray", "-png", str(pdf), str(prefix)],
                       capture_output=True, text=True, errors="replace")
    if p.returncode != 0:
        raise subprocess.CalledProcessError(p.returncode, p.args, p.stdout, p.stderr)
    messages = []
    for line in p.stderr.splitlines():
        line = line.strip()
        if line and FONT_DIAGNOSTIC.search(line) and line not in messages:
            messages.append(line)
    return sorted(prefix.parent.glob(prefix.name + "*.png")), messages


def rasterize(pdf: Path, dpi: int, prefix: Path) -> list:
    pages, messages = rasterize_with_diagnostics(pdf, dpi, prefix)
    for m in messages:
        print(f"pdftoppm ({pdf.name}): {m}", file=sys.stderr)
    return pages


def words(pdf: Path) -> list:
    """Every word of a PDF as (page, y, x, text), positions rounded to half a point."""
    html = subprocess.run(["pdftotext", "-bbox", str(pdf), "-"], capture_output=True, text=True,
                          errors="replace").stdout
    found, page = [], 0
    for line in html.splitlines():
        if "<page " in line:
            page += 1
        m = re.search(r'<word xMin="([\d.-]+)" yMin="([\d.-]+)"[^>]*>(.*?)</word>', line)
        if m:
            x, y = (round(float(v) * 2) / 2 for v in m.groups()[:2])
            found.append((page, y, x, m.group(3)))
    return found


def explain(jasper: Path, ours: Path, limit: int = 60) -> list:
    """The words printed at a place where the other engine printed something else. Half a point
    of difference in the position is taken as the same place."""
    a, b = words(jasper), words(ours)

    def missing(these, others):
        near = {(p, y + dy, x + dx, t) for p, y, x, t in others
                for dy in (-0.5, 0, 0.5) for dx in (-0.5, 0, 0.5)}
        return [w for w in these if w not in near]

    lines = sorted([(*w, "jasper only") for w in missing(a, b)]
                   + [(*w, "ferroreport only") for w in missing(b, a)])
    shown = [f"    page {p}  y {y:6.1f}  x {x:6.1f}  {who:<16} {text}" for p, y, x, text, who in lines[:limit]]
    if len(lines) > limit:
        shown.append(f"    ... and {len(lines) - limit} more words")
    return shown or ["    the same words at the same places: the difference is in lines, colors, images or glyphs"]


def load(path: Path) -> np.ndarray:
    return np.asarray(Image.open(path).convert("L"), dtype=np.int16)


def diff_page(a: np.ndarray, b: np.ndarray, out: Path) -> float:
    h, w = max(a.shape[0], b.shape[0]), max(a.shape[1], b.shape[1])
    pa = np.full((h, w), 255, np.int16)
    pb = np.full((h, w), 255, np.int16)
    pa[: a.shape[0], : a.shape[1]] = a
    pb[: b.shape[0], : b.shape[1]] = b
    delta = np.abs(pa - pb) > 64
    ink = (pa < 200) | (pb < 200)
    share = delta.sum() / max(ink.sum(), 1) if ink.any() else 0.0
    # Visual diff: grey content, red where only Jasper has ink, blue where only we do.
    img = np.stack([pa, pa, pa], axis=-1).astype(np.uint8)
    img = (img * 0.35 + 165).astype(np.uint8)
    only_a = delta & (pa < pb)
    only_b = delta & (pb < pa)
    img[only_a] = [220, 30, 30]
    img[only_b] = [30, 80, 230]
    Image.fromarray(img).save(out)
    return float(share)


NOW = "2026-01-15T10:30:00"  # the value of `new Date()` in every comparison


def fixture_args(fx: Path, out: Path) -> list:
    """The options `ferroreport render` takes for fixture `fx` (besides the template, output,
    -q and --now): its rows, parameters, fonts, font sets and resources. A fixture filled from a
    database (data.sql) gets a SQLite database built in `out`."""
    args = []
    data, params = fx / "data.json", fx / "params.json"
    if data.exists():
        args += ["-d", str(data)]
    if (fx / "data.sql").exists():
        # Filled from its own query, on a SQLite database built from data.sql.
        import sqlite3
        db = out / "data.sqlite"
        db.unlink(missing_ok=True)
        with sqlite3.connect(db) as c:
            c.executescript((fx / "data.sql").read_text())
        args += ["--db", f"sqlite:{db}"]
    if params.exists():
        args += ["-p", str(params)]
    # Fonts the fixture needs (fonts.txt: Family=file.ttf[:bold][:italic]), when installed.
    if (fx / "fonts.txt").exists():
        for spec in (fx / "fonts.txt").read_text().split():
            if Path(spec.split("=", 1)[-1].split(":")[0]).exists():
                args += ["--font", spec]
    # The fixture's font extension is read from a resource folder, as Jasper reads it
    # from its class path.
    if (fx / "jasper-extension").is_dir():
        args += ["-r", str(fx / "jasper-extension")]
    # Font sets the fixture defines (fontsets.txt: Name=Family,Family per line).
    if (fx / "fontsets.txt").exists():
        for spec in (fx / "fontsets.txt").read_text().splitlines():
            if spec.strip():
                args += ["--font-set", spec.strip()]
    return args


def reference_env(fx: Path) -> dict:
    """The environment of the reference run (tools/oracle/run.sh) of fixture `fx`."""
    env = dict(os.environ)
    # Groovy templates need JasperReports on Java 17 (ORACLE_JAVA_GROOVY): its Groovy 4.0.8
    # cannot compile on Java 21. The rest run on the default Java, whose dates (Java 21)
    # are the ones ferroreport follows.
    if os.environ.get("ORACLE_JAVA_GROOVY") and 'language="groovy"' in (fx / "report.jrxml").read_text(errors="replace"):
        env["ORACLE_JAVA"] = os.environ["ORACLE_JAVA_GROOVY"]
    # A fixture's own JasperReports font extension, which goes on the class path. jasper-fonts is
    # one for the reference run alone: it names the system's font files by their full path, which
    # ferroreport takes from fonts.txt.
    for extension in ("jasper-extension", "jasper-fonts"):
        if (fx / extension).is_dir():
            env["ORACLE_CLASSPATH"] = str(fx / extension)
    # The locale of the Java runtime, which decides where Java breaks lines of Thai (java-locale).
    if (fx / "java-locale").exists():
        env["ORACLE_LOCALE"] = (fx / "java-locale").read_text().strip()
    return env


def run(cmd: list, cwd=None, env=None) -> tuple:
    t0 = time.perf_counter()
    p = subprocess.run(cmd, capture_output=True, text=True, cwd=cwd, env=env)
    return p, time.perf_counter() - t0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--oracle", default=os.environ.get("JASPER_ORACLE", str(ROOT / "tools" / "oracle" / "run.sh")))
    ap.add_argument("--bin", default=str(ROOT / "target" / "release" / "ferroreport"))
    ap.add_argument("--dpi", type=int, default=100)
    ap.add_argument("--only", help="only the fixtures whose name contains this (several: a,b)")
    ap.add_argument("--explain", action="store_true", help="list the words that differ")
    ap.add_argument("--out", default=str(ROOT / "target" / "compare"))
    args = ap.parse_args()

    out_root = Path(args.out)
    out_root.mkdir(parents=True, exist_ok=True)
    results = []
    for fx in sorted((ROOT / "fixtures").iterdir()):
        if not (fx / "report.jrxml").exists() or (
                args.only and not any(o in fx.name for o in args.only.split(","))):
            continue
        out = out_root / fx.name
        out.mkdir(exist_ok=True)
        for old in out.glob("*"):
            old.unlink()
        data = fx / "data.json"
        params = fx / "params.json"
        jasper_pdf, ours_pdf = out / "jasper.pdf", out / "ferroreport.pdf"

        cmd = [args.oracle, str(fx / "report.jrxml"), str(data) if data.exists() else "-", str(jasper_pdf)]
        if params.exists():
            cmd.append(str(params))
        # Run Jasper from the fixture directory so relative resource paths resolve there.
        # A fixture filled from a database needs a JDBC driver for the reference run.
        env = reference_env(fx)
        pj, tj = run(cmd, cwd=fx, env=env) if not (fx / "data.sql").exists() else (None, 0.0)
        cmd = [args.bin, "render", str(fx / "report.jrxml"), "-o", str(ours_pdf), "-q", "--now", NOW]
        po, to = run(cmd + fixture_args(fx, out))

        row = {"fixture": fx.name, "jasper_s": round(tj, 3), "ferroreport_s": round(to, 4)}
        skip_note = fx / "ORACLE-SKIP"
        if not jasper_pdf.exists() and skip_note.exists() and po.returncode == 0:
            row["skipped"] = skip_note.read_text().strip().splitlines()[0]
        elif not jasper_pdf.exists():
            row["error"] = "jasper failed: " + ((pj.stdout + pj.stderr)[-500:] if pj else "no reference run")
        elif po.returncode != 0:
            row["error"] = "ferroreport failed: " + po.stderr[-500:]
        else:
            with tempfile.TemporaryDirectory() as tmp:
                tmp = Path(tmp)
                pa = rasterize(jasper_pdf, args.dpi, tmp / "j")
                pb = rasterize(ours_pdf, args.dpi, tmp / "o")
                shares = []
                for i in range(max(len(pa), len(pb))):
                    if i < len(pa) and i < len(pb):
                        shares.append(diff_page(load(pa[i]), load(pb[i]), out / f"diff-{i + 1}.png"))
                    else:
                        shares.append(1.0)
                row.update(
                    pages_jasper=len(pa),
                    pages_ferroreport=len(pb),
                    worst_page_diff=round(max(shares) if shares else 0.0, 5),
                    pages_matching=sum(s <= MATCH_THRESHOLD for s in shares),
                )
                row["match"] = len(pa) == len(pb) and all(s <= MATCH_THRESHOLD for s in shares)
                # Fixtures marked APPROXIMATE (charts) are checked for page count only: they
                # follow JFreeChart's look but are not drawn pixel for pixel.
                if (fx / "APPROXIMATE").exists() and not row["match"]:
                    row["approximate"] = len(pa) == len(pb)
        results.append(row)
        if "approximate" in row:
            status = "APPROX" if row["approximate"] else "DIFF "
        else:
            status = "MATCH" if row.get("match") else ("ERROR" if "error" in row else ("SKIP " if "skipped" in row else "DIFF "))
        detail = row.get("error") or row.get("skipped") or (f"pages {row.get('pages_jasper')}/{row.get('pages_ferroreport')}, worst diff {row.get('worst_page_diff')}")
        print(f"{status}  {fx.name:<32} {detail}")
        if args.explain and status == "DIFF " and jasper_pdf.exists() and ours_pdf.exists():
            print("\n".join(explain(jasper_pdf, ours_pdf)))

    (out_root / "results.json").write_text(json.dumps(results, indent=2))
    ok = sum(1 for r in results if r.get("match"))
    approx = sum(1 for r in results if r.get("approximate"))
    compared = sum(1 for r in results if "skipped" not in r and "approximate" not in r)
    print(f"\n{ok}/{compared} compared fixtures render identically to JasperReports "
          f"(threshold {MATCH_THRESHOLD:.2%} of ink pixels; {approx} approximate charts; "
          f"{len(results) - compared - approx} skipped)")
    return 0 if ok == compared and all(r.get("approximate", True) for r in results) else 1


if __name__ == "__main__":
    sys.exit(main())
