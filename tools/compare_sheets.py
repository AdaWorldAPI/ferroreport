#!/usr/bin/env python3
"""Compares ferroreport's Excel (XLSX) and CSV exports with JasperReports' on every fixture.

For each fixture, both engines export report.xlsx and report.csv. The CSV files must be equal,
and so must the worksheet and the styles of the workbooks (the parts that hold the cells,
merges, sizes, fonts, fills, borders and alignment) and where pictures are anchored.

For a fixture that differs it says which rows and cells do, with the look of their styles, and
shows the first differences with the lines around them ("-" is JasperReports, "+" ferroreport).

The few known differences are in KNOWN, each with its reason: they are undone, and everything
else in the files must still be equal. One that is no longer there makes the fixture fail too,
so that it is taken out of KNOWN.

Usage: tools/compare_sheets.py [--oracle PATH] [--only NAME[,NAME...]] [--out DIR] [--jobs N]
"""

import argparse
import csv
import difflib
import io
import os
import re
import shutil
import subprocess
import zipfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from compare import NOW, fixture_args, reference_env

ROOT = Path(__file__).resolve().parent.parent
SHEET, STYLES = "xl/worksheets/sheet1.xml", "xl/styles.xml"
PARTS = [SHEET, STYLES, "xl/workbook.xml"]


# ---------------------------------------------------------------------------------------------
# Known differences

# The label JasperReports writes before the text of an item of an HTML list.
LIST_LABEL = r" {4,}(?:\u2022|[0-9A-Za-z]+\.) "


def csv_text(rows: list) -> str:
    """The CSV of `rows`, quoted as both engines do."""
    def field(f):
        return '"' + f.replace('"', '""') + '"' if re.search('[,"\n]', f) else f
    return "".join(",".join(map(field, row)) + "\n" for row in rows)


def in_lists(part: str, change, a: str, b: str) -> tuple:
    """`a` and `b` with `change` made to the texts that have an HTML list in either of them; any
    other text, and everything else in the part, stays as it is."""
    def listed(*texts):
        return any(re.search("^" + LIST_LABEL, t, re.M) for t in texts)

    if part == "csv":
        ra, rb = (list(csv.reader(io.StringIO(x, newline=""))) for x in (a, b))
        if csv_text(ra) != a or csv_text(rb) != b or [len(r) for r in ra] != [len(r) for r in rb]:
            return a, b
        for x, y in zip(ra, rb):
            for i, (f, g) in enumerate(zip(x, y)):
                if listed(f, g):
                    x[i], y[i] = change(f), change(g)
        return csv_text(ra), csv_text(rb)
    if part != SHEET:
        return a, b
    # The runs of a text (their fonts and colors) with the texts of neighbors that look the same
    # put together: JasperReports writes a run for each item of a list.
    cell = re.compile(r'(<c r="(\w+)"[^>]*>)<is>(.*?)</is>(?=</c>)', re.S)

    def joined(content):
        runs = []
        for look, text in re.findall(r'<r>\s*(<rPr>.*?</rPr>)?\s*<t [^>]*>(.*?)</t></r>', content, re.S):
            if runs and runs[-1][0] == look:
                runs[-1][1] += text
            else:
                runs.append([look, text])
        return runs

    ca, cb = ({ref: joined(content) for _, ref, content in cell.findall(x)} for x in (a, b))
    lists = {ref for ref in ca.keys() & cb.keys() if listed(*("".join(t for _, t in c[ref]) for c in (ca, cb)))}

    def rewrite(x, runs):
        def sub(m):
            if m.group(2) not in lists:
                return m.group(0)
            found = runs[m.group(2)]
            found[0][1] = change(found[0][1])
            return m.group(1) + "<is>" + "".join(f"<r>{look}<t>{text}</t></r>" for look, text in found) + "</is>"
        return cell.sub(sub, x)

    return rewrite(a, ca), rewrite(b, cb)


def without_first_line(text: str) -> str:
    return re.sub(r"\A\n(?=" + LIST_LABEL + ")", "", text)


