using System;
using System.IO;

namespace CristianEncarnacion.Ferroreport;

/// <summary>What a report is rendered to. <see cref="Formats"/> has the media type of each one.</summary>
public enum Format
{
    /// <summary>A PDF document.</summary>
    Pdf,

    /// <summary>An Excel workbook, laid out like JasperReports' XLSX exporter.</summary>
    Xlsx,

    /// <summary>Comma-separated values, laid out like JasperReports' CSV exporter.</summary>
    Csv,

    /// <summary>A web page that looks like the PDF, for previews.</summary>
    Html,

    /// <summary>A Word document, laid out like JasperReports' DOCX exporter.</summary>
    Docx,

    /// <summary>An OpenDocument spreadsheet (LibreOffice Calc), laid out like JasperReports' ODS exporter.</summary>
    Ods,

    /// <summary>An OpenDocument text document (LibreOffice Writer), laid out like JasperReports' ODT exporter.</summary>
    Odt,

    /// <summary>A PowerPoint presentation, a slide per page, laid out like JasperReports' PPTX exporter.</summary>
    Pptx,
}

/// <summary>What there is to know about each <see cref="Format"/>.</summary>
public static class Formats
{
    /// <summary>The name the engine knows the format by, which is also its file extension: <c>pdf</c>, <c>xlsx</c>...</summary>
    /// <param name="format">The format.</param>
    /// <returns>The name, in lower case.</returns>
    public static string Id(this Format format) => format switch
    {
        Format.Pdf => "pdf",
        Format.Xlsx => "xlsx",
        Format.Csv => "csv",
        Format.Html => "html",
        Format.Docx => "docx",
        Format.Ods => "ods",
        Format.Odt => "odt",
        Format.Pptx => "pptx",
        _ => throw new ArgumentOutOfRangeException(nameof(format), format, "not a format"),
    };

    /// <summary>The media type to send the document with (<c>Content-Type</c>).</summary>
    /// <param name="format">The format.</param>
    /// <returns>The media type, such as <c>application/pdf</c>.</returns>
    public static string MediaType(this Format format) => format switch
    {
        Format.Pdf => "application/pdf",
        Format.Xlsx => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        Format.Csv => "text/csv; charset=utf-8",
        Format.Html => "text/html; charset=utf-8",
        Format.Docx => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        Format.Ods => "application/vnd.oasis.opendocument.spreadsheet",
        Format.Odt => "application/vnd.oasis.opendocument.text",
        Format.Pptx => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => throw new ArgumentOutOfRangeException(nameof(format), format, "not a format"),
    };

    /// <summary>The format a file name asks for by its extension; PDF when it does not say.</summary>
    /// <param name="fileName">A file name or path.</param>
    /// <returns>The format.</returns>
    public static Format Of(string fileName)
    {
        ArgumentNullException.ThrowIfNull(fileName);
        return Path.GetExtension(fileName).ToUpperInvariant() switch
        {
            ".XLSX" => Format.Xlsx,
            ".CSV" => Format.Csv,
            ".HTML" or ".HTM" => Format.Html,
            ".DOCX" => Format.Docx,
            ".ODS" => Format.Ods,
            ".ODT" => Format.Odt,
            ".PPTX" => Format.Pptx,
            _ => Format.Pdf,
        };
    }
}
