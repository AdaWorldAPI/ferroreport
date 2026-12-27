"""The report designer in a real browser, as a person uses it.

    bindings/wasm/build.sh && tools/assemble-site.sh _site
    pip install playwright && python -m playwright install chromium
    python3 bindings/wasm/tests/designer_e2e.py _site [--shots DIR] [--headed] [--chrome PATH]

Serves the assembled site on a free local port and checks, in Chromium: the first-run guide
(once), the invoice example, dragging a field onto the page, text with {field} in the Text box
(typed, and chosen from the list that { opens), a static text that becomes a field, undo and
redo, the keyboard, saving .ferro and .jrxml and opening them again (the same JRXML comes back),
downloading PDF, Excel and Word, a template with formulas (shown under Advanced, saved as they
were), a blank report, groups (added, changed, moved, removed), several parts at once (selected
with the mouse and the keyboard, moved, lined up, copied), barcodes and QR codes, the Spanish
interface, and a phone's screen. With --shots, saves screenshots there."""
import argparse
import functools
import http.server
import json
import os
import re
import tempfile
import threading
import time
import xml.etree.ElementTree as ET

from playwright.sync_api import sync_playwright

ap = argparse.ArgumentParser()
ap.add_argument("site")
ap.add_argument("--shots")
ap.add_argument("--headed", action="store_true")
ap.add_argument("--chrome", help="a Chrome or Chromium to use instead of Playwright's")
args = ap.parse_args()
ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "../../.."))
OUT = tempfile.mkdtemp(prefix="designer-e2e-")
started = time.time()


class Quiet(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *a):
        pass


server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Quiet, directory=os.path.abspath(args.site)))
threading.Thread(target=server.serve_forever, daemon=True).start()
BASE = f"http://127.0.0.1:{server.server_address[1]}/designer/"


def ok(cond, msg):
    if not cond:
        raise AssertionError(msg)
    print("ok -", msg)


def shot(page, name):
    if args.shots:
        os.makedirs(args.shots, exist_ok=True)
        page.screenshot(path=os.path.join(args.shots, f"{name}.png"))


def canonical(xml):
    """A JRXML as a tree that does not depend on the order of attributes or on indentation."""
    def walk(e):
        return (e.tag, tuple(sorted(e.attrib.items())), (e.text or "").strip(), tuple(walk(c) for c in e))
    return walk(ET.fromstring(xml.encode("utf-8")))


def expressions(xml):
    """The expressions of a JRXML (6 or 7), stripped."""
    return [m.strip() for m in re.findall(r"<(?:\w*[eE]xpression)[^>]*><!\[CDATA\[(.*?)\]\]>", xml, re.S)]