# Per fixture: the reason, and either what undoes the difference in a part of both exports
# ("undo": name of the part, JasperReports', ferroreport's) or the change to the template
# ferroreport is given ("template").
KNOWN = {
    "57-hyphenation": {
        "reason": "JasperReports does not hyphenate, so its lines and rows are others; compared with "
                  "ferroreport.text.hyphenate off",
        "template": lambda jrxml: jrxml.replace('name="ferroreport.text.hyphenate" value="true"',
                                                'name="ferroreport.text.hyphenate" value="false"'),
    },
    # StyledTextWriteContext.next() forgets that it is at the first run before
    # JRStyledTextUtil.getIndentedBulletText() asks whether it is.
    "63-paragraphs": {
        "reason": "JasperReports puts an empty line before a text that starts with an HTML list, which its PDF "
                  "does not have and its row has no room for; ferroreport does not",
        "undo": lambda part, a, b: in_lists(part, without_first_line, a, b),
    },
    "96-html-empty-paragraphs": {
        "reason": "the empty line of 63-paragraphs, and lists with line breaks or empty items in them, whose text "
                  "still differs (#276): the texts with a list are not compared",
        "undo": lambda part, a, b: in_lists(part, lambda _: "a list", a, b),
    },
}


# ---------------------------------------------------------------------------------------------
# Reading the workbooks

def anchors(z: zipfile.ZipFile) -> list:
    d = z.read("xl/drawings/drawing1.xml").decode()
    return [re.sub(r"\s+", "", a) + f for a, f in re.findall(r"<xdr:from>(.*?)</xdr:to>.*?(<a:fillRect[^>]*>)", d, re.S)]


def canonical(xml: str) -> str:
    """SpreadsheetML in one form (#298): ferroreport writes opaque ARGB colors (FF336699) and
    the properties of fonts and rich text runs in the schema's order; JasperReports writes RGB
    colors and its own order. Neither difference shows, so both are compared in this form."""
    xml = re.sub(r'rgb="FF([0-9A-Fa-f]{6})"', r'rgb="\1"', xml)

    def sort_children(m):
        children = sorted(re.sub(r"\s+/>", "/>", c.strip()) for c in re.findall(r"<[^<>]+>", m.group(2)))
        return m.group(1) + "".join(children) + m.group(3)

    return re.sub(r"(<font>|<rPr>)(.*?)(</font>|</rPr>)", sort_children, xml, flags=re.S)


def looks(styles: str) -> list:
    """What each cell format (`s` of a cell) looks like, its font, fill and border resolved."""
    def entries(tag, item):
        block = re.search(rf"<{tag}>(.*?)</{tag}>", styles, re.S)
        return re.findall(rf"<{item}\b.*?</{item}>", block.group(1), re.S) if block else []

    fonts, fills, borders = entries("fonts", "font"), entries("fills", "fill"), entries("borders", "border")
    formats = dict(re.findall(r'<numFmt numFmtId="(\d+)" formatCode="(.*?)"', styles))

    def short(xml):
        """`<sz val="8.0"/><b val="true"/>` as `sz=8.0 b=true`."""
        if "<patternFill" in xml:
            color = re.search(r'rgb="(\w+)"', xml)
            return color.group(1) if color else "none"
        xml = re.sub(r"<(left|right|top|bottom|diagonal)>(?:<color [^>]*/>)?</\1>", "", xml)
        pairs = re.findall(r'<(\w+)[^>]*? (?:val|rgb|theme|style)="([^"]*)"', xml)
        return " ".join(f"{k}={v}" for k, v in pairs if v not in ("false", "none")) or "none"

    def at(entries, i):
        return short(entries[int(i)]) if int(i) < len(entries) else f"missing ({i})"

    found = []
    cells = re.search(r"<cellXfs>(.*?)</cellXfs>", styles, re.S)
    for xf in re.findall(r"<xf [^>]*?/>|<xf .*?</xf>", cells.group(1) if cells else "", re.S):
        a = dict(re.findall(r'(\w+)="([^"]*)"', xf))
        align = " ".join(f"{k}={a[k]}" for k in ("horizontal", "vertical", "textRotation", "wrapText", "locked") if k in a)
        found.append({"font": at(fonts, a["fontId"]), "fill": at(fills, a["fillId"]), "border": at(borders, a["borderId"]),
                      "format": formats.get(a["numFmtId"], a["numFmtId"]), "alignment": align})
    return found


