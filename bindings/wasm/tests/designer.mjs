// Tests of the designer's model (site/designer/model.js) with the built engine:
// node bindings/wasm/tests/designer.mjs (after build.sh)
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import assert from "node:assert/strict";
import {
  fromWire, toWire, bands, detectFields, sampleRows, ensureField, insertOrdered, make, child, kids, blankReport,
  newElement, setMainText, readBorders, writeBorders, effectiveStyle, pageInfo, setPage, sampleFor, declaredFields,
  groupExpression, groupParts, groupName, addGroup, renameGroup, moveGroup, removeGroup, alignPlaces, distributePlaces,
  BARCODES, barcodeOf, newBarcode, setBarcodeKind, mainExpression,
} from "../../../site/designer/model.js";

const require = createRequire(import.meta.url);
const engine = require("../pkg");
const examples = new URL("../../../examples/", import.meta.url);
const read = (f) => readFileSync(new URL(f, examples), "utf8");

// Types of fields, from a sample of data.
const rows = sampleRows(JSON.parse(read("invoices.json")));
const fields = detectFields(rows);
assert.deepEqual(fields.map((f) => [f.name, f.type]), [["number", "Text"], ["customer", "Text"], ["overdue", "Yes/no"], ["lines", "List"]]);
assert.deepEqual(fields[3].fields.map((f) => [f.name, f.type, f.class]), [
  ["product", "Text", "java.lang.String"], ["qty", "Whole number", "java.lang.Integer"], ["price", "Number", "java.lang.Double"]]);
assert.deepEqual(detectFields([{ a: 1 }, { a: 2.5 }, { a: null, d: "2026-01-05" }]).map((f) => f.type), ["Number", "Date"]);
assert.equal(sampleRows({ rows: [{ a: 1 }] }).length, 1);
assert.equal(sampleRows({ a: 1, b: 2 }).length, 1);

// An example opened, changed and written back, by the engine.
const tree = fromWire(engine.toTree(read("invoices.ferro"), { resources: { "parts.ferro": read("parts.ferro") } }));
const list = bands(tree);
assert.deepEqual(list.map((b) => b.label), ["Title", "Page header", "Column header", "Detail", "Column footer", "Page footer", "Summary"]);
assert.equal(list.find((b) => b.kind === "detail").node.attrs.height, "62");
const footer = list.find((b) => b.key === "pageFooter");
assert.equal(footer.node, null);
const node = footer.create();
node.attrs.height = "20";
const el = newElement("textField", 0, 0, 100, 20, { bold: "true" });
setMainText(el, "$F{customer}");
node.children.push(el);
writeBorders(el, { width: 1, color: "#FF0000", style: "Solid", sides: { top: true, left: false, bottom: true, right: false } });
assert.deepEqual(readBorders(el).sides, { top: true, left: false, bottom: true, right: false });
ensureField(tree, "extra", "java.lang.String", true);
const jrxml = engine.fromTree(toWire(tree));
assert.ok(/<pageFooter height="20">\s*<element kind="textField" x="0" y="0" width="100" height="20" bold="true">/.test(jrxml), jrxml);
assert.ok(jrxml.includes('<topPen lineWidth="1" lineColor="#FF0000"/>'), jrxml);
// JRXML's order: the new field among the fields, the page footer after the detail.
assert.ok(jrxml.indexOf('name="extra"') > jrxml.indexOf('name="lines"') && jrxml.indexOf("<title") > jrxml.indexOf('name="extra"'));
assert.ok(jrxml.indexOf("<pageFooter") > jrxml.indexOf("</detail>"));
assert.equal(Buffer.from(engine.render(jrxml, rows).subarray(0, 5)).toString(), "%PDF-");
const ferro = engine.fromTree(toWire(tree), "ferro");
assert.ok(ferro.includes("pageFooter 20") && ferro.includes("$F{customer}"), ferro);

// Styles as an element shows them.
const title = child(tree, "title").children[0];
assert.equal(effectiveStyle(tree, title).fontSize, "16");
assert.equal(effectiveStyle(tree, el).fontName, "DejaVu Sans");

// Page settings keep the column between the margins.
setPage(tree, { width: 842, height: 595, margins: { left: 30, right: 30, top: 20, bottom: 20 } });
assert.deepEqual([pageInfo(tree).columnWidth, pageInfo(tree).landscape, tree.attrs.orientation], [782, true, "Landscape"]);

// A blank report renders, and made-up data covers a template's fields and lists.
const blank = blankReport("Blank");
assert.equal(Buffer.from(engine.render(engine.fromTree(toWire(blank)), []).subarray(0, 5)).toString(), "%PDF-");
const made = sampleFor(tree);
assert.equal(made.length, 3);
assert.ok(Array.isArray(made[0].lines) && made[0].lines.length === 2 && "price" in made[0].lines[0], JSON.stringify(made[0]));
assert.equal(Buffer.from(engine.render(jrxml, made).subarray(0, 5)).toString(), "%PDF-");

