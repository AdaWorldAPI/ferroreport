import com.fasterxml.jackson.databind.JsonNode;
import com.fasterxml.jackson.databind.ObjectMapper;
import net.sf.jasperreports.engine.*;
import net.sf.jasperreports.engine.data.JRMapCollectionDataSource;
import java.io.File;
import java.math.BigDecimal;
import java.text.SimpleDateFormat;
import java.util.*;

/**
 * Reference renderer: compiles a JRXML with JasperReports, fills it with rows from a JSON
 * array (field values converted to each field's declared class) and exports a PDF.
 * Usage: Oracle <report.jrxml> <data.json|-> <out.pdf|out.xlsx|out.docx|out.pptx|out.ods|out.odt|out.rtf|out.csv|out.jrpxml> [params.json]
 */
public class Oracle {
    public static void main(String[] args) throws Exception {
        ObjectMapper mapper = new ObjectMapper();
        long t0 = System.nanoTime();
        // Subreports: compile every other .jrxml next to the main template into a .jasper file,
        // since JasperReports loads subreports in compiled form.
        File main = new File(args[0]).getAbsoluteFile();
        File[] siblings = main.getParentFile().listFiles((d, n) -> n.endsWith(".jrxml"));
        if (siblings != null) for (File f : siblings) {
            if (f.equals(main)) continue;
            String out = f.getPath().substring(0, f.getPath().length() - 6) + ".jasper";
            JasperCompileManager.compileReportToFile(f.getPath(), out);
        }
        JasperReport report = JasperCompileManager.compileReport(args[0]);
        long t1 = System.nanoTime();
        Map<String, Class<?>> types = new HashMap<>();
        if (report.getFields() != null) for (JRField f : report.getFields()) types.put(f.getName(), f.getValueClass());
        // A REPORT_TIME_ZONE in the parameters is the machine's zone too, as ferroreport reads
        // the dates of the rows: on the report's clock.
        JsonNode given = args.length > 3 ? mapper.readTree(new File(args[3])).get(JRParameter.REPORT_TIME_ZONE) : null;
        if (given != null && given.isTextual()) {
            ZONE = TimeZone.getTimeZone(given.asText());
            TimeZone.setDefault(ZONE);
        } else {
            // Without one, the report fills in the zone its template (or jasperreports.properties)
            // names in net.sf.jasperreports.default.timezone, if any: that one then.
            String named = JRPropertiesUtil.getInstance(DefaultJasperReportsContext.getInstance())
                .getProperty(report, "net.sf.jasperreports.default.timezone");
            if (named != null && !named.isEmpty()) {
                ZONE = TimeZone.getTimeZone(named);
                TimeZone.setDefault(ZONE);
            }
        }
        List<Map<String, ?>> rows = new ArrayList<>();
        if (!args[1].equals("-")) {
            for (JsonNode row : mapper.readTree(new File(args[1]))) {
                Map<String, Object> m = new HashMap<>();
                row.fields().forEachRemaining(e -> m.put(e.getKey(), convert(e.getValue(), types.get(e.getKey()))));
                rows.add(m);
            }
        }
        Map<String, Object> params = new HashMap<>();
        // Leave REPORT_LOCALE to JasperReports (default.locale, then the JVM's en_US).
        params.put(JRParameter.REPORT_TIME_ZONE, ZONE);
        if (args.length > 3) {
            Map<String, Class<?>> ptypes = new HashMap<>();
            for (JRParameter p : report.getParameters()) ptypes.put(p.getName(), p.getValueClass());
            mapper.readTree(new File(args[3])).fields().forEachRemaining(e -> params.put(e.getKey(), convert(e.getValue(), ptypes.get(e.getKey()))));
        }
        JRDataSource ds = args[1].equals("-") ? new JREmptyDataSource(0) : new JRMapCollectionDataSource(rows);
        JasperPrint print = JasperFillManager.fillReport(report, params, ds);
        long t2 = System.nanoTime();
        if (args[2].endsWith(".xlsx")) {
            net.sf.jasperreports.engine.export.ooxml.JRXlsxExporter x = new net.sf.jasperreports.engine.export.ooxml.JRXlsxExporter();
            x.setExporterInput(new net.sf.jasperreports.export.SimpleExporterInput(print));
            x.setExporterOutput(new net.sf.jasperreports.export.SimpleOutputStreamExporterOutput(args[2]));
            x.exportReport();
        } else if (args[2].endsWith(".docx")) {
            net.sf.jasperreports.engine.export.ooxml.JRDocxExporter x = new net.sf.jasperreports.engine.export.ooxml.JRDocxExporter();
            x.setExporterInput(new net.sf.jasperreports.export.SimpleExporterInput(print));
            x.setExporterOutput(new net.sf.jasperreports.export.SimpleOutputStreamExporterOutput(args[2]));
            x.exportReport();
        } else if (args[2].endsWith(".pptx")) {
            net.sf.jasperreports.engine.export.ooxml.JRPptxExporter x = new net.sf.jasperreports.engine.export.ooxml.JRPptxExporter();
            x.setExporterInput(new net.sf.jasperreports.export.SimpleExporterInput(print));
            x.setExporterOutput(new net.sf.jasperreports.export.SimpleOutputStreamExporterOutput(args[2]));
            x.exportReport();
        } else if (args[2].endsWith(".ods")) {
            net.sf.jasperreports.engine.export.oasis.JROdsExporter x = new net.sf.jasperreports.engine.export.oasis.JROdsExporter();
            x.setExporterInput(new net.sf.jasperreports.export.SimpleExporterInput(print));
            x.setExporterOutput(new net.sf.jasperreports.export.SimpleOutputStreamExporterOutput(args[2]));
            x.exportReport();
        } else if (args[2].endsWith(".odt")) {
            net.sf.jasperreports.engine.export.oasis.JROdtExporter x = new net.sf.jasperreports.engine.export.oasis.JROdtExporter();
            x.setExporterInput(new net.sf.jasperreports.export.SimpleExporterInput(print));
            x.setExporterOutput(new net.sf.jasperreports.export.SimpleOutputStreamExporterOutput(args[2]));
            x.exportReport();
        } else if (args[2].endsWith(".rtf")) {
            net.sf.jasperreports.engine.export.JRRtfExporter x = new net.sf.jasperreports.engine.export.JRRtfExporter();
            x.setExporterInput(new net.sf.jasperreports.export.SimpleExporterInput(print));
            x.setExporterOutput(new net.sf.jasperreports.export.SimpleWriterExporterOutput(args[2]));
            x.exportReport();
        } else if (args[2].endsWith(".jrpxml")) {
            // The filled print (elements, frames and their boxes), for debugging exporters.
            net.sf.jasperreports.engine.JasperExportManager.exportReportToXmlFile(print, args[2], false);
        } else if (args[2].endsWith(".csv")) {
            net.sf.jasperreports.engine.export.JRCsvExporter x = new net.sf.jasperreports.engine.export.JRCsvExporter();
            x.setExporterInput(new net.sf.jasperreports.export.SimpleExporterInput(print));
            x.setExporterOutput(new net.sf.jasperreports.export.SimpleWriterExporterOutput(args[2]));
            x.exportReport();
        } else {
            JasperExportManager.exportReportToPdfFile(print, args[2]);
        }
        long t3 = System.nanoTime();
        System.err.printf("compile_ms=%.1f fill_ms=%.1f export_ms=%.1f pages=%d%n",
            (t1 - t0) / 1e6, (t2 - t1) / 1e6, (t3 - t2) / 1e6, print.getPages().size());
    }

