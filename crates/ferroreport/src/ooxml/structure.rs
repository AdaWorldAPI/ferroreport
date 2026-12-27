// @author Cristian Encarnacion
//! Structural validation of the Office packages ferroreport writes (DOCX, PPTX, XLSX), without
//! an Office installation or a network: every part is well-formed XML, has a content type and
//! is reached by a relationship; every relationship and every `r:id` leads somewhere; the
//! main parts have the root element their content type names, and the children of the parts
//! Office is strict about come in the order of the schema. Then the features of 1.10.0, on a
//! report with ñ, accents and RD$ amounts.

use crate::{Format, Renderer};
use serde_json::json;
use std::collections::{HashMap, HashSet};

type Parts = HashMap<String, Vec<u8>>;

/// The root element each content type must have.
const ROOTS: &[(&str, &str)] = &[
    ("wordprocessingml.document.main+xml", "w:document"),
    ("wordprocessingml.styles+xml", "w:styles"),
    ("wordprocessingml.settings+xml", "w:settings"),
    ("wordprocessingml.numbering+xml", "w:numbering"),
    ("wordprocessingml.header+xml", "w:hdr"),
    ("wordprocessingml.footer+xml", "w:ftr"),
    ("presentationml.presentation.main+xml", "p:presentation"),
    ("presentationml.slide+xml", "p:sld"),
    ("presentationml.slideMaster+xml", "p:sldMaster"),
    ("presentationml.slideLayout+xml", "p:sldLayout"),
    ("presentationml.notesMaster+xml", "p:notesMaster"),
    ("presentationml.notesSlide+xml", "p:notes"),
    ("officedocument.theme+xml", "a:theme"),
    ("spreadsheetml.sheet.main+xml", "workbook"),
    ("spreadsheetml.worksheet+xml", "worksheet"),
    ("spreadsheetml.styles+xml", "styleSheet"),
    ("drawingml.chart+xml", "c:chartSpace"),
];

/// The order of the children of elements whose schema is a sequence (those ferroreport writes).
const ORDERS: &[(&str, &[&str])] = &[
    (
        "worksheet",
        &[
            "sheetPr",
            "dimension",
            "sheetViews",
            "sheetFormatPr",
            "cols",
            "sheetData",
            "sheetCalcPr",
            "sheetProtection",
            "protectedRanges",
            "scenarios",
            "autoFilter",
            "sortState",
            "dataConsolidate",
            "customSheetViews",
            "mergeCells",
            "phoneticPr",
            "conditionalFormatting",
            "dataValidations",
            "hyperlinks",
            "printOptions",
            "pageMargins",
            "pageSetup",
            "headerFooter",
            "rowBreaks",
            "colBreaks",
            "customProperties",
            "cellWatches",
            "ignoredErrors",
            "smartTags",
            "drawing",
        ],
    ),
    ("sheetView", &["pane", "selection", "pivotSelection"]),
    (
        "workbook",
        &[
            "fileVersion",
            "fileSharing",
            "workbookPr",
            "workbookProtection",
            "bookViews",
            "sheets",
            "functionGroups",
            "externalReferences",
            "definedNames",
            "calcPr",
        ],
    ),
    (
        "styleSheet",
        &["numFmts", "fonts", "fills", "borders", "cellStyleXfs", "cellXfs", "cellStyles", "dxfs", "tableStyles", "colors"],
    ),
    (
        "font",
        &[
            "b",
            "i",
            "strike",
            "condense",
            "extend",
            "outline",
            "shadow",
            "u",
            "vertAlign",
            "sz",
            "color",
            "name",
            "family",
            "charset",
            "scheme",
        ],
    ),
    (
        "rPr",
        &[
            "rFont",
            "charset",
            "family",
            "b",
            "i",
            "strike",
            "outline",
            "shadow",
            "condense",
            "extend",
            "color",
            "sz",
            "u",
            "vertAlign",
            "scheme",
        ],
    ),
    ("c", &["f", "v", "is"]),
    (
        "p:presentation",
        &[
            "p:sldMasterIdLst",
            "p:notesMasterIdLst",
            "p:handoutMasterIdLst",
            "p:sldIdLst",
            "p:sldSz",
            "p:notesSz",
            "p:defaultTextStyle",
        ],
    ),
    ("p:sldMaster", &["p:cSld", "p:clrMap", "p:sldLayoutIdLst", "p:transition", "p:timing", "p:hf", "p:txStyles"]),
    ("p:notesMaster", &["p:cSld", "p:clrMap", "p:hf", "p:notesStyle"]),
    ("p:txStyles", &["p:titleStyle", "p:bodyStyle", "p:otherStyle"]),
    ("a:tbl", &["a:tblPr", "a:tblGrid", "a:tr"]),
    ("a:tc", &["a:txBody", "a:tcPr"]),
    ("a:tcPr", &["a:lnL", "a:lnR", "a:lnT", "a:lnB", "a:lnTlToBr", "a:lnBlToTr", "a:cell3D", "a:noFill", "a:solidFill"]),
    (
        "a:rPr",
        &[
            "a:ln",
            "a:noFill",
            "a:solidFill",
            "a:highlight",
            "a:latin",
            "a:ea",
            "a:cs",
            "a:sym",
            "a:hlinkClick",
            "a:rtl",
            "a:extLst",
        ],
    ),
    (
        "a:clrScheme",
        &[
            "a:dk1",
            "a:lt1",
            "a:dk2",
            "a:lt2",
            "a:accent1",
            "a:accent2",
            "a:accent3",
            "a:accent4",
            "a:accent5",
            "a:accent6",
            "a:hlink",
            "a:folHlink",
        ],
    ),
    (
        "w:pPr",
        &[
            "w:pStyle",
            "w:keepNext",
            "w:keepLines",
            "w:pageBreakBefore",
            "w:framePr",
            "w:widowControl",
            "w:numPr",
            "w:suppressLineNumbers",
            "w:pBdr",
            "w:shd",
            "w:tabs",
            "w:suppressAutoHyphens",
            "w:kinsoku",
            "w:wordWrap",
            "w:overflowPunct",
            "w:topLinePunct",
            "w:autoSpaceDE",
            "w:autoSpaceDN",
            "w:bidi",
            "w:adjustRightInd",
            "w:snapToGrid",
            "w:spacing",
            "w:ind",
            "w:contextualSpacing",
            "w:mirrorIndents",
            "w:suppressOverlap",
            "w:jc",
            "w:textDirection",
            "w:textAlignment",
            "w:textboxTightWrap",
            "w:outlineLvl",
            "w:divId",
            "w:cnfStyle",
            "w:rPr",
        ],
    ),
    (
        "w:rPr",
        &[
            "w:rStyle",
            "w:rFonts",
            "w:b",
            "w:bCs",
            "w:i",
            "w:iCs",
            "w:caps",
            "w:smallCaps",
            "w:strike",
            "w:dstrike",
            "w:outline",
            "w:shadow",
            "w:emboss",
            "w:imprint",
            "w:noProof",
            "w:snapToGrid",
            "w:vanish",
            "w:webHidden",
            "w:color",
            "w:spacing",
            "w:w",
            "w:kern",
            "w:position",
            "w:sz",
            "w:szCs",
            "w:highlight",
            "w:u",
            "w:effect",
            "w:bdr",
            "w:shd",
            "w:fitText",
            "w:vertAlign",
            "w:rtl",
            "w:cs",
            "w:em",
            "w:lang",
        ],
    ),
    (
        "w:tblPr",
        &[
            "w:tblStyle",
            "w:tblpPr",
            "w:tblOverlap",
            "w:bidiVisual",
            "w:tblStyleRowBandSize",
            "w:tblStyleColBandSize",
            "w:tblW",
            "w:jc",
            "w:tblCellSpacing",
            "w:tblInd",
            "w:tblBorders",
            "w:shd",
            "w:tblLayout",
            "w:tblCellMar",
            "w:tblLook",
        ],
    ),
    (
        "w:tcPr",
        &[
            "w:cnfStyle",
            "w:tcW",
            "w:gridSpan",
            "w:hMerge",
            "w:vMerge",
            "w:tcBorders",
            "w:shd",
            "w:noWrap",
            "w:tcMar",
            "w:textDirection",
            "w:tcFitText",
            "w:vAlign",
            "w:hideMark",
        ],
    ),
    (
        "w:tcBorders",
        &["w:top", "w:left", "w:start", "w:bottom", "w:right", "w:end", "w:insideH", "w:insideV", "w:tl2br", "w:tr2bl"],
    ),
    ("w:pBdr", &["w:top", "w:left", "w:bottom", "w:right", "w:between", "w:bar"]),
    ("w:tcMar", &["w:top", "w:start", "w:left", "w:bottom", "w:end", "w:right"]),
    (
        "wp:anchor",
        &[
            "wp:simplePos",
            "wp:positionH",
            "wp:positionV",
            "wp:extent",
            "wp:effectExtent",
            "wp:wrapNone",
            "wp:docPr",
            "wp:cNvGraphicFramePr",
            "a:graphic",
        ],
    ),
    ("pic:blipFill", &["a:blip", "a:srcRect", "a:tile", "a:stretch"]),
    ("w:tbl", &["w:tblPr", "w:tblGrid", "w:tr"]),
    ("w:tr", &["w:tblPrEx", "w:trPr", "w:tc"]),
    // Paragraphs and tables in any order: `check_order` takes both as `w:p`.
    ("w:tc", &["w:tcPr", "w:p"]),
    (
        "w:sectPr",
        &[
            "w:headerReference",
            "w:footerReference",
            "w:footnotePr",
            "w:endnotePr",
            "w:type",
            "w:pgSz",
            "w:pgMar",
            "w:paperSrc",
            "w:pgBorders",
            "w:lnNumType",
            "w:pgNumType",
            "w:cols",
            "w:formProt",
            "w:vAlign",
            "w:noEndnote",
            "w:titlePg",
            "w:textDirection",
            "w:bidi",
            "w:rtlGutter",
            "w:docGrid",
        ],
    ),
    (
        "w:style",
        &[
            "w:name",
            "w:aliases",
            "w:basedOn",
            "w:next",
            "w:link",
            "w:autoRedefine",
            "w:hidden",
            "w:uiPriority",
            "w:semiHidden",
            "w:unhideWhenUsed",
            "w:qFormat",
            "w:locked",
            "w:personal",
            "w:personalCompose",
            "w:personalReply",
            "w:rsid",
            "w:pPr",
            "w:rPr",
            "w:tblPr",
            "w:trPr",
            "w:tcPr",
            "w:tblStylePr",
        ],
    ),
    (
        "w:settings",
        &[
            "w:writeProtection",
            "w:view",
            "w:zoom",
            "w:removePersonalInformation",
            "w:defaultTabStop",
            "w:characterSpacingControl",
            "w:updateFields",
            "w:compat",
        ],
    ),
    (
        "w:lvl",
        &[
            "w:start",
            "w:numFmt",
            "w:lvlRestart",
            "w:pStyle",
            "w:isLgl",
            "w:suff",
            "w:lvlText",
            "w:lvlPicBulletId",
            "w:legacy",
            "w:lvlJc",
            "w:pPr",
            "w:rPr",
        ],
    ),
    ("w:numbering", &["w:numPicBullet", "w:abstractNum", "w:num", "w:numIdMacAtCleanup"]),
];