// insertOrdered puts parts where JRXML expects them.
const r = make("jasperReport", {}, [make("field", { name: "a" }), make("detail")]);
insertOrdered(r, make("title"));
insertOrdered(r, make("style", { name: "s" }));
assert.deepEqual(r.children.map((c) => c.tag), ["style", "field", "title", "detail"]);
assert.deepEqual(declaredFields(r).map((f) => f.name), ["a"]);
assert.equal(kids(r, "field").length, 1);

// Groups: added inside the ones there are, with bands of their own; a group without one has a place for it.
const grouped = () => fromWire(engine.toTree(`<jasperReport name="g" pageWidth="300" pageHeight="300" columnWidth="260" leftMargin="20" rightMargin="20" topMargin="20" bottomMargin="20">
  <dataset name="other"><field name="x"/><variable name="v" resetType="Group" class="java.lang.Integer" calculation="Count" resetGroup="city"><expression><![CDATA[$F{x}]]></expression></variable><group name="city"><expression><![CDATA[$F{x}]]></expression></group></dataset>
  <field name="city" class="java.lang.String"/><field name="amount" class="java.lang.Double"/>
  <variable name="shown" resetType="Group" class="java.lang.Double" calculation="Sum" resetGroup="city"><expression><![CDATA[$F{amount}]]></expression></variable>
  <variable name="base" resetType="Group" class="java.lang.Double" calculation="Sum" resetGroup="city"><expression><![CDATA[$F{amount}]]></expression></variable>
  <variable name="worked" resetType="Group" class="java.lang.Double" resetGroup="city"><expression><![CDATA[$V{base} * 2]]></expression></variable>
  <variable name="elsewhere" resetType="Group" class="java.lang.Double" calculation="Sum" resetGroup="city"><expression><![CDATA[$F{amount}]]></expression></variable>
  <variable name="cities" class="java.lang.Integer" calculation="Count" incrementType="Group" incrementGroup="city"><expression><![CDATA[$F{city}]]></expression></variable>
  <group name="city"><expression><![CDATA[$F{city}]]></expression>
    <groupFooter><band height="20">
      <element kind="textField" x="0" y="0" width="60" height="20"><expression><![CDATA[$V{shown}]]></expression></element>
      <element kind="textField" x="60" y="0" width="60" height="20"><expression><![CDATA[$V{worked}]]></expression></element>
      <element kind="textField" x="120" y="0" width="60" height="20"><expression><![CDATA[$V{elsewhere}]]></expression></element>
    </band></groupFooter></group>
  <detail><band height="20">
    <element kind="textField" x="0" y="0" width="60" height="20" evaluationTime="Group" evaluationGroup="city"><expression><![CDATA[$V{elsewhere}]]></expression></element>
    <element kind="textField" x="60" y="0" width="60" height="20"><expression><![CDATA[$V{city_COUNT}]]></expression></element>
    <element kind="staticText" x="120" y="0" width="60" height="20"><text><![CDATA[$V{city_COUNT}]]></text></element>
  </band></detail></jasperReport>`));
const data = [{ city: "Bani", amount: 1 }, { city: "Bani", amount: 2 }, { city: "Moca", amount: 5 }];
const csv = (t) => Buffer.from(engine.render(engine.fromTree(toWire(t)), data, {}, { format: "csv" })).toString();
const g1 = grouped();
const city = kids(g1, "group")[0];
assert.deepEqual(bands(g1).filter((b) => b.group).map((b) => [b.kind, b.group, !!b.node]), [["groupHeader", "city", false], ["groupFooter", "city", true]]);
const header = bands(g1).find((b) => b.kind === "groupHeader").create();
assert.deepEqual([header.attrs.height, city.children.map((c) => c.tag)], ["0", ["expression", "groupHeader", "groupFooter"]]);
assert.equal(groupName(g1, "city"), "city 2");
assert.equal(groupName(g1, "ci{t}y", city), "city");
const inner = addGroup(g1, groupName(g1, "amount"), "$F{amount}", [newElement("textField", 0, 0, 50, 20)]);
assert.deepEqual(kids(g1, "group").map((g) => g.attrs.name), ["city", "amount"]);
assert.ok(g1.children.indexOf(inner) < g1.children.findIndex((c) => c.tag === "detail"));
assert.equal(groupParts(inner).length, 1);
assert.deepEqual([moveGroup(g1, inner, -1), moveGroup(g1, inner, -1)], [true, false]);
assert.deepEqual(kids(g1, "group").map(groupExpression), ["$F{amount}", "$F{city}"]);
moveGroup(g1, inner, 1);
const before = csv(grouped());
// Renamed everywhere it is named, and only there: not in the texts, nor in the other dataset's own group.
const g2 = grouped();
renameGroup(g2, kids(g2, "group")[0], "town $&");
const renamed = engine.fromTree(toWire(g2));
assert.equal((renamed.match(/(resetGroup|incrementGroup|evaluationGroup)="town \$&amp;"/g) || []).length, 6, renamed);
assert.ok(renamed.includes("<expression><![CDATA[$V{town $&_COUNT}]]>") && renamed.includes("<text><![CDATA[$V{city_COUNT}]]>"), renamed);
assert.equal((renamed.match(/"city"/g) || []).length, 3, renamed); // the field, and the group of the dataset with its total
assert.equal(csv(g2), before);
// Removed with the totals only it showed; the ones used elsewhere go over the whole report.
const g3 = grouped();
assert.deepEqual(removeGroup(g3, kids(g3, "group")[0]), { parts: 3, removed: ["shown", "worked", "base"], kept: ["elsewhere"] });
const without = engine.fromTree(toWire(g3));
assert.ok(!/resetGroup="city"|incrementGroup|evaluationGroup|incrementType/.test(without.slice(without.indexOf("</dataset>"))), without);
assert.ok(without.includes('evaluationTime="Report"') && without.includes("$V{REPORT_COUNT}") && without.includes('resetGroup="city"'), without);
assert.deepEqual(csv(g3).trim().split(/\r?\n/).map((l) => l.split(",").slice(0, 2)), [["8.0", "1"], ["8.0", "2"], ["8.0", "3"]]);