def cells(sheet: str, styles: str) -> dict:
    """Every cell: its look, and its text or value."""
    look = looks(styles)
    found = {}
    for ref, s, content in re.findall(r'<c r="(\w+)" s="(\d+)"[^>]*>(.*?)</c>', sheet, re.S):
        text = "".join(re.findall(r"<(?:t|v|f)(?: [^>]*)?>(.*?)</(?:t|v|f)>", content, re.S))
        found[ref] = {**(look[int(s)] if int(s) < len(look) else {}), "text": text}
    return found


# ---------------------------------------------------------------------------------------------
# Saying what differs

MOST = 8  # rows, cells or groups of lines listed for each difference


def clip(s: str, width: int = 200) -> str:
    return s if len(s) <= width else s[:width] + "..."


def listed(lines: list) -> list:
    return lines[:MOST] + ([f"... and {len(lines) - MOST} more"] if len(lines) > MOST else [])


def describe_sheet(a: tuple, b: tuple) -> list:
    """The rows, merges and cells that differ between two (worksheet, styles), in words."""
    notes = []
    ha, hb = (dict(re.findall(r'<row r="(\d+)"[^>]* ht="([^"]*)"', x[0])) for x in (a, b))
    notes += listed([f"row {r}: height {ha.get(r, 'no row')} / {hb.get(r, 'no row')}"
                     for r in sorted(ha.keys() | hb.keys(), key=int) if ha.get(r) != hb.get(r)])
    ma, mb = (set(re.findall(r'<mergeCell ref="(.*?)"', x[0])) for x in (a, b))
    notes += listed([f"merged only by {who}: {m}" for who, ms in (("jasper", ma - mb), ("ferroreport", mb - ma))
                     for m in sorted(ms)])
    ca, cb = cells(*a), cells(*b)
    lines = []
    for ref in [*ca, *(r for r in cb if r not in ca)]:
        x, y = ca.get(ref), cb.get(ref)
        if x is None or y is None:
            lines.append(f"cell {ref}: only in {'ferroreport' if x is None else 'jasper'}")
        elif x != y:
            what = "; ".join(f"{k} {clip(x.get(k, ''), 90)!r} / {clip(y.get(k, ''), 90)!r}" for k in x if x.get(k) != y.get(k))
            lines.append(f"cell {ref}: {what}")
    notes += listed(lines)
    if not notes:
        notes.append("every row and cell has the same size, look and text: what differs is how the styles are "
                     "numbered (one engine has two for what is one in the other), or the parts after the rows")
    return notes


def around(a: str, b: str) -> list:
    """The first groups of lines that differ, with the lines around them."""
    la, lb = (re.sub(r"(</c>|</row>|<row [^>]*>)", "\\1\n", x).splitlines() for x in (a, b))
    out, groups = [], 0
    for line in list(difflib.unified_diff(la, lb, "jasper", "ferroreport", n=2, lineterm=""))[2:]:
        if line.startswith("@@"):
            groups += 1
            if groups > MOST // 2:
                out.append("... and more")
                break
        out.append(clip(line))
        if len(out) >= 60:
            out.append("... and more")
            break
    return out