fn check_order(node: &crate::xml::Node, path: &str, errors: &mut Vec<String>) {
    if let Some((_, order)) = ORDERS.iter().find(|(name, _)| *name == node.name) {
        let mut last = 0;
        for child in &node.children {
            let name = if node.name == "w:tc" && child.name == "w:tbl" { "w:p" } else { child.name.as_str() };
            match order.iter().position(|n| *n == name) {
                Some(i) if i >= last => last = i,
                Some(_) => errors.push(format!("{path}: <{}> comes too late in <{}>", child.name, node.name)),
                None => errors.push(format!("{path}: <{}> is not a child of <{}>", child.name, node.name)),
            }
        }
    }
    // Word calls a file whose cells, headers or footers do not end with a paragraph damaged.
    if matches!(node.name.as_str(), "w:tc" | "w:hdr" | "w:ftr") && node.children.last().is_none_or(|c| c.name != "w:p") {
        errors.push(format!("{path}: a <{}> does not end with a paragraph", node.name));
    }
    // Every row of a table has cells for all of its columns.
    if node.name == "w:tbl" {
        let columns = node.children_named("w:tblGrid").flat_map(|g| g.children_named("w:gridCol")).count();
        for row in node.children_named("w:tr") {
            let span = |cell: &crate::xml::Node| -> usize {
                let span = cell.children_named("w:tcPr").flat_map(|p| p.children_named("w:gridSpan")).next();
                span.and_then(|s| s.attr("w:val")).and_then(|v| v.parse().ok()).unwrap_or(1)
            };
            let cells: usize = row.children_named("w:tc").map(span).sum();
            if cells != columns {
                errors.push(format!("{path}: a row of {cells} columns in a table of {columns}"));
            }
        }
    }
    for child in &node.children {
        check_order(child, path, errors);
    }
}

/// The directory a part's relationships are relative to, and the part a `.rels` belongs to.
fn rels_source(rels: &str) -> (String, String) {
    let dir = rels.trim_end_matches(".rels");
    let (folder, file) = dir.rsplit_once("_rels/").unwrap_or(("", dir));
    (folder.to_string(), format!("{folder}{file}"))
}

fn resolve(base: &str, target: &str) -> String {
    let mut path: Vec<&str> = base.split('/').filter(|p| !p.is_empty()).collect();
    if let Some(abs) = target.strip_prefix('/') {
        return abs.to_string();
    }
    for piece in target.split('/') {
        match piece {
            ".." => {
                path.pop();
            }
            "." | "" => {}
            p => path.push(p),
        }
    }
    path.join("/")
}