with sync_playwright() as p:
    launch = {"headless": not args.headed}
    if args.chrome:
        launch["executable_path"] = args.chrome
    browser = p.chromium.launch(**launch)
    errors = []

    def new_page(width=1920, height=1080, welcomed=True, lang="en"):
        ctx = browser.new_context(viewport={"width": width, "height": height}, locale="en-US", accept_downloads=True)
        if welcomed:
            ctx.add_init_script("try { localStorage.setItem('ferroreport.designer.welcomed', 'yes') } catch (e) {}")
        if lang:
            ctx.add_init_script(f"try {{ if (!sessionStorage.getItem('langSet')) {{ localStorage.setItem('ferroreport.designer.lang', '{lang}'); sessionStorage.setItem('langSet', '1') }} }} catch (e) {{}}")
        pg = ctx.new_page()
        pg.on("pageerror", lambda e: errors.append(str(e)))
        pg.on("console", lambda m: errors.append(m.text) if m.type == "error" and "favicon" not in m.text and "404" not in m.text else None)
        return pg

    def helpers(pg):
        count = lambda: int(pg.evaluate("document.body.dataset.previewCount || 0"))
        def wait_preview(after):
            pg.wait_for_function(f"Number(document.body.dataset.previewCount || 0) > {after}", timeout=20000)
        return count, wait_preview

    def download(pg, click):
        with pg.expect_download() as d:
            click()
        path = os.path.join(OUT, d.value.suggested_filename)
        d.value.save_as(path)
        return path

    # 1. The first visit shows the guide once; it is gone after it is closed.
    pg = new_page(welcomed=False)
    count, wait_preview = helpers(pg)
    pg.goto(BASE)
    wait_preview(0)
    guide = pg.locator("#guide")
    guide.wait_for(state="visible")
    ok("three steps" in guide.inner_text() and pg.get_by_role("button", name="Start from the invoice example").is_visible(), "the first visit shows the three-step guide")
    shot(pg, "guide")
    pg.get_by_role("button", name="Close").first.click()
    ok(not guide.is_visible(), "the guide closes")
    pg.reload()
    wait_preview(0)
    pg.wait_for_timeout(300)
    ok(not guide.is_visible(), "and it does not come back on the next visit")
    pg.locator("#help-menu > summary").click()
    pg.get_by_role("button", name="Getting started").click()
    ok(guide.is_visible(), "Help, Getting started shows it again")
    pg.get_by_role("button", name="Start blank").click()
    pg.wait_for_timeout(300)
    ok(not guide.is_visible() and "Ana Peña" in pg.input_value("#data"), "Start blank in the guide starts a blank report")
    pg.context.close()

    # 2. The invoice example: bands with plain names, fields as pills, no code on the page.
    pg = new_page()
    count, wait_preview = helpers(pg)
    tpl = lambda to="jrxml": pg.evaluate(f"designer.template('{to}')")
    pg.goto(BASE + "?start=invoice")
    wait_preview(0)
    pg.wait_for_timeout(500)
    shot(pg, "en-1920")
    labels = pg.locator(".band-label b, .band-strip b").all_inner_texts()
    ok(labels == ["Report title", "Top of every page", "Column titles", "Each row of your data", "Below the rows", "Bottom of every page", "End of the report"], f"bands have plain names: {labels}")
    ok(pg.locator(".band-strip").count() == 5 and "Add something here" in pg.locator(".band-strip").first.inner_text(), "empty bands are slim strips that invite a drop")
    ok(pg.locator(".band-strip").first.bounding_box()["height"] <= 26, "and they are slim")
    pills = pg.locator('[data-band-key="detail:0"] .pill').all_inner_texts()
    ok("number" in pills and "customer" in pills, f"fields show as pills: {pills}")
    ok("$F{" not in pg.inner_text("#sheet"), "no $F{} on the page")

    # Select the invoice line: its Text box reads {number} · {customer}.
    pg.locator('[data-band-key="detail:0"] .el', has=pg.locator(".pill", has_text="number")).first.click()
    ok(pg.input_value("#prop-text") == "{number} · {customer}", "the Text box shows {number} · {customer}")
    ok(pg.locator(".psec h3").all_inner_texts()[:3] == ["Text", "Look", "Alignment"], "the panel is in sections: Text, Look, Alignment...")
    shot(pg, "text-editor")

    # 3. Drag a field onto the empty "Bottom of every page" strip.
    c0, b0 = count(), pg.evaluate("document.body.dataset.previewBytes")
    footer = pg.locator('.band-strip[data-band-key="pageFooter"]')
    pg.locator(".field-btn", has_text="customer").first.drag_to(footer, target_position={"x": 300, "y": 8})
    wait_preview(c0)
    sel = pg.locator(".el.selected")
    ok(sel.count() == 1 and sel.locator(".pill").inner_text() == "customer", "the dropped field is selected and shows a pill")
    ok(pg.input_value("#prop-text") == "{customer}", "its Text box shows {customer}")
    ok(pg.evaluate("document.body.dataset.previewBytes") != b0, "the preview PDF changed")
    jr = tpl()
    ok(re.search(r"<pageFooter height=\"\d+\">\s*<element kind=\"textField\"[^>]*>\s*<expression><!\[CDATA\[\$F\{customer\}\]\]>", jr), "the page footer has the field in the template")

    # 4. Type text with a field; then choose a field from the list that { opens.
    c0 = count()
    pg.locator("#prop-text").fill("Customer: {customer}")
    wait_preview(c0)
    ok('"Customer: " + $F{customer}' in tpl(), "typed text becomes \"Customer: \" + $F{customer}")
    ok(sel.inner_text().strip() == "Customer: customer" and sel.locator(".pill").inner_text() == "customer", "the canvas shows the words and the pill")
    box = pg.locator("#prop-text")
    box.fill("")
    box.type("Invoice ")
    box.type("{")
    ok(pg.locator("#picker").is_visible(), "typing { opens the list of fields")
    box.type("num")
    ok(pg.locator("#picker li").all_inner_texts()[0].startswith("number"), "typing narrows it")
    box.press("Enter")
    ok(box.input_value() == "Invoice {number}", "Enter puts {number} in the text: " + box.input_value())
    pg.wait_for_timeout(600)
    ok('"Invoice " + $F{number}' in tpl(), "and the template has \"Invoice \" + $F{number}")
    pg.locator(".insert-btn").click()
    pg.locator("#picker li", has_text="page number").click()
    ok(box.input_value() == "Invoice {number}$V{PAGE_NUMBER}", "Insert a field adds a value where the caret is")
    box.fill("Invoice {number}")

    # A static text that gets a field becomes a field.
    pg.locator('[data-select-band="title"]').click()
    pg.locator('#parts button[data-part="staticText"]').click()
    ok(pg.evaluate("document.activeElement.id") == "prop-text", "a new Text part puts the caret in its Text box")
    pg.keyboard.type("Hello {customer}")
    pg.wait_for_timeout(600)
    jr = tpl()
    ok('"Hello " + $F{customer}' in jr, "a Text part with {customer} becomes a text field")
    ok(pg.locator("#props-h").inner_text() == "Text with fields", "and the panel says so")

    # 5. Undo and redo, with the buttons and the keyboard.
    pg.get_by_role("button", name="Undo (Ctrl+Z)").click()
    ok('"Hello " + $F{customer}' not in tpl(), "Undo takes the last change back")
    pg.get_by_role("button", name="Redo (Ctrl+Y)").click()
    ok('"Hello " + $F{customer}' in tpl(), "Redo does it again")
    el = pg.locator('[data-band-key="title"] .el', has=pg.locator(".pill", has_text="customer")).first
    el.focus()
    def title_el():
        t = pg.evaluate("designer.tree()")
        title = next(c for c in t["children"] if c["tag"] == "title")
        for e in title["children"]:
            if any("Hello" in (k.get("text") or "") for k in e["children"]):
                return dict(e["attrs"])
    a0 = title_el()
    pg.keyboard.press("ArrowRight")
    pg.keyboard.press("ArrowRight")
    pg.keyboard.press("Shift+ArrowDown")
    a1 = title_el()
    ok(int(a1["x"]) == int(a0["x"]) + 10 and int(a1["height"]) == int(a0["height"]) + 5, f"arrow keys move and resize ({a0['x']},{a0['height']} -> {a1['x']},{a1['height']})")
    pg.keyboard.press("Delete")
    ok(title_el() is None, "Delete removes it")
    pg.keyboard.press("Control+z")
    ok(title_el() is not None, "Ctrl+Z brings it back")
    pg.keyboard.press("Control+y")
    ok(title_el() is None, "Ctrl+Y removes it again")
    pg.keyboard.press("Control+z")

    # 6. Save .ferro and .jrxml; open each again: the same template comes back.
    jr_now = tpl()
    pg.get_by_text("File", exact=True).click()
    ferro_path = download(pg, lambda: pg.get_by_role("button", name="Save template (.ferro)").click())
    ferro = open(ferro_path, encoding="utf-8").read()
    ok(ferro.startswith("report Invoices") and '"Invoice " + $F{number}' in ferro and '"Hello " + $F{customer}' in ferro, f"saved {os.path.basename(ferro_path)}")
    pg.get_by_text("File", exact=True).click()
    jrxml_path = download(pg, lambda: pg.get_by_role("button", name="Save for JasperReports (.jrxml)").click())
    saved_jr = open(jrxml_path, encoding="utf-8").read()
    ok(saved_jr == jr_now and "<![CDATA[\"Invoice \" + $F{number}]]>" in saved_jr, f"saved {os.path.basename(jrxml_path)}")
    for path in (ferro_path, jrxml_path):
        pg.get_by_text("File", exact=True).click()
        pg.get_by_role("button", name="Blank report").click()
        pg.wait_for_timeout(200)
        c0 = count()
        pg.locator("#open-file").set_input_files(path)
        wait_preview(c0)
        ok(canonical(tpl()) == canonical(jr_now), f"opening the saved {os.path.splitext(path)[1]} gives the same JRXML")
    ok(pg.locator('[data-band-key="pageFooter"] .pill', has_text="number").count() == 1, "and shows it on the page")
    pg.locator("#open-file").set_input_files(os.path.join(ROOT, "examples/invoices.json"))
    pg.wait_for_timeout(800)
    ok(pg.inner_text("#data-msg").startswith("3 rows"), "data opened from a JSON file")

    # 7. Downloads: PDF from the main button, Excel and Word from its menu.
    pdf = download(pg, lambda: pg.get_by_role("button", name="Download PDF").click())
    ok(open(pdf, "rb").read(5) == b"%PDF-", f"Download PDF gives {os.path.basename(pdf)}")
    for fmt, label in (("xlsx", "Excel (.xlsx)"), ("docx", "Word (.docx)")):
        pg.locator("#download-menu > summary").click()
        path = download(pg, lambda: pg.get_by_role("button", name=label).click())
        ok(open(path, "rb").read(2) == b"PK" and path.endswith(fmt), f"downloads {os.path.basename(path)}")

    # The preview tab shows the PDF.
    pg.get_by_role("tab", name="Preview").click()
    ok(pg.locator("#preview").is_visible() and not pg.locator("#canvas-stage").is_visible(), "the Preview tab shows the PDF in place of the page")
    ok("up to date" in pg.inner_text("#preview-msg"), "and says it is up to date")
    pg.get_by_role("tab", name="Design").click()

    # 8. Formulas: shown under Advanced, saved as they were.
    fx = os.path.join(ROOT, "fixtures/06-expressions")
    original = open(os.path.join(fx, "report.jrxml"), encoding="utf-8").read()
    c0 = count()
    pg.locator("#open-file").set_input_files([os.path.join(fx, "report.jrxml"), os.path.join(fx, "data.json")])
    wait_preview(c0)
    pg.wait_for_timeout(300)
    formula = "$F{label}.length() > 12 ? $F{label}.substring(0, 12) + \"~\" : $F{label}.toLowerCase()"
    pg.locator(".el", has=pg.locator(".code", has_text="length()")).first.click()
    ok(pg.locator("#prop-text").count() == 0 and "worked out with a formula" in pg.inner_text(".formula-note"), "a formula is not put in the Text box")
    ok(pg.locator('details[data-sec="adv"]').get_attribute("open") is not None and pg.input_value("#prop-expr") == formula, "it is shown under Advanced, as written")
    shot(pg, "formula")
    simple = pg.locator(".el", has=pg.locator(".pill", has_text="PREFIX"))
    ok(simple.count() == 1 and simple.locator(".fx").count() == 1, "a text joined with values and arithmetic in brackets stays a formula")
    pg.get_by_text("File", exact=True).click()
    saved = open(download(pg, lambda: pg.get_by_role("button", name="Save for JasperReports (.jrxml)").click()), encoding="utf-8").read()
    missing = [e for e in expressions(original) if e not in expressions(saved)]
    ok(not missing, f"every expression of the template is saved unchanged ({len(expressions(original))}): {missing[:3]}")

    # 9. A blank report: data, a field on the rows, "Total: {amount}".
    pg.get_by_text("File", exact=True).click()
    pg.get_by_role("button", name="Blank report").click()
    pg.wait_for_timeout(300)
    pg.locator("#data-details > summary").click()
    pg.locator("#data").fill(json.dumps([{"name": "Ana", "joined": "2024-03-01", "amount": 1200.5, "active": True}, {"name": "Luis", "joined": "2023-11-15", "amount": 990, "active": False}]))
    pg.wait_for_timeout(800)
    types = pg.locator("#fields .field-btn .type").all_inner_texts()
    ok(types == ["Text", "Date", "Number", "Yes or no"], f"field types in plain words: {types}")
    detail = pg.locator('.band-strip[data-band-key="detail:0"]')
    pg.locator(".field-btn", has_text="amount").first.drag_to(detail, target_position={"x": 40, "y": 8})
    pg.wait_for_timeout(300)
    ok("Amount" in tpl() and 'pattern="#,##0.00"' in tpl(), "a number on the rows gets a column title and a format")
    c0 = count()
    pg.locator("#prop-text").fill("Total: {amount}")
    wait_preview(c0)
    pg.get_by_text("File", exact=True).click()
    saved = open(download(pg, lambda: pg.get_by_role("button", name="Save for JasperReports (.jrxml)").click()), encoding="utf-8").read()
    ok('<expression><![CDATA["Total: " + $F{amount}]]></expression>' in saved, "Total: {amount} is saved as \"Total: \" + $F{amount}")
    pg.get_by_label("Number or date format").select_option("$#,##0.00")
    pg.wait_for_timeout(300)
    ok('pattern="$#,##0.00"' in tpl(), "a number format chosen by its example")
    if pg.locator('details[data-sec="adv"]').get_attribute("open") is None:
        pg.locator('details[data-sec="adv"] > summary').click()
    c0 = count()
    pg.get_by_label("Show only when").select_option("$F{active}")
    wait_preview(c0)
    jr = tpl()
    ok("<printWhenExpression><![CDATA[$F{active}]]></printWhenExpression>" in jr and '<field name="active" class="java.lang.Boolean"/>' in jr, "Show only when “active” is yes (and active is declared)")
    ok(not pg.locator("#stage-problem").is_visible(), "and the report is made")

    # Problems are said in plain words, with the engine's own words folded away.
    c0 = count()
    pg.locator("#prop-expr").fill("$F{amount} *")
    pg.wait_for_timeout(900)
    banner = pg.locator("#stage-problem")
    ok(banner.is_visible() and "A formula is not written correctly" in banner.locator(".problem-title").inner_text(), "a broken formula is explained in plain words: " + banner.inner_text().split("\n")[0])
    ok(not banner.locator("pre").is_visible() and "cannot parse expression" in banner.locator("pre").text_content(), "the engine's message is under Technical details")
    banner.locator("summary").click()
    ok(banner.locator("pre").is_visible(), "which opens")
    ok(pg.locator("#tab-alert").is_visible(), "the Preview tab is marked")
    shot(pg, "problem")
    pg.get_by_role("button", name="Undo (Ctrl+Z)").click()
    wait_preview(c0)
    ok(not banner.is_visible(), "undoing it takes the message away")
    pg.locator("#data").fill('[{"name": "Ana",}]')
    pg.wait_for_timeout(700)
    ok("mistake near line 1" in pg.inner_text("#data-msg"), "a mistake in the sample data says where: " + pg.inner_text("#data-msg").split("\n")[0])
    pg.context.close()

    # 10. Groups: rows put together by a field, with an area before and after each group.
    SALES = [("North", "Santiago", "2026-01-05", 120.5, "A-1001"), ("North", "Santiago", "2026-01-09", 80, "A-1002"), ("North", "Moca", "2026-02-02", 45, "A-1003"),
             ("South", "Bani", "2026-02-11", 300, "B-2001"), ("South", "Bani", "2026-03-01", 12, "B-2002")]
    pg = new_page()
    count, wait_preview = helpers(pg)
    def with_sales(pg):
        pg.goto(BASE + "?start=blank")
        pg.wait_for_function("Number(document.body.dataset.previewCount || 0) > 0", timeout=20000)
        pg.locator("#data-details > summary").click()
        pg.locator("#data").fill(json.dumps([dict(zip(("region", "city", "date", "amount", "sku"), r)) for r in SALES]))
        pg.wait_for_timeout(700)
        pg.locator("#data-details > summary").click()
        for name in ("city", "amount", "sku"):
            pg.locator('[data-select-band="detail:0"]').click()
            pg.locator(".field-btn", has_text=name).first.click()
        pg.keyboard.press("Escape")
    # The text the report prints, made by the same engine as the preview.
    printed = lambda pg: pg.evaluate("""async () => new TextDecoder().decode((await import("../pkg/ferroreport.js")).render(designer.template(), designer.rows(), {}, { format: "csv" }))""")
    groups = lambda: re.findall(r"<group name=\"([^\"]*)\"([^>]*)>\s*<expression><!\[CDATA\[(.*?)\]\]>", tpl())
    undo_button = pg.get_by_role("button", name="Undo (Ctrl+Z)")
    redo_button = pg.get_by_role("button", name="Redo (Ctrl+Y)")
    with_sales(pg)
    ok("sorted" in pg.inner_text('[data-sec="groups"]'), "the page's panel has the groups, and says the rows must come sorted")
    no_groups = tpl()
    c0 = count()
    pg.get_by_label("Add a group by").select_option(label="region")
    pg.locator("#add-group").click()
    wait_preview(c0)
    jr = tpl()
    ok(re.search(r'<group name="region">\s*<expression><!\[CDATA\[\$F\{region\}\]\]></expression>\s*<groupHeader>\s*<band height="24">\s*<element kind="textField"[^>]*>\s*<expression><!\[CDATA\[\$F\{region\}\]\]></expression>\s*</element>\s*</band>\s*</groupHeader>\s*<groupFooter>\s*<band height="0"/>\s*</groupFooter>\s*</group>', jr), "a group by a field, with the field in its start")
    ok(jr.index("</group>") < jr.index("<title") and '<field name="region" class="java.lang.String"/>' in jr[:jr.index("<group ")], "in its place in the template, with the field declared")
    ok(pg.inner_text("#props-h") == "Start of each region" and pg.locator('.band-strip b', has_text="End of each region").count() == 1, "its areas are on the page, and its start is selected")
    text = printed(pg)
    ok(text.count("North") == 1 and text.count("South") == 1 and text.index("North") < text.index("A-1001") < text.index("South") < text.index("B-2001"), "each value is printed once, before its rows")
    pg.get_by_label("Start each one on a new page").check()
    pg.get_by_label("Print its start again on every page").check()
    pg.get_by_label("Keep each one on one page if it fits").check()
    pg.get_by_label("Room it needs to start (points)").fill("60")
    ok(groups() == [("region", ' startNewPage="true" reprintHeaderOnEachPage="true" keepTogether="true" minHeightToStartNewPage="60"', "$F{region}")], f"its settings, as JasperReports 7 writes them: {groups()}")
    ok(re.search(r"group region startNewPage reprintHeaderOnEachPage keepTogether minHeightToStartNewPage=60 : \$F\{region\}\n    groupHeader 24\n", tpl("ferro")), "and in .ferro")
    for _ in range(4):
        undo_button.click()
    ok(groups() == [("region", "", "$F{region}")], "each one is a step of undo")
    # What it groups by: the name and the title in its start follow.
    pg.get_by_label("Group the rows by").select_option(label="city")
    ok(groups() == [("city", "", "$F{city}")] and "$F{region}" not in tpl() and pg.inner_text("#props-h") == "Start of each city", "grouping by another field changes its name and its title too")
    pg.keyboard.press("Tab")
    name = pg.get_by_label("Name", exact=True)
    name.fill("Town")
    name.press("Enter")
    ok(groups()[0][0] == "Town" and pg.inner_text("#props-h") == "Start of each Town", "it can have another name")
    # A second group, by month, goes inside; then it goes out.
    pg.get_by_label("Add a group by").select_option(label="date, by month")
    pg.locator("#add-group").click()
    ok([g[0] for g in groups()] == ["Town", "month"] and "SimpleDateFormat(\"yyyy-MM\")" in groups()[1][2], "a group by the month of a date goes inside the first")
    ok("January 2026" in printed(pg) and pg.locator(".band-label b, .band-strip b").all_inner_texts()[3:8] == ["Start of each Town", "Start of each month", "Each row of your data", "End of each month", "End of each Town"], "nested on the page as they print")
    shot(pg, "groups")
    pg.get_by_role("button", name="Move month up").click()
    ok([g[0] for g in groups()] == ["month", "Town"] and pg.evaluate("document.activeElement.getAttribute('aria-label')") == "Move month down", "moved up, it is the outer one (and the keyboard stays on it)")
    pg.keyboard.press("Enter")
    ok([g[0] for g in groups()] == ["Town", "month"], "moved down from the keyboard, the inner one")
    # A name that is taken is refused.
    name = pg.get_by_label("Name", exact=True)
    name.fill("Town")
    name.press("Enter")
    ok([g[0] for g in groups()] == ["Town", "month"] and name.input_value() == "month" and "already has a group" in pg.inner_text(".toast"), "two groups cannot have one name")
    # Removing asks when it has parts; undo brings it all back.
    two = tpl()
    pg.get_by_role("button", name="Remove this group").click()
    ask = pg.locator("#ask")
    ok(ask.is_visible() and "Remove the group “month”?" in ask.inner_text() and "The part in its start" in ask.inner_text(), "removing a group with parts asks first")
    ask.get_by_role("button", name="Cancel").click()
    ok(tpl() == two, "Cancel leaves it")
    pg.get_by_role("button", name="Remove this group").click()
    ask.get_by_role("button", name="Remove this group").click()
    pg.wait_for_timeout(300)  # the dialog answers after it closes
    ok([g[0] for g in groups()] == ["Town"], "then it is gone")
    undo_button.click()
    ok(tpl() == two, "undo brings it back, in one step")
    redo_button.click()
    ok([g[0] for g in groups()] == ["Town"], "redo takes it away again")
    for _ in range(12):
        if undo_button.is_enabled() and tpl() != no_groups:
            undo_button.click()
    ok(tpl() == no_groups, "and undo goes back to no groups")

    # Removing a group that totals start over with leaves nothing that names it.
    c0 = count()
    pg.locator("#open-file").set_input_files([os.path.join(ROOT, "fixtures/03-grouped-sales", f) for f in ("report.jrxml", "data.json")])
    wait_preview(c0)
    names = [g[0] for g in groups()]
    ok("region" in names, f"a template with groups opens: {names}")
    pg.locator('[data-select-band^="gh:"]').first.click()
    first = groups()[0][0]
    pg.get_by_role("button", name="Remove this group").click()
    print("    ", " / ".join(ask.inner_text().split("\n")[:3]))
    ask.get_by_role("button", name="Remove this group").click()
    c0 = count()
    pg.wait_for_timeout(700)
    jr = tpl()
    ok(f'Group="{first}"' not in jr and f"{first}_COUNT" not in jr and not pg.locator("#stage-problem").is_visible(), "removing it leaves nothing that names it, and the report is made")

    # 11. Several parts at once.
    with_sales(pg)
    where = lambda band="columnHeader": [tuple(int(v) for v in m) for m in re.findall(r'<element kind="\w+"[^>]*? x="(\d+)" y="(\d+)" width="(\d+)" height="(\d+)"', re.search(rf"<{band}[^>]*>(.*?)</{band}>", tpl(), re.S).group(1))]
    heads = pg.locator('.band[data-band-key="columnHeader"] > .el')
    selected = pg.locator(".el.selected")
    before = where()
    ok(before == [(0, 0, 140, 20), (140, 0, 90, 20), (230, 0, 140, 20)], f"three column titles in a row: {before}")
    heads.nth(0).click()
    heads.nth(1).click(modifiers=["Shift"])
    ok(selected.count() == 2 and pg.inner_text("#props-h") == "2 parts selected", "Shift + click adds a part to the selection")
    ok(pg.locator(".handle").count() == 0 and heads.nth(1).get_attribute("aria-pressed") == "true" and pg.text_content("#announce") == "2 selected", "which screen readers are told")
    pg.get_by_role("button", name="Align left edges").click()
    ok([g[0] for g in where()] == [0, 0, 230], "Align left edges lines them up")
    undo_button.click()
    ok(where() == before and selected.count() == 2, "in one step of undo, and they stay selected")
    pg.get_by_role("button", name="Same width as the first one selected").click()
    ok([g[2] for g in where()] == [140, 140, 140], "the same width as the first one selected")
    undo_button.click()
    heads.nth(2).click(modifiers=["Control"])
    ok(selected.count() == 3, "Ctrl + click too")
    heads.nth(1).click(modifiers=["Control"])
    ok(selected.count() == 2 and "selected" not in heads.nth(1).get_attribute("class"), "and takes one out")
    ok(pg.get_by_role("button", name="Same space between them, across").is_disabled(), "spacing needs three")
    pg.locator('.band[data-band-key="detail:0"] > .el').first.click(modifiers=["Shift"])
    ok(selected.count() == 2 and "Only parts of the same area" in pg.inner_text(".toast"), "a part of another area is not added, and it says why")
    # A rectangle drawn on empty paper.
    band = pg.locator('.band[data-band-key="columnHeader"]').bounding_box()
    pg.mouse.move(band["x"] + band["width"] - 20, band["y"] + 4)
    pg.mouse.down()
    pg.mouse.move(band["x"] + band["width"] * .3, band["y"] + 14, steps=5)
    ok(pg.locator(".rubber").is_visible() and pg.locator(".el.touched").count() == 2, "dragging on empty paper draws a rectangle, and shows what it touches")
    shot(pg, "rubber-band")
    pg.mouse.up()
    ok(selected.count() == 2 and "selected" not in heads.nth(0).get_attribute("class"), "which selects the parts it touched")
    # They move together, by the mouse and by the keyboard.
    box = heads.nth(1).bounding_box()
    scale = box["width"] / 90
    pg.mouse.move(box["x"] + 20, box["y"] + 5)
    pg.mouse.down()
    pg.mouse.move(box["x"] + 20 + 30 * scale, box["y"] + 5, steps=5)
    pg.mouse.up()
    ok([g[0] for g in where()] == [0, 170, 260], f"dragging one of them moves both: {where()}")
    undo_button.click()
    ok(where() == before, "in one step of undo")
    heads.nth(1).focus()
    pg.keyboard.press("ArrowRight")
    pg.keyboard.press("ArrowRight")
    ok([g[0] for g in where()] == [0, 150, 240], "the arrow keys move both")
    undo_button.click()
    heads.nth(1).focus()
    for _ in range(60):
        pg.keyboard.press("ArrowRight")
    ok(where()[1:] == [(325, 0, 90, 20), (415, 0, 140, 20)], f"up to the edge of the page, keeping their distance: {where()}")
    undo_button.click()
    ok(where() == before, "all of it one step of undo")
    # Moved to another area together.
    title = pg.locator('.band-strip[data-band-key="title"]').bounding_box()
    box = heads.nth(1).bounding_box()
    pg.mouse.move(box["x"] + 20, box["y"] + 5)
    pg.mouse.down()
    pg.mouse.move(box["x"] + 20, title["y"] + 8, steps=8)
    pg.mouse.up()
    ok(len(where()) == 1 and [g[::2] for g in where("title")] == [(140, 90), (230, 140)] and selected.count() == 2, f"dropped on another area, both go there: {where('title')}")
    undo_button.click()
    # A plain click on one of them selects it alone.
    heads.nth(1).click()
    ok(selected.count() == 1 and pg.locator(".handle").count() == 8, "a click without Shift selects one again")
    # Without a mouse: Space adds, Tab goes on, Ctrl + A is all of them.
    pg.keyboard.press("Escape")
    heads.nth(0).focus()
    pg.keyboard.press("Space")
    ok("press Space" in pg.text_content("#announce"), "Space on a part starts adding others")
    pg.keyboard.press("Tab")
    pg.keyboard.press("Tab")
    ok(selected.count() == 1 and pg.evaluate("document.activeElement.matches('.el:not(.selected)')"), "Tab goes to another part and leaves the selection")
    pg.keyboard.press("Space")
    ok(selected.count() == 2 and pg.evaluate("document.activeElement.matches('.el.selected')"), "Space adds it")
    pg.keyboard.press("Enter")
    ok(pg.evaluate("document.activeElement.dataset.arrange") == "left", "Enter goes to the ways to arrange them")
    pg.keyboard.press("Enter")
    ok([g[0] for g in where()] == [0, 140, 0], "which work from the keyboard")
    undo_button.click()
    heads.nth(0).focus()
    pg.keyboard.press("Control+Shift+ArrowRight")
    ok([g[0] for g in where()] == [230, 140, 230], "Ctrl + Shift + right arrow aligns right edges")
    undo_button.click()
    pg.keyboard.press("Escape")
    pg.locator('[data-select-band="columnHeader"]').focus()
    pg.keyboard.press("Enter")
    pg.keyboard.press("Control+a")
    ok(selected.count() == 3 and pg.inner_text("#props-sub") == "Column titles", "Ctrl + A selects every part of the area")
    shot(pg, "several")
    pg.keyboard.press("Shift+ArrowRight")
    ok([g[2] for g in where()] == [145, 95, 145], "Shift + arrow makes them all wider")
    undo_button.click()
    heads.nth(1).click()
    for _ in range(4):
        pg.keyboard.press("ArrowRight")
    heads.nth(1).press("Control+a")
    pg.get_by_role("button", name="Same space between them, across").click()
    ok([g[0] for g in where()] == [0, 140, 230], f"the same space between them: {where()}")
    undo_button.click()
    ok([g[0] for g in where()] == [0, 160, 230], "one step of undo")
    undo_button.click()
    ok(where() == before, "and another one for the move")
    pg.get_by_role("button", name="Same space between them, across").click()
    ok(where() == before and undo_button.is_enabled() and redo_button.is_enabled(), "spacing what is evenly spaced changes nothing, not even redo")
    pg.keyboard.press("Escape")
    # Duplicate, copy, paste, delete.
    heads.nth(0).focus()
    pg.keyboard.press("Control+d")
    ok(where()[3:] == [(10, 10, 140, 20), (150, 10, 90, 20), (240, 10, 140, 20)] and selected.count() == 3, "Ctrl + D duplicates them all, with their distances")
    pg.keyboard.press("Delete")
    ok(where() == before and "3 parts removed" in pg.inner_text(".toast"), "Delete removes them all")
    undo_button.click()
    ok(len(where()) == 6, "and one undo brings them back")
    undo_button.click()
    heads.nth(0).click()
    heads.nth(1).click(modifiers=["Shift"])
    pg.keyboard.press("Control+c")
    pg.locator('[data-select-band="pageHeader"]').click()
    pg.keyboard.press("Control+v")
    ok(where("pageHeader") == before[:2] and selected.count() == 2, "copied and pasted into another area, in the same place")
    pg.keyboard.press("Control+v")
    ok(len(where("pageHeader")) == 4, "and again")
    undo_button.click()
    undo_button.click()
    ok("<pageHeader" not in tpl() or "<element" not in re.search(r"<pageHeader[^>]*?(/>|>.*?</pageHeader>)", tpl(), re.S).group(0), "one undo for each")

    # 12. Barcodes: a QR code of a field, other types, .ferro and back.
    c0 = count()
    pg.locator('[data-select-band="detail:0"]').click()
    pg.locator('#parts button[data-part="qr"]').click()
    ok(pg.locator("#picker").is_visible() and pg.inner_text("#props-h") == "QR code", "a new QR code asks which field it holds")
    pg.locator("#picker li", has_text="sku").click()
    wait_preview(c0)
    qr = r'<element kind="component" x="\d+" y="\d+" width="80" height="80">\s*<component kind="barcode4j:QRCode" errorCorrectionLevel="M">\s*<codeExpression><!\[CDATA\[\$F\{sku\}\]\]></codeExpression>\s*</component>\s*</element>'
    ok(re.search(qr, tpl()), "it is saved as JasperReports 7 writes it")
    ok(not pg.locator("#stage-problem").is_visible(), "and the report is made")
    drawn = pg.locator(".el.barcode img")
    ok(drawn.count() == 1 and drawn.evaluate("i => i.decode().then(() => i.naturalWidth)") == 80, "the page shows the QR code of the first row")
    first = drawn.get_attribute("src")
    pg.locator("#prop-text").fill("https://example.com/{sku}")
    ok('"https://example.com/" + $F{sku}' in tpl() and drawn.get_attribute("src") != first, "words and fields, and the picture follows")
    pg.get_by_label("Damage it can stand").select_option("H")
    ok('errorCorrectionLevel="H"' in tpl(), "how much damage it stands")
    shot(pg, "qr")
    pg.get_by_label("Type", exact=True).select_option("Code128")
    pg.get_by_label("Its text").select_option("none")
    ok(re.search(r'<component kind="barcode4j:Code128" textPosition="none">\s*<codeExpression>', tpl()), "another type keeps the value and drops what it does not have")
    undo_button.click()
    undo_button.click()
    ok('kind="barcode4j:QRCode" errorCorrectionLevel="H"' in tpl(), "undo goes back to the QR code")
    redo_button.click()
    # A barcode of its own: its sample value is one every type can draw.
    pg.locator('[data-select-band="title"]').click()
    pg.locator('#parts button[data-part="barcode"]').click()
    pg.keyboard.press("Escape")
    kinds = pg.get_by_label("Type", exact=True).locator("option").evaluate_all("l => l.map((o) => o.value)")
    for kind in kinds:
        pg.get_by_label("Type", exact=True).select_option(kind)
        ok(pg.locator(".el.selected.barcode img").count() == 1, f"draws {kind}")
    pg.get_by_label("Type", exact=True).select_option("EAN13")
    c0 = count()
    pg.locator("#prop-text").fill("abc")
    pg.wait_for_function("!document.getElementById('stage-problem').hidden")
    ok("“abc” cannot be written as this type of barcode" in pg.inner_text("#stage-problem") and pg.locator(".el.selected.barcode.sketch").count() == 1, "a value the type cannot hold is explained, and the page shows a sketch")
    pg.locator("#prop-text").fill("750103131130")
    wait_preview(c0)
    ok(not pg.locator("#stage-problem").is_visible(), "until it is put right")
    jr_now = tpl()
    pg.get_by_text("File", exact=True).click()
    path = download(pg, lambda: pg.get_by_role("button", name="Save template (.ferro)").click())
    ok("barcode4j:EAN13" in open(path, encoding="utf-8").read(), "saved as .ferro")
    pg.locator("#open-file").set_input_files(path)
    pg.wait_for_timeout(700)
    ok(canonical(tpl()) == canonical(jr_now) and pg.locator(".el.barcode").count() == 2, "and opened again, it is the same")
    pg.locator(".el.barcode").first.click()
    ok(pg.get_by_label("Type", exact=True).input_value() == "EAN13" and pg.input_value("#prop-text") == "750103131130", "with its settings to change")
    pg.context.close()

    # 13. 1366 × 768, and Spanish.
    pg = new_page(1366, 768)
    count, wait_preview = helpers(pg)
    pg.goto(BASE + "?start=invoice")
    wait_preview(0)
    pg.wait_for_timeout(500)
    zoom = int(pg.inner_text("#zoom-label").rstrip("%"))
    ok(zoom >= 75, f"at 1366 × 768 the page fits the width ({zoom}%)")
    shot(pg, "en-1366")
    side = pg.locator(".side.left").bounding_box()
    bottoms = [b.bounding_box()["y"] + b.bounding_box()["height"] for b in pg.locator("#parts button").all()]
    ok(len(bottoms) == 10 and max(bottoms) <= side["y"] + side["height"] and pg.evaluate("document.querySelector('.side.left').scrollTop") == 0, "every part to add is in sight without scrolling")
    ok(pg.locator("#data-upload-btn").is_visible() and pg.locator("#data-details > summary").is_visible(), "and so are Upload data file and Edit sample data")

    # Tab goes from a band's name to the parts on it, from the top of the page down.
    pg.locator('[data-select-band="title"]').focus()
    pg.keyboard.press("Tab")
    ok(pg.evaluate("document.activeElement.closest('[data-band-key]')?.dataset.bandKey") == "title" and pg.evaluate("document.activeElement.classList.contains('el')"), "Tab from the title's name goes to the title's text")
    pg.keyboard.press("Tab")
    ok(pg.evaluate("document.activeElement.dataset.selectBand") == "pageHeader", "then to the next band, Top of every page")
    pg.keyboard.press("Tab")
    pg.keyboard.press("Tab")
    pg.keyboard.press("Tab")
    ok(pg.evaluate("document.activeElement.closest('[data-band-key]')?.dataset.bandKey") == "detail:0", "then Column titles, the rows' name, and the parts of the rows")
    pg.keyboard.press("Escape")
    pg.locator("#file-menu > summary").click()
    pg.get_by_role("button", name="Invoice example").click()
    pg.wait_for_timeout(300)
    ok(pg.locator(".toast.show").count() == 1, "a message is on screen")
    pg.get_by_role("button", name="Español").click()
    pg.wait_for_timeout(300)
    ok(pg.locator(".toast.show").count() == 0, "switching the language takes it away")
    ok(pg.get_by_role("tab", name="Diseño").is_visible() and pg.locator(".band-label b, .band-strip b").all_inner_texts()[3] == "Cada fila de tus datos", "the interface is in Spanish")
    ok(pg.get_by_role("button", name="Descargar PDF").is_visible() and pg.inner_text("#data-h") == "Tus datos", "every part of it")
    shot(pg, "es-1366")
    pg.reload()
    wait_preview(0)
    ok(pg.evaluate("designer.lang()") == "es" and pg.inner_text("#props-h") == "Página", "and it stays Spanish after a reload")
    pg.locator('[data-band-key="detail:0"] .el', has=pg.locator(".pill", has_text="number")).first.click()
    ok(pg.locator(".psec h3").first.inner_text() == "Texto", "the panel too")
    shot(pg, "es-text-editor")
    pg.context.close()

    # 14. A phone: the page on top, one panel under it, and several parts without a keyboard.
    pg = new_page(390, 844)
    count, wait_preview = helpers(pg)
    pg.goto(BASE + "?start=employees")
    wait_preview(0)
    pg.wait_for_timeout(300)
    page_box = pg.locator(".page").bounding_box()
    ok(page_box["x"] >= 0 and page_box["x"] + page_box["width"] <= 390 and page_box["width"] > 220 and pg.evaluate("document.documentElement.scrollWidth") <= 390, "at 390 wide the whole page is in sight")
    ok(pg.locator("#parts").is_visible() and not pg.locator("#props").is_visible(), "with what can be added under it")
    shot(pg, "phone")
    pg.locator('[data-band-key="detail:0"] > .el').first.click()
    ok(pg.locator("#prop-text").is_visible() and not pg.locator("#parts").is_visible(), "a tap on a part shows what can be changed")
    pg.get_by_role("button", name="Select several").click()
    pg.locator('[data-band-key="detail:0"] > .el').nth(1).click()
    ok(pg.locator(".el.selected").count() == 2 and pg.locator("[data-arrange]").first.is_visible(), "Select several adds the parts tapped after it")
    shot(pg, "phone-several")
    pg.context.close()

    ok(not errors, "no errors in the console: " + "; ".join(errors))
    browser.close()

server.shutdown()
print(f"all good ({time.time() - started:.0f} s)")