def compare(fx: Path, args) -> tuple:
    out = (Path(args.out) / fx.name).resolve()
    out.mkdir(parents=True, exist_ok=True)
    data, params = fx / "data.json", fx / "params.json"
    known = KNOWN.get(fx.name, {})
    template = fx / "report.jrxml"
    notes, needed = [], False
    if "template" in known:
        template = out / "template"
        shutil.copytree(fx, template, dirs_exist_ok=True)
        for f in template.glob("*.jrxml"):
            jrxml = f.read_text(encoding="utf-8")
            changed = known["template"](jrxml)
            needed = needed or changed != jrxml
            f.write_text(changed, encoding="utf-8")
        template = template / "report.jrxml"

    def check(name: str, a: str, b: str, describe=lambda: []) -> None:
        nonlocal needed
        if "undo" in known and a != b:
            needed = True
            a, b = known["undo"](name, a, b)
        if a != b:
            notes.append(f"{name}:")
            notes.extend("  " + n for n in [*describe(), *around(a, b)])

    for ext in ("xlsx", "csv"):
        jasper, ours = out / f"jasper.{ext}", out / f"ferroreport.{ext}"
        for f in (jasper, ours):
            f.unlink(missing_ok=True)
        cmd = [args.oracle, str(fx / "report.jrxml"), str(data) if data.exists() else "-", str(jasper)]
        if params.exists():
            cmd.append(str(params))
        pj = subprocess.run(cmd, capture_output=True, text=True, cwd=fx, env=reference_env(fx))
        cmd = [args.bin, "render", str(template), "-o", str(ours), "-q", "--now", NOW]
        po = subprocess.run(cmd + fixture_args(fx, out), capture_output=True, text=True)
        if not jasper.exists():
            if (fx / "ORACLE-SKIP").exists():
                return fx.name, "SKIP", [(fx / "ORACLE-SKIP").read_text().strip().splitlines()[0]]
            return fx.name, "ERROR", ["jasper failed: " + (pj.stdout + pj.stderr)[-300:]]
        if po.returncode != 0:
            return fx.name, "ERROR", ["ferroreport failed: " + po.stderr[-300:]]
        if ext == "csv":
            check("csv", *(f.read_bytes().decode("utf-8") for f in (jasper, ours)))
            continue
        with zipfile.ZipFile(jasper) as za, zipfile.ZipFile(ours) as zb:
            a, b = ({p: canonical(z.read(p).decode()) for p in PARTS} for z in (za, zb))
            for part in PARTS:
                describe = (lambda: describe_sheet((a[SHEET], a[STYLES]), (b[SHEET], b[STYLES]))) if part == SHEET else list
                check(part, a[part], b[part], describe)
            # Pictures: where each one is anchored and how it fills its cells (media names,
            # ids and the pixels of drawn charts differ by design).
            check("pictures", *("\n".join(anchors(z)) for z in (za, zb)))
    if notes:
        return fx.name, "DIFF", notes
    if known and not needed:
        return fx.name, "DIFF", ["equal without its exception: take it out of KNOWN"]
    return fx.name, "KNOWN" if known else "OK", [known["reason"]] if known else []


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--oracle", default=os.environ.get("JASPER_ORACLE", str(ROOT / "tools" / "oracle" / "run.sh")))
    ap.add_argument("--bin", default=str(ROOT / "target" / "release" / "ferroreport"))
    ap.add_argument("--only", help="only the fixtures whose name contains this (several: a,b)")
    ap.add_argument("--out", default=str(ROOT / "target" / "compare-sheets"))
    ap.add_argument("--jobs", type=int, default=4)
    args = ap.parse_args()
    fixtures = [
        fx
        for fx in sorted((ROOT / "fixtures").iterdir())
        # A fixture filled from a database (data.sql) needs a JDBC driver for the reference.
        if (fx / "report.jrxml").exists() and not (fx / "data.sql").exists()
        and (not args.only or any(o in fx.name for o in args.only.split(",")))
    ]
    with ThreadPoolExecutor(args.jobs) as pool:
        results = list(pool.map(lambda fx: compare(fx, args), fixtures))
    count = {}
    for name, status, notes in results:
        print(f"{status:5} {name}")
        for n in notes:
            print(f"      {n}")
        count[status] = count.get(status, 0) + 1
    ok, known = count.get("OK", 0), count.get("KNOWN", 0)
    compared = len(results) - count.get("SKIP", 0)
    print(f"\n{ok}/{compared} fixtures export the same XLSX and CSV as JasperReports"
          + (f", and {known} but for a known difference (KNOWN above)" if known else ""))
    return 0 if ok + known == compared else 1


if __name__ == "__main__":
    raise SystemExit(main())