/// Everything wrong with an Office package's structure (empty when it is sound).
pub(crate) fn validate(bytes: &[u8]) -> Vec<String> {
    let parts: Parts = crate::zip::tests::read(bytes).into_iter().collect();
    let mut errors = Vec::new();
    let Some(types) = parts.get("[Content_Types].xml") else { return vec!["no [Content_Types].xml".into()] };
    let types = crate::xml::parse_raw(&String::from_utf8_lossy(types)).expect("content types parse");
    let defaults: HashMap<String, String> = types
        .children_named("Default")
        .filter_map(|d| Some((d.attr("Extension")?.to_ascii_lowercase(), d.attr("ContentType")?.to_string())))
        .collect();
    let overrides: HashMap<String, String> = types
        .children_named("Override")
        .filter_map(|o| Some((o.attr("PartName")?.trim_start_matches('/').to_string(), o.attr("ContentType")?.to_string())))
        .collect();
    for name in overrides.keys() {
        if !parts.contains_key(name) {
            errors.push(format!("[Content_Types].xml names {name}, which is not in the package"));
        }
    }
    let mut reached: HashSet<String> = HashSet::new();
    let mut trees = HashMap::new();
    for (name, data) in &parts {
        if name == "[Content_Types].xml" {
            continue;
        }
        let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        let content_type = overrides.get(name).or_else(|| defaults.get(&ext));
        let Some(content_type) = content_type else {
            errors.push(format!("{name} has no content type"));
            continue;
        };
        if ext == "xml" || ext == "rels" {
            let text = match std::str::from_utf8(data) {
                Ok(t) => t,
                Err(_) => {
                    errors.push(format!("{name} is not UTF-8"));
                    continue;
                }
            };
            let mut reader = quick_xml::Reader::from_str(text);
            loop {
                match reader.read_event() {
                    Ok(quick_xml::events::Event::Eof) => break,
                    Err(e) => {
                        errors.push(format!("{name} is not well-formed: {e}"));
                        break;
                    }
                    _ => {}
                }
            }
            if let Ok(tree) = crate::xml::parse_raw(text) {
                if let Some((_, root)) = ROOTS.iter().find(|(t, _)| content_type.ends_with(t)) {
                    if tree.name != *root {
                        errors.push(format!("{name}: root <{}>, but {content_type} is <{root}>", tree.name));
                    }
                }
                check_order(&tree, name, &mut errors);
                check_tables(&tree, name, &mut errors);
                trees.insert(name.clone(), tree);
            }
        }
    }
    // Relationships: unique ids, targets in the package, and every r:id of the part known.
    for (name, tree) in trees.iter().filter(|(n, _)| n.ends_with(".rels")) {
        let (dir, source) = rels_source(name);
        let mut ids = HashSet::new();
        for rel in tree.children_named("Relationship") {
            let id = rel.attr("Id").unwrap_or_default().to_string();
            if !ids.insert(id.clone()) {
                errors.push(format!("{name}: two relationships {id}"));
            }
            if rel.attr("TargetMode") == Some("External") {
                continue;
            }
            let target = resolve(&dir, rel.attr("Target").unwrap_or_default());
            if !parts.contains_key(&target) {
                errors.push(format!("{name}: {id} leads to {target}, which is not in the package"));
            }
            reached.insert(target);
        }
        if let Some(part) = parts.get(&source) {
            let text = String::from_utf8_lossy(part);
            for attr in ["r:id=\"", "r:embed=\""] {
                for used in text.split(attr).skip(1).filter_map(|t| t.split('"').next()) {
                    if !ids.contains(used) {
                        errors.push(format!("{source}: {used} is not one of its relationships"));
                    }
                }
            }
        }
    }
    for name in parts.keys() {
        if name != "[Content_Types].xml" && !name.ends_with(".rels") && !reached.contains(name) {
            errors.push(format!("{name} is not reached by any relationship"));
        }
    }
    errors.sort();
    errors
}

/// The `<a:tbl>`s of a slide whose grid does not add up: a row without a cell per column, a
/// cell that takes columns or rows the table does not have, or cells it takes that do not say so.
fn check_tables(node: &crate::xml::Node, path: &str, errors: &mut Vec<String>) {
    if node.name == "a:tbl" {
        let columns = node.child("a:tblGrid").map_or(0, |g| g.children.len());
        let rows: Vec<Vec<&crate::xml::Node>> = node.children_named("a:tr").map(|r| r.children_named("a:tc").collect()).collect();
        let span = |c: &crate::xml::Node, name: &str| c.attr(name).map_or(1, |v| v.parse::<usize>().unwrap_or(0));
        let merged = |c: &crate::xml::Node| (c.attr("vMerge").is_some(), c.attr("hMerge").is_some());
        let mut expected = vec![vec![(false, false); columns]; rows.len()];
        for (r, row) in rows.iter().enumerate() {
            if row.len() != columns {
                errors.push(format!("{path}: row {r} of a table of {columns} columns has {} cells", row.len()));
                return;
            }
            for (c, cell) in row.iter().enumerate().filter(|(_, cell)| merged(cell) == (false, false)) {
                let (down, along) = (span(cell, "rowSpan"), span(cell, "gridSpan"));
                if down == 0 || along == 0 || r + down > rows.len() || c + along > columns {
                    errors.push(format!("{path}: the cell at {r}, {c} spans {down} rows and {along} columns"));
                    return;
                }
                for (i, j) in (0..down).flat_map(|i| (0..along).map(move |j| (i, j))).filter(|ij| *ij != (0, 0)) {
                    expected[r + i][c + j] = (i > 0, j > 0);
                }
            }
        }
        for (r, row) in rows.iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                if merged(cell) != expected[r][c] {
                    errors.push(format!("{path}: the cell at {r}, {c} is merged with none, or does not say it is"));
                }
            }
        }
    }
    for child in &node.children {
        check_tables(child, path, errors);
    }
}

fn fixture(name: &str) -> (String, serde_json::Value, std::path::PathBuf) {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures").join(name);
    let template = std::fs::read_to_string(dir.join("report.jrxml")).unwrap();
    let rows = std::fs::read_to_string(dir.join("data.json")).map(|t| serde_json::from_str(&t).unwrap()).unwrap_or(json!([]));
    (template, rows, dir)
}

/// Every fixture the Windows check opened in Office, in every Office format and both Word
/// layouts, has a sound package.
#[test]
fn fixtures_make_sound_packages() {
    for name in [
        "01-employee-list",
        "02-invoice",
        "08-styles-and-shapes",
        "15-images",
        "27-table",
        "46-links",
        "63-paragraphs",
        "71-summary-table-split",
        "96-html-empty-paragraphs",
    ] {
        let (template, rows, dir) = fixture(name);
        for (format, flow) in [(Format::Docx, false), (Format::Docx, true), (Format::Pptx, false), (Format::Xlsx, false)] {
            let mut r = Renderer::new().resource_dir(&dir).docx_flow(flow);
            let Ok(bytes) = r.render_json_as(&template, &rows, &json!({}), format) else { continue };
            let errors = validate(&bytes);
            assert!(errors.is_empty(), "{name} {format:?} flow={flow}: {errors:#?}");
        }
    }
}