// Arranging: edges, middles, and the same space between parts.
const places = [{ x: 10, y: 5, w: 20, h: 10 }, { x: 50, y: 0, w: 31, h: 20 }, { x: 35, y: 8, w: 5, h: 5 }];
const moved = (how) => alignPlaces(places, how).map((g) => (["left", "center", "right"].includes(how) ? g.x : g.y));
assert.deepEqual(["left", "center", "right", "top", "middle", "bottom"].map(moved), [[10, 10, 10], [36, 30, 43], [61, 50, 76], [0, 0, 0], [5, 0, 8], [10, 0, 15]]);
assert.deepEqual(distributePlaces(places, "x").map((g) => g.x), [10, 50, 38]);
assert.deepEqual(distributePlaces([{ x: 0, y: 0, w: 1, h: 10 }, { x: 0, y: 90, w: 1, h: 10 }, { x: 0, y: 12, w: 1, h: 10 }, { x: 0, y: 14, w: 1, h: 10 }], "y").map((g) => g.y), [0, 90, 30, 60]);

// Barcodes: every type the designer offers draws its sample value, and goes to .ferro and back.
for (const [kind, { sample }] of Object.entries(BARCODES)) {
  const page = blankReport();
  const bc = newBarcode("QRCode", 0, 0, 160, 60, '"x"');
  assert.deepEqual([barcodeOf(bc).kind, barcodeOf(bc).comp.attrs.errorCorrectionLevel, mainExpression(bc)], ["QRCode", "M", '"x"']);
  setBarcodeKind(bc, kind);
  setMainText(bc, `"${sample}"`);
  const band = child(page, "title");
  band.attrs.height = "60";
  band.children.push(bc);
  const xml = engine.fromTree(toWire(page));
  assert.ok(new RegExp(`<element kind="component" x="0" y="0" width="160" height="60">\\s*<component kind="barcode4j:${kind}"${kind === "QRCode" ? ' errorCorrectionLevel="M"' : ""}>\\s*<codeExpression><!\\[CDATA\\["${sample}"\\]\\]></codeExpression>`).test(xml), xml);
  const html = Buffer.from(engine.render(xml, [{}], {}, { format: "html" })).toString();
  assert.ok(/<path[^>]* d="M/.test(html), `${kind} draws ${sample}`);
  const title = (x) => x.slice(x.indexOf("<title"), x.indexOf("</title>"));
  assert.equal(title(engine.fromTree(engine.toTree(engine.fromTree(toWire(page), "ferro")))), title(xml), `${kind} in .ferro`);
}
// Another type keeps the settings it has too, and drops the others.
const bars = newBarcode("Code39", 0, 0, 100, 40, "$F{sku}");
Object.assign(barcodeOf(bars).comp.attrs, { checksumMode: "add", textPosition: "none", moduleWidth: "1", wideFactor: "2" });
setBarcodeKind(bars, "EAN13");
assert.deepEqual(barcodeOf(bars).comp.attrs, { kind: "barcode4j:EAN13", moduleWidth: "1", textPosition: "none", checksumMode: "add" });
setBarcodeKind(bars, "QRCode");
assert.deepEqual([barcodeOf(bars).comp.attrs, mainExpression(bars)], [{ kind: "barcode4j:QRCode", errorCorrectionLevel: "M" }, "$F{sku}"]);
assert.equal(barcodeOf(make("element", { kind: "component" }, [make("component", { kind: "constructor" })])), null);

console.log("ok: designer model");