    static TimeZone ZONE = TimeZone.getTimeZone("UTC");

    static Object convert(JsonNode v, Class<?> type) {
        if (v == null || v.isNull()) return null;
        if (v.isArray() && (type == null || type == Object.class || java.util.Collection.class.isAssignableFrom(type))) {
            // Nested rows for subreports (JRMapCollectionDataSource): plain Java values.
            List<Map<String, ?>> list = new ArrayList<>();
            for (JsonNode item : v) {
                Map<String, Object> m = new HashMap<>();
                item.fields().forEachRemaining(e -> {
                    JsonNode x = e.getValue();
                    Object o = x.isNull() ? null : x.isInt() ? (Object) x.asInt() : x.isIntegralNumber() ? (Object) x.asLong()
                        : x.isNumber() ? (Object) x.asDouble() : x.isBoolean() ? (Object) x.asBoolean() : x.asText();
                    m.put(e.getKey(), o);
                });
                list.add(m);
            }
            return list;
        }
        if (type == null || type == Object.class) {
            if (v.isTextual()) return v.asText();
            if (v.isIntegralNumber()) return v.asLong();
            if (v.isNumber()) return v.asDouble();
            if (v.isBoolean()) return v.asBoolean();
            return v.toString();
        }
        try {
            if (type == String.class) return v.asText();
            if (type == Integer.class) return v.asInt();
            if (type == Long.class) return v.asLong();
            if (type == Short.class) return (short) v.asInt();
            if (type == Byte.class) return (byte) v.asInt();
            if (type == java.math.BigInteger.class) return v.isIntegralNumber() ? v.bigIntegerValue() : new java.math.BigInteger(v.asText());
            if (type == Double.class) return v.asDouble();
            if (type == Float.class) return (float) v.asDouble();
            if (type == BigDecimal.class) return new BigDecimal(v.asText());
            if (type == Boolean.class) return v.asBoolean();
            if (type == TimeZone.class) return TimeZone.getTimeZone(v.asText());
            if (type == Locale.class) return Locale.forLanguageTag(v.asText().replace('_', '-'));
            if (Date.class.isAssignableFrom(type)) {
                String s = v.asText();
                if (type == java.sql.Time.class) {
                    if (v.isIntegralNumber()) return new java.sql.Time(v.asLong());
                    java.time.LocalTime t = java.time.format.DateTimeFormatter.ISO_TIME.parse(s, java.time.LocalTime::from);
                    return new java.sql.Time(t.atDate(java.time.LocalDate.EPOCH).atZone(ZONE.toZoneId()).toInstant().toEpochMilli());
                }
                if (v.isIntegralNumber()) return new Date(v.asLong());
                Date d;
                try {
                    SimpleDateFormat f = new SimpleDateFormat(s.length() > 10 ? "yyyy-MM-dd'T'HH:mm:ss" : "yyyy-MM-dd");
                    f.setTimeZone(ZONE);
                    d = f.parse(s);
                } catch (java.text.ParseException e) {
                    // With no seconds, as java.time writes them when they are zero; the date and
                    // time are the ones written, whatever the offset, as ferroreport reads them.
                    java.time.LocalDateTime t = java.time.format.DateTimeFormatter.ISO_DATE_TIME.parse(s, java.time.LocalDateTime::from);
                    d = Date.from(t.atZone(ZONE.toZoneId()).toInstant());
                }
                if (type == java.sql.Timestamp.class) return new java.sql.Timestamp(d.getTime());
                if (type == java.sql.Date.class) return new java.sql.Date(d.getTime());
                return d;
            }
        } catch (Exception e) { throw new RuntimeException("cannot convert " + v + " to " + type, e); }
        return v.asText();
    }
}