/// Every table, list and crosstab of the fixtures is a sound native table in PowerPoint too.
#[test]
fn fixtures_make_sound_native_tables() {
    for (name, tables) in [
        ("01-employee-list", true),
        ("02-invoice", true),
        ("03-grouped-sales", true),
        ("27-table", true),
        ("28-table-groups", true),
        ("29-list", false),
        ("30-crosstab", true),
        ("31-crosstab-pages", true),
        ("46-links", true),
        ("65-bank-statement", true),
        ("69-table-box", true),
        ("70-table-footer-totals", true),
    ] {
        let (template, rows, dir) = fixture(name);
        let params =
            std::fs::read_to_string(dir.join("params.json")).map(|t| serde_json::from_str(&t).unwrap()).unwrap_or(json!({}));
        let at = template.find("<jasperReport").and_then(|i| Some(i + template[i..].find('>')? + 1)).unwrap();
        let template =
            format!("{}<property name=\"{}\" value=\"true\"/>{}", &template[..at], crate::office::PPTX_TABLES, &template[at..]);
        let bytes = Renderer::new().resource_dir(&dir).render_json_as(&template, &rows, &params, Format::Pptx).unwrap();
        let errors = validate(&bytes);
        assert!(errors.is_empty(), "{name}: {errors:#?}");
        assert_eq!(parts_of(&bytes).values().any(|p| p.contains("<a:tbl>")), tables, "{name}");
    }
}

/// A sales report that uses the Office properties of 1.10.0.
const SALES: &str = r##"<jasperReport xmlns="http://jasperreports.sourceforge.net/jasperreports" name="Ventas" pageWidth="612" pageHeight="792" columnWidth="552" leftMargin="30" rightMargin="30" topMargin="30" bottomMargin="30">
  <property name="ferroreport.export.pptx.tables" value="true"/>
  <property name="ferroreport.export.pptx.theme.accent1" value="#1F6FB2"/>
  <property name="ferroreport.export.pptx.theme.font.major" value="Georgia"/>
  <property name="ferroreport.export.pptx.theme.name" value="Ceiba"/>
  <property name="ferroreport.export.docx.toc" value="true"/>
  <property name="net.sf.jasperreports.export.xls.detect.cell.type" value="true"/>
  <field name="cliente" class="java.lang.String"/>
  <field name="monto" class="java.lang.Double"/>
  <variable name="total" class="java.lang.Double" calculation="Sum"><variableExpression><![CDATA[$F{monto}]]></variableExpression></variable>
  <title><band height="110">
    <staticText><reportElement x="0" y="0" width="552" height="30"><property name="net.sf.jasperreports.export.accessibility.tag" value="h1"/></reportElement><textElement><font size="20" isBold="true"/></textElement><text><![CDATA[Ventas de Año Nuevo]]></text></staticText>
    <staticText><reportElement x="0" y="30" width="552" height="20"><property name="ferroreport.export.pptx.notes" value="true"/></reportElement><text><![CDATA[Notas: revisar las señales del año]]></text></staticText>
    <staticText><reportElement x="0" y="50" width="552" height="20"><property name="net.sf.jasperreports.export.accessibility.tag" value="h2"/></reportElement><textElement><font size="14" isBold="true"/></textElement><text><![CDATA[¿Qué cambió?]]></text></staticText>
    <staticText><reportElement x="0" y="70" width="552" height="40"><property name="ferroreport.export.docx.list" value="number"/></reportElement><text><![CDATA[Más clientes en Santo Domingo
Menos devoluciones]]></text></staticText>
  </band></title>
  <columnHeader><band height="20">
    <staticText><reportElement x="0" y="0" width="300" height="20"><property name="net.sf.jasperreports.export.xls.auto.filter" value="Start"/><property name="net.sf.jasperreports.export.xls.freeze.row.edge" value="Bottom"/></reportElement><textElement><font isBold="true"/></textElement><text><![CDATA[Cliente]]></text></staticText>
    <staticText><reportElement x="300" y="0" width="252" height="20"><property name="net.sf.jasperreports.export.xls.auto.filter" value="End"/></reportElement><textElement textAlignment="Right"><font isBold="true"/></textElement><text><![CDATA[Monto]]></text></staticText>
  </band></columnHeader>
  <detail><band height="20">
    <textField><reportElement x="0" y="0" width="300" height="20"><property name="net.sf.jasperreports.export.xls.auto.fit.column" value="true"/></reportElement><textFieldExpression><![CDATA[$F{cliente}]]></textFieldExpression></textField>
    <textField pattern="¤#,##0.00"><reportElement x="300" y="0" width="252" height="20"/><textElement textAlignment="Right"/><textFieldExpression><![CDATA[$F{monto}]]></textFieldExpression></textField>
  </band></detail>
  <summary><band height="20">
    <textField pattern="¤#,##0.00"><reportElement x="300" y="0" width="252" height="20"><propertyExpression name="net.sf.jasperreports.export.xls.formula"><![CDATA["SUM(C7:C" + ($V{REPORT_COUNT} + 6) + ")"]]></propertyExpression></reportElement><textElement textAlignment="Right"><font isBold="true"/></textElement><textFieldExpression><![CDATA[$V{total}]]></textFieldExpression></textField>
  </band></summary>
</jasperReport>"##;

fn sales_rows() -> serde_json::Value {
    json!([
        { "cliente": "José Muñoz", "monto": 1200.0 },
        { "cliente": "María Peña", "monto": 350.5 },
        { "cliente": "Ángel Núñez", "monto": 99.99 }
    ])
}

fn parts_of(bytes: &[u8]) -> HashMap<String, String> {
    crate::zip::tests::read(bytes).into_iter().map(|(n, d)| (n, String::from_utf8_lossy(&d).into_owned())).collect()
}

fn render(format: Format, flow: bool) -> crate::Rendered {
    Renderer::new().locale("es_DO").docx_flow(flow).render_document_json(SALES, &sales_rows(), &json!({}), format).unwrap()
}

#[test]
fn powerpoint_has_notes_tables_and_the_theme() {
    let done = render(Format::Pptx, false);
    assert_eq!(done.pages, 1);
    assert_eq!(done.rows, 3);
    assert!(validate(&done.bytes).is_empty(), "{:#?}", validate(&done.bytes));
    let parts = parts_of(&done.bytes);
    let slide = &parts["ppt/slides/slide1.xml"];
    let notes = &parts["ppt/notesSlides/notesSlide1.xml"];
    assert!(notes.contains("<a:t>Notas: revisar las señales del año</a:t>"));
    assert!(!slide.contains("Notas: revisar"), "the notes are not on the slide");
    assert!(parts["ppt/slides/_rels/slide1.xml.rels"].contains("../notesSlides/notesSlide1.xml"));
    assert!(parts["ppt/presentation.xml"].contains("<p:notesMasterIdLst>"));
    // The heading row and the three rows of the detail are one native table.
    let table = slide.split("<a:tbl>").nth(1).expect("a native table").split("</a:tbl>").next().unwrap();
    assert_eq!(table.matches("<a:tr ").count(), 4, "{table}");
    assert_eq!(table.matches("<a:gridCol ").count(), 2);
    assert!(table.contains("<a:t>José Muñoz</a:t>") && table.contains("<a:t>RD$1,200.00</a:t>"));
    assert!(!slide.split("<a:tbl>").next().unwrap().contains("José Muñoz"), "table texts are not text boxes too");
    let theme = &parts["ppt/theme/theme1.xml"];
    assert!(theme.contains("<a:accent1><a:srgbClr val=\"1F6FB2\"/></a:accent1>"));
    assert!(theme.contains("<a:majorFont><a:latin typeface=\"Georgia\"/>"));
    assert!(theme.contains("name=\"Ceiba\""));
    assert!(parts["ppt/slideMasters/slideMaster1.xml"].contains("<p:titleStyle>"));
}

#[test]
fn word_flows_with_headings_lists_and_tables() {
    let done = render(Format::Docx, true);
    assert!(validate(&done.bytes).is_empty(), "{:#?}", validate(&done.bytes));
    let parts = parts_of(&done.bytes);
    let doc = &parts["word/document.xml"];
    assert!(doc.contains("<w:pStyle w:val=\"Heading1\"/>") && doc.contains("<w:pStyle w:val=\"Heading2\"/>"));
    assert!(doc.contains("Ventas de Año Nuevo") && doc.contains("¿Qué cambió?"));
    assert!(doc.contains(" TOC \\o \"1-3\""), "a table of contents");
    assert!(parts["word/settings.xml"].contains("<w:updateFields w:val=\"true\"/>"));
    // Two numbered items, in one list.
    assert_eq!(doc.matches("<w:numId w:val=\"1\"/>").count(), 2);
    assert!(parts["word/numbering.xml"].contains("<w:num w:numId=\"1\"><w:abstractNumId w:val=\"1\"/>"));
    // One table: its heading row, repeated by Word, and a row per record.
    assert_eq!(doc.matches("<w:tbl>").count(), 1);
    assert_eq!(doc.matches("<w:tblHeader/>").count(), 1);
    let table = doc.split("<w:tbl>").nth(1).unwrap().split("</w:tbl>").next().unwrap();
    assert_eq!(table.matches("<w:tr>").count(), 4, "{table}");
    assert!(table.contains("Ángel Núñez") && table.contains("RD$99.99"));
    assert!(!doc.contains("EMPTY_CELL_STYLE"), "not the layout of JasperReports' exporter");
    // Word paginates the text on the report's pages (612 x 792 points), though it was filled as one.
    assert!(doc.contains("<w:pgSz w:w=\"12240\" w:h=\"15840\""), "{}", doc.split("<w:sectPr>").nth(1).unwrap_or(""));
    // Without the option the same template keeps the layout of 1.9.0.
    let paged = parts_of(&render(Format::Docx, false).bytes);
    assert!(paged["word/document.xml"].contains("EMPTY_CELL_STYLE"));
}

#[test]
fn excel_has_formulas_filters_frozen_rows_and_formats() {
    let done = render(Format::Xlsx, false);
    assert!(validate(&done.bytes).is_empty(), "{:#?}", validate(&done.bytes));
    let parts = parts_of(&done.bytes);
    let sheet = &parts["xl/worksheets/sheet1.xml"];
    let styles = &parts["xl/styles.xml"];
    let workbook = &parts["xl/workbook.xml"];
    // The amounts are in column C (A is the left margin), rows 7 to 9.
    assert!(sheet.contains("<c r=\"C10\" s=\"") && sheet.contains("<f>SUM(C7:C9)</f><v>1650.49</v>"), "{sheet}");
    assert!(workbook.contains("<calcPr fullCalcOnLoad=\"1\"/>"));
    assert!(sheet.contains("<v>1200.0</v>"), "numbers are numbers");
    assert!(styles.contains("formatCode=\"&quot;RD$&quot;#,##0.00\""), "{styles}");
    // The filter from the heading row down to the last row, and the rows above the detail frozen.
    let filter = sheet.split("<autoFilter ref=\"").nth(1).unwrap().split('"').next().unwrap();
    let heading_row = sheet.split("<t xml:space=\"preserve\">Cliente</t>").next().unwrap().rsplit("<row r=\"").next().unwrap();
    let heading_row: usize = heading_row.split('"').next().unwrap().parse().unwrap();
    // Column A is the left margin of the page.
    assert!(filter.starts_with(&format!("B{heading_row}:C")), "{filter}");
    assert!(workbook.contains("_xlnm._FilterDatabase"));
    assert!(sheet.contains(&format!("ySplit=\"{heading_row}\"")) && sheet.contains("state=\"frozen\""), "{sheet}");
    // The client column fits its widest text instead of the report's width.
    let first_col: f32 = sheet
        .split("<col min=\"2\" max=\"2\" customWidth=\"1\" width=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert!(first_col > 1.0 && first_col < 30.0, "{first_col}");
}

#[test]
fn ignoring_pagination_writes_one_sheet_block() {
    let rows: Vec<serde_json::Value> =
        (0..200).map(|i| json!({ "cliente": format!("Cliente {i} — Peña"), "monto": i as f64 })).collect();
    let paged = Renderer::new().render_document_json(SALES, &json!(rows), &json!({}), Format::Xlsx).unwrap();
    let unpaged = Renderer::new()
        .render_document_json(SALES, &json!(rows), &json!({ "IS_IGNORE_PAGINATION": true }), Format::Xlsx)
        .unwrap();
    assert!(paged.pages > 1);
    assert_eq!(unpaged.pages, 1);
    let sheet = &parts_of(&unpaged.bytes)["xl/worksheets/sheet1.xml"];
    assert_eq!(sheet.matches(">Cliente</t>").count(), 1, "the heading once");
    assert!(validate(&unpaged.bytes).is_empty());
    // The template's Excel settings apply to a report without pages too.
    assert!(sheet.contains("state=\"frozen\"") && sheet.contains("<autoFilter "), "{sheet}");
    assert!(sheet.contains("<v>199.0</v>"), "numbers are numbers");
}

/// Renders a template (its bands, between the opening tag and the closing one) as a flowing
/// Word document: its parts and its estimated pages.
fn flowing(bands: &str, rows: &serde_json::Value, params: serde_json::Value) -> (HashMap<String, String>, usize) {
    let template = format!(
        r#"<jasperReport name="f" pageWidth="400" pageHeight="400" columnWidth="360" leftMargin="20" rightMargin="20" topMargin="20" bottomMargin="20">
  <property name="ferroreport.export.docx.flow" value="true"/>{bands}</jasperReport>"#
    );
    let done = Renderer::new().render_document_json(&template, rows, &params, Format::Docx).unwrap();
    let errors = validate(&done.bytes);
    assert!(errors.is_empty(), "{errors:#?}");
    (parts_of(&done.bytes), done.pages)
}

fn numbered_rows(n: usize) -> serde_json::Value {
    json!((0..n).map(|i| json!({ "a": format!("Fila {i}"), "b": i })).collect::<Vec<_>>())
}

const FIELDS: &str = r#"<field name="a" class="java.lang.String"/><field name="b" class="java.lang.Integer"/>"#;
const DETAIL: &str = r#"<detail><band height="20">
  <textField><reportElement x="0" y="0" width="200" height="20"/><textFieldExpression><![CDATA[$F{a}]]></textFieldExpression></textField>
  <textField><reportElement x="200" y="0" width="160" height="20"/><textFieldExpression><![CDATA[$F{b}]]></textFieldExpression></textField>
</band></detail>"#;

/// The text of a part, a space between its paragraphs, without the codes of its fields.
fn words(xml: &str) -> String {
    let mut out = String::new();
    for paragraph in xml.replace("<w:br/>", "<w:t> </w:t>").replace("<w:tab/>", "<w:t> </w:t>").split("</w:p>") {
        for run in paragraph.split("<w:t").skip(1).filter(|r| r.starts_with('>') || r.starts_with(' ')) {
            out.push_str(run.split_once('>').and_then(|(_, t)| t.split_once("</w:t>")).map_or("", |(t, _)| t));
        }
        out.push(' ');
    }
    out
}

#[test]
fn flowing_word_links_and_bookmarks() {
    let long = "a".repeat(60);
    let bands = format!(
        r##"<title><band height="100">
  <textField hyperlinkType="Reference"><reportElement x="0" y="0" width="300" height="20"/><textFieldExpression><![CDATA["El sitio & más"]]></textFieldExpression><hyperlinkReferenceExpression><![CDATA["https://example.com/?a=1&b=2"]]></hyperlinkReferenceExpression><hyperlinkTooltipExpression><![CDATA["Abrir"]]></hyperlinkTooltipExpression></textField>
  <textField hyperlinkType="LocalAnchor"><reportElement x="0" y="20" width="300" height="20"/><textFieldExpression><![CDATA["Ir al final"]]></textFieldExpression><hyperlinkAnchorExpression><![CDATA["{long}"]]></hyperlinkAnchorExpression></textField>
  <textField hyperlinkType="LocalPage"><reportElement x="0" y="40" width="300" height="20"/><textFieldExpression><![CDATA["Página 1"]]></textFieldExpression><hyperlinkPageExpression><![CDATA[1]]></hyperlinkPageExpression></textField>
  <textField hyperlinkType="LocalPage"><reportElement x="0" y="60" width="300" height="20"/><textFieldExpression><![CDATA["Página 9"]]></textFieldExpression><hyperlinkPageExpression><![CDATA[9]]></hyperlinkPageExpression></textField>
</band></title>
<summary><band height="40">
  <textField><reportElement x="0" y="0" width="300" height="20"/><textFieldExpression><![CDATA["El final"]]></textFieldExpression><anchorNameExpression><![CDATA["{long}"]]></anchorNameExpression></textField>
  <textField><reportElement x="0" y="20" width="300" height="20"/><textFieldExpression><![CDATA["Otra vez"]]></textFieldExpression><anchorNameExpression><![CDATA["{long}"]]></anchorNameExpression></textField>
</band></summary>"##
    );
    let (parts, _) = flowing(&bands, &numbered_rows(1), json!({}));
    let doc = &parts["word/document.xml"];
    assert!(doc.contains(r#" HYPERLINK &quot;https://example.com/?a=1&amp;b=2&quot; "#), "{doc}");
    assert!(doc.contains(r#"\o &quot;Abrir&quot;"#), "the tooltip");
    // The names Word takes have at most 40 characters, the same where it leads and where it is.
    let name = doc.split("HYPERLINK \\l &quot;").nth(1).and_then(|t| t.split("&quot;").next()).unwrap();
    assert!(name.len() <= 40 && name.starts_with("aaaa"), "{name}");
    assert_eq!(doc.matches(&format!("w:name=\"{name}\"")).count(), 1, "a name is given once: {doc}");
    // The first page has a bookmark; one the document was not filled with is only a text.
    assert!(doc.contains("w:name=\"JR_PAGE_ANCHOR_0_1\"") && doc.contains("\\l &quot;JR_PAGE_ANCHOR_0_1&quot;"));
    assert!(words(doc).contains("Página 9") && !doc.contains("JR_PAGE_ANCHOR_0_9"));
    assert_eq!(doc.matches("w:fldCharType=\"begin\"").count(), doc.matches("w:fldCharType=\"end\"").count());
}

/// The name of the part of a header or footer of a kind (`default`, `first`).
fn part_of<'p>(parts: &'p HashMap<String, String>, word: &str, kind: &str) -> Option<&'p str> {
    let doc = &parts["word/document.xml"];
    let id = doc.split(&format!("<w:{word}Reference w:type=\"{kind}\" r:id=\"")).nth(1)?.split('"').next()?;
    let rels = &parts["word/_rels/document.xml.rels"];
    let target = rels.split(&format!("Id=\"{id}\"")).nth(1)?.split("Target=\"").nth(1)?.split('"').next()?;
    Some(&parts[&format!("word/{target}")])
}

const HEADER: &str = r#"<pageHeader><band height="30"><textField><reportElement x="0" y="0" width="300" height="20"/><textFieldExpression><![CDATA["Encabezado, hoja " + $V{PAGE_NUMBER}]]></textFieldExpression></textField></band></pageHeader>"#;
const FOOTER: &str = r#"<pageFooter><band height="30">
  <textField><reportElement x="0" y="5" width="200" height="20"/><textElement textAlignment="Right"/><textFieldExpression><![CDATA["Page " + $V{PAGE_NUMBER} + " of "]]></textFieldExpression></textField>
  <textField evaluationTime="Report"><reportElement x="200" y="5" width="100" height="20"/><textFieldExpression><![CDATA[$V{PAGE_NUMBER}]]></textFieldExpression></textField>
</band></pageFooter>"#;

#[test]
fn flowing_word_has_the_page_header_and_footer_of_word() {
    let (parts, pages) = flowing(&format!("{FIELDS}{HEADER}{DETAIL}{FOOTER}"), &numbered_rows(40), json!({}));
    let doc = &parts["word/document.xml"];
    assert!(!words(doc).contains("Encabezado") && !words(doc).contains("Page"), "not in the text: {}", words(doc));
    assert!(!doc.contains("<w:titlePg/>"), "every page has the same");
    let header = part_of(&parts, "header", "default").expect("a header");
    assert!(header.contains("Encabezado, hoja ") && header.contains("<w:instrText xml:space=\"preserve\"> PAGE </w:instrText>"));
    assert!(!header.contains("NUMPAGES") && !header.contains("997"), "{header}");
    let footer = part_of(&parts, "footer", "default").expect("a footer");
    assert!(footer.contains(" PAGE ") && footer.contains(" NUMPAGES ") && !footer.contains("887"), "{footer}");
    // What the fields show until Word counts the pages: the estimate.
    assert!(pages > 1 && words(footer).contains(&format!("Page 1 of {pages}")), "{pages}: {}", words(footer));
    assert!(
        parts["[Content_Types].xml"].contains("/word/header1.xml") && parts["[Content_Types].xml"].contains("/word/footer1.xml")
    );
    // The same with the report's own pages: once, not on each of them.
    let paged =
        flowing(&format!("{FIELDS}{HEADER}{DETAIL}{FOOTER}"), &numbered_rows(40), json!({ "IS_IGNORE_PAGINATION": false }));
    assert!(!words(&paged.0["word/document.xml"]).contains("Encabezado"));
    assert_eq!(paged.0["word/document.xml"].matches("<w:tbl>").count(), 1, "one table over the pages");
    assert!(part_of(&paged.0, "header", "default").unwrap().contains(" PAGE "));
}

#[test]
fn the_first_page_of_flowing_word_may_be_different() {
    let title = r#"<title><band height="30"><staticText><reportElement x="0" y="0" width="300" height="20"/><text><![CDATA[El título]]></text></staticText></band></title>"#;
    // Under a title the header is in the text of the first page, as the report prints it.
    let (parts, _) = flowing(&format!("{FIELDS}{title}{HEADER}{DETAIL}{FOOTER}"), &numbered_rows(40), json!({}));
    let doc = &parts["word/document.xml"];
    assert!(doc.contains("<w:titlePg/>"));
    let text = words(doc);
    assert!(text.find("El título").unwrap() < text.find("Encabezado").unwrap() && text.find("Encabezado") < text.find("Fila 0"));
    assert_eq!(words(part_of(&parts, "header", "first").unwrap()).trim(), "");
    assert!(part_of(&parts, "header", "default").unwrap().contains("Encabezado"));
    assert!(part_of(&parts, "footer", "first").unwrap().contains(" NUMPAGES "), "the footer is on the first page too");

    // A header that the first page does not have.
    let later = HEADER.replace(
        "<band height=\"30\">",
        "<band height=\"30\"><printWhenExpression><![CDATA[$V{PAGE_NUMBER} > 1]]></printWhenExpression>",
    );
    let (parts, _) = flowing(&format!("{FIELDS}{later}{DETAIL}"), &numbered_rows(40), json!({}));
    assert!(!words(&parts["word/document.xml"]).contains("Encabezado"));
    assert_eq!(words(part_of(&parts, "header", "first").unwrap()).trim(), "");
    assert!(part_of(&parts, "header", "default").unwrap().contains(" PAGE "));
}

/// What cannot be the same on every page of Word stays in the text, once, as before.
#[test]
fn a_header_that_changes_with_the_page_stays_in_the_text() {
    let header = |e: &str| HEADER.replace(r#""Encabezado, hoja " + $V{PAGE_NUMBER}"#, e);
    let total = r#"<variable name="t" class="java.lang.Integer" resetType="Page" calculation="Sum"><variableExpression><![CDATA[$F{b}]]></variableExpression></variable>"#;
    for (variables, e) in [
        ("", r#"$V{PAGE_NUMBER} % 2 == 0 ? "Encabezado par" : "Encabezado impar""#),
        ("", r#""Encabezado " + ($V{PAGE_NUMBER} + 1)"#),
        ("", r#""Encabezado de " + $F{a}"#),
        (total, r#""Encabezado " + $V{t}"#),
    ] {
        let (parts, _) = flowing(&format!("{FIELDS}{variables}{}{DETAIL}", header(e)), &numbered_rows(40), json!({}));
        let doc = &parts["word/document.xml"];
        assert_eq!(words(doc).matches("Encabezado").count(), 1, "{e}: {}", words(doc));
        assert!(part_of(&parts, "header", "default").is_none(), "{e}");
        assert!(!doc.contains("997") && !doc.contains("887"), "{e}");
    }
    // A field that does not change goes in the header.
    let same = json!([{ "a": "Peña", "b": 1 }, { "a": "Peña", "b": 2 }]);
    let (parts, _) = flowing(&format!("{FIELDS}{}{DETAIL}", header(r#""Encabezado de " + $F{a}"#)), &same, json!({}));
    assert!(part_of(&parts, "header", "default").unwrap().contains("Encabezado de Peña"));
}

#[test]
fn flowing_word_draws_lines_rectangles_and_frames() {
    let pen = r##"<graphicElement><pen lineWidth="2" lineColor="#FF0000"/></graphicElement>"##;
    let bands = format!(
        r##"<title><band height="200">
  <staticText><reportElement x="0" y="0" width="360" height="20"/><text><![CDATA[Sobre la línea]]></text></staticText>
  <line><reportElement x="0" y="30" width="360" height="1"/>{pen}</line>
  <rectangle><reportElement mode="Opaque" x="0" y="50" width="360" height="24" backcolor="#00FF00"/>{pen}</rectangle>
  <staticText><reportElement x="10" y="52" width="100" height="20"/><text><![CDATA[Izquierda]]></text></staticText>
  <staticText><reportElement x="200" y="52" width="100" height="20"/><text><![CDATA[Derecha]]></text></staticText>
  <frame><reportElement mode="Opaque" x="0" y="100" width="300" height="60" backcolor="#0000FF"/><box><pen lineWidth="1"/></box>
    <staticText><reportElement x="5" y="5" width="200" height="20"/><text><![CDATA[Uno]]></text></staticText>
    <staticText><reportElement x="5" y="30" width="200" height="20"/><text><![CDATA[Dos]]></text></staticText>
  </frame>
  <rectangle><reportElement mode="Opaque" x="0" y="170" width="360" height="10" backcolor="#112233"/><graphicElement><pen lineWidth="0"/></graphicElement></rectangle>
</band></title>"##
    );
    let (parts, _) = flowing(&bands, &numbered_rows(1), json!({}));
    let doc = &parts["word/document.xml"];
    let rule = doc.split("<w:pBdr>").nth(1).expect("a line is the border of a paragraph");
    assert!(rule.starts_with("<w:bottom w:val=\"single\" w:sz=\"16\""), "{rule}");
    // One line in a rectangle: a row with its background and borders.
    let row = doc.split("<w:tr>").find(|r| r.contains("Izquierda")).unwrap();
    assert!(
        row.contains("Derecha") && row.contains("w:fill=\"00FF00\"") && row.contains("<w:top w:val=\"single\" w:sz=\"16\""),
        "{row}"
    );
    // Several in a frame: a table of one cell around them.
    let frame = doc.split("w:fill=\"0000FF\"").nth(1).unwrap().split("</w:tc>").next().unwrap();
    assert!(words(frame).contains("Uno Dos"), "{frame}");
    // A rectangle with nothing in it takes its height.
    let bar = doc.split("<w:tr>").find(|r| r.contains("w:fill=\"112233\"")).unwrap();
    assert!(bar.contains("<w:trHeight w:val=\"200\" w:hRule=\"exact\"/>"), "{bar}");
}

/// Two lines to sign on are two borders, each as long as its line.
#[test]
fn flowing_word_keeps_lines_side_by_side_apart() {
    let bands = r#"<title><band height="60">
  <line><reportElement x="0" y="20" width="120" height="1"/></line><line><reportElement x="240" y="20" width="120" height="1"/></line>
  <staticText><reportElement x="0" y="23" width="120" height="20"/><textElement textAlignment="Center"/><text><![CDATA[El cliente]]></text></staticText>
  <staticText><reportElement x="240" y="23" width="120" height="20"/><textElement textAlignment="Center"/><text><![CDATA[La empresa]]></text></staticText>
</band></title>"#;
    let (parts, _) = flowing(bands, &numbered_rows(1), json!({}));
    let doc = &parts["word/document.xml"];
    let row = doc.split("<w:tr>").nth(1).expect("a row");
    let cells: Vec<bool> = row.split("<w:tc>").skip(1).map(|c| c.contains("<w:top ")).collect();
    assert_eq!(cells, [true, false, true], "{row}");
}

/// A header with values of the rows has no other end to compare in a report written page by
/// page: each page keeps its own.
#[test]
fn flowing_word_page_by_page_keeps_headers_that_print_values() {
    let header = HEADER.replace(r#""Encabezado, hoja " + $V{PAGE_NUMBER}"#, r#""Encabezado de " + $F{a}"#);
    let (parts, _) = flowing(&format!("{FIELDS}{header}{DETAIL}"), &numbered_rows(40), json!({ "IS_IGNORE_PAGINATION": false }));
    assert!(words(&parts["word/document.xml"]).matches("Encabezado de Fila").count() > 1);
    assert!(part_of(&parts, "header", "default").is_none());
}

#[test]
fn flowing_word_tables_keep_padding_and_empty_cells() {
    let detail = r#"<detail><band height="20">
  <textField><reportElement x="0" y="0" width="200" height="20"/><box leftPadding="6" topPadding="4"><bottomPen lineWidth="0.5"/></box><textFieldExpression><![CDATA[$F{a}]]></textFieldExpression></textField>
  <textField isBlankWhenNull="true"><reportElement x="200" y="0" width="60" height="20"/><textFieldExpression><![CDATA[$F{b}]]></textFieldExpression></textField>
  <textField><reportElement x="260" y="0" width="100" height="20"><printWhenExpression><![CDATA[$F{b} != null]]></printWhenExpression></reportElement><textFieldExpression><![CDATA["fin"]]></textFieldExpression></textField>
</band></detail>"#;
    let rows = json!([{ "a": "Uno", "b": 1 }, { "a": "Dos", "b": null }, { "a": "Tres", "b": 3 }]);
    let (parts, _) = flowing(&format!("{FIELDS}{detail}"), &rows, json!({}));
    let doc = &parts["word/document.xml"];
    // `validate` checks that every row has all of its columns.
    assert_eq!(doc.matches("<w:tbl>").count(), 1, "{doc}");
    assert_eq!(doc.matches("<w:tr>").count(), 3);
    assert_eq!(doc.matches("<w:gridCol ").count(), 3);
    let cell = doc.split("<w:tc>").nth(1).unwrap();
    assert!(cell.contains("<w:left w:w=\"120\" w:type=\"dxa\"/>"), "the padding: {cell}");
    assert!(doc.contains("<w:trHeight w:val=\"400\" w:hRule=\"atLeast\"/>"), "rows as tall as the report's");
}

/// Word lists count from the number the report prints.
#[test]
fn flowing_word_lists_keep_their_numbers() {
    let detail = r#"<detail><band height="40">
  <textField><reportElement x="0" y="0" width="300" height="20"/><textFieldExpression><![CDATA[$V{REPORT_COUNT} + ". " + $F{a}]]></textFieldExpression></textField>
  <staticText><reportElement x="0" y="20" width="300" height="20"/><text><![CDATA[entre dos]]></text></staticText>
</band></detail>"#;
    let (parts, _) = flowing(&format!("{FIELDS}{detail}"), &numbered_rows(3), json!({}));
    let numbering = &parts["word/numbering.xml"];
    for n in 1..=3 {
        assert!(numbering.contains(&format!("<w:startOverride w:val=\"{n}\"/>")), "{numbering}");
    }
}

/// The background of the report is behind the text of every page.
#[test]
fn flowing_word_has_the_background_behind_the_text() {
    let background = r#"<background><band height="300"><staticText><reportElement x="0" y="100" width="360" height="40"/><text><![CDATA[BORRADOR]]></text></staticText></band></background>"#;
    let (parts, _) = flowing(&format!("{FIELDS}{background}{DETAIL}"), &numbered_rows(40), json!({}));
    assert!(!words(&parts["word/document.xml"]).contains("BORRADOR"));
    let header = part_of(&parts, "header", "default").unwrap();
    assert!(header.contains("behindDoc=\"1\"") && header.contains("descr=\"BORRADOR\""), "{header}");
    assert!(parts.contains_key("word/_rels/header1.xml.rels"));
}

/// The pages of a flowing document are estimated from its heights: rows of the report's height
/// on its pages.
#[test]
fn flowing_word_estimates_its_pages() {
    // 360 points for text on a page: 18 rows of 20.
    for (rows, pages) in [(1, 1), (18, 1), (19, 2), (36, 2), (90, 5)] {
        let (_, estimated) = flowing(&format!("{FIELDS}{DETAIL}"), &numbered_rows(rows), json!({}));
        assert_eq!(estimated, pages, "{rows} rows");
    }
    // The header and the footer take their room: 15 rows.
    let (_, estimated) = flowing(&format!("{FIELDS}{HEADER}{DETAIL}{FOOTER}"), &numbered_rows(45), json!({}));
    assert_eq!(estimated, 3);
}

/// Every fixture flows into a sound package that has all of its text: at least the words of the
/// layout of JasperReports' exporter.
#[test]
fn every_fixture_flows_with_all_of_its_text() {
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let mut names: Vec<String> =
        std::fs::read_dir(fixtures).unwrap().filter_map(|e| e.ok()?.file_name().into_string().ok()).collect();
    names.sort();
    let count = |parts: &HashMap<String, String>| {
        let mut out: HashMap<String, usize> = HashMap::new();
        let text = |n: &str| n == "word/document.xml" || n.starts_with("word/header") || n.starts_with("word/footer");
        for (_, xml) in parts.iter().filter(|(n, _)| text(n)) {
            let said = words(xml);
            // What a background says is in its description.
            let described = xml.split("descr=\"").skip(1).filter_map(|d| d.split('"').next()).collect::<Vec<_>>().join(" ");
            for w in said.split_whitespace().chain(described.split_whitespace()).filter(|w| w.chars().any(char::is_alphabetic)) {
                *out.entry(w.to_string()).or_default() += 1;
            }
        }
        out
    };
    let mut wrong = Vec::new();
    for name in names.iter().filter(|n| *n != "09-large") {
        let (template, rows, dir) = fixture(name);
        let params =
            std::fs::read_to_string(dir.join("params.json")).map(|t| serde_json::from_str(&t).unwrap()).unwrap_or(json!({}));
        let render = |flow: bool| {
            let mut params: serde_json::Value = params.clone();
            params["IS_IGNORE_PAGINATION"] = json!(true);
            Renderer::new().resource_dir(&dir).docx_flow(flow).render_json_as(&template, &rows, &params, Format::Docx)
        };
        let (Ok(flow), Ok(paged)) = (render(true), render(false)) else { continue };
        wrong.extend(validate(&flow).into_iter().map(|e| format!("{name}: {e}")));
        let flow = parts_of(&flow);
        // Word prints a header or footer on every page, given once.
        let repeated: Vec<String> = flow.iter().filter(|(n, _)| **n != "word/document.xml").map(|(_, xml)| words(xml)).collect();
        let (flow, paged) = (count(&flow), count(&parts_of(&paged)));
        for (word, n) in paged {
            let n = if repeated.iter().any(|r| r.split_whitespace().any(|w| w == word)) { 1 } else { n };
            if flow.get(&word).copied().unwrap_or(0) < n {
                wrong.push(format!(
                    "{name}: \"{word}\" {n} times, {} in the flowing document",
                    flow.get(&word).copied().unwrap_or(0)
                ));
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong: {:#?}", wrong.len(), &wrong[..wrong.len().min(60)]);
}
