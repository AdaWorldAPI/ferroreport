using System;
using System.Collections.Generic;
using System.Data.Common;
using System.IO;
using System.Threading;
using System.Threading.Tasks;

namespace CristianEncarnacion.Ferroreport;

/// <summary>
/// One report about to be rendered: its template, rows, parameters and options. Get it from a
/// <see cref="Ferroreport"/>, then call <see cref="RenderAsync"/> or one of the <c>RenderToAsync</c>
/// methods. A <see cref="Report"/> is built by one thread and rendered once.
/// </summary>
public sealed class Report
{
    private readonly Ferroreport _engine;
    private Format? _format;
    private int _rendered;

    internal Report(Ferroreport engine)
    {
        _engine = engine;
    }

    // What the engines read. Exactly one of the first three is set.
    internal string? TemplatePath { get; init; }

    internal string? TemplateText { get; init; }

    internal string? TemplateName { get; init; }

    internal Rows? Data { get; private set; }

    internal Dictionary<string, object?> Parameters { get; } = [];

    internal List<string> ResourceFolders { get; } = [];

    internal List<string> Attachments { get; } = [];

    internal string LocaleTag { get; private set; } = "en_US";

    internal int? PageLimit { get; private set; }

    internal long? RowLimit { get; private set; }

    internal TimeSpan? TimeLimit { get; private set; }

    internal DateTime? Clock { get; private set; }

    internal bool GuardCsv { get; private set; }

    internal bool TagPdf { get; private set; }

    internal bool NumbersAsNumbers { get; private set; }

    internal string? Conformance { get; private set; }

    internal string? UserPassword { get; private set; }

    internal string? OwnerPassword { get; private set; }

    internal string? Allowed { get; private set; }

    /// <summary>
    /// The rows of the report: dictionaries from field name to value (nested dictionaries and lists
    /// feed subreports and tables). They are read one at a time while the report renders, on a
    /// thread of the pool, so a lazy sequence is never held whole in memory.
    /// </summary>
    /// <param name="rows">The rows.</param>
    /// <returns>This report.</returns>
    public Report Rows(IEnumerable<IReadOnlyDictionary<string, object?>> rows)
    {
        ArgumentNullException.ThrowIfNull(rows);
        Data = new Rows.FromSequence(rows);
        return this;
    }

    /// <summary>
    /// The rows of a query, read from the reader as the report needs them: column names are the
    /// field names. The reader stays yours to close; leave it alone until the report is done.
    /// </summary>
    /// <param name="reader">An open reader, before its first row.</param>
    /// <returns>This report.</returns>
    public Report Rows(DbDataReader reader)
    {
        ArgumentNullException.ThrowIfNull(reader);
        Data = new Rows.FromReader(reader);
        return this;
    }

    /// <summary>Sets a report parameter (<c>$P{name}</c> in the template).</summary>
    /// <param name="name">The parameter's name.</param>
    /// <param name="value">Its value, converted as those of the rows are.</param>
    /// <returns>This report.</returns>
    public Report Param(string name, object? value)
    {
        ArgumentNullException.ThrowIfNull(name);
        Parameters[name] = value;
        return this;
    }

    /// <summary>Sets several report parameters.</summary>
    /// <param name="values">Names and values.</param>
    /// <returns>This report.</returns>
    public Report Params(IEnumerable<KeyValuePair<string, object?>> values)
    {
        ArgumentNullException.ThrowIfNull(values);
        foreach (KeyValuePair<string, object?> entry in values)
        {
            Parameters[entry.Key] = entry.Value;
        }

        return this;
    }

    /// <summary>
    /// Number and date formatting: <c>en_US</c> (the default), <c>es_DO</c>, <c>pt_BR</c>,
    /// <c>de_CH</c>... <c>es-DO</c>, as <see cref="System.Globalization.CultureInfo.Name"/> writes it,
    /// works too. The culture of the thread plays no part.
    /// </summary>
    /// <param name="tag">The locale.</param>
    /// <returns>This report.</returns>
    public Report Locale(string tag)
    {
        ArgumentException.ThrowIfNullOrEmpty(tag);
        LocaleTag = tag;
        return this;
    }

    /// <summary>The output format. Without it, <see cref="RenderToAsync(string, CancellationToken)"/> goes by the file's extension and everything else gives PDF.</summary>
    /// <param name="format">The format.</param>
    /// <returns>This report.</returns>
    public Report Format(Format format)
    {
        _format = format;
        return this;
    }

    /// <summary>An extra folder for images and subreports (local engine; a server has its own). The template's folder is always searched.</summary>
    /// <param name="folder">The folder.</param>
    /// <returns>This report.</returns>
    public Report Resources(string folder)
    {
        ArgumentException.ThrowIfNullOrEmpty(folder);
        ResourceFolders.Add(folder);
        return this;
    }

    /// <summary>Stops with a <see cref="FerroreportException"/> if the report goes over this many pages (local engine; a server has its own limit).</summary>
    /// <param name="pages">The most pages.</param>
    /// <returns>This report.</returns>
    public Report MaxPages(int pages)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(pages);
        PageLimit = pages;
        return this;
    }

    /// <summary>
    /// Stops with a <see cref="FerroreportException"/> if the report reads more than this many rows,
    /// those of its subreports, tables, lists, charts and crosstabs included (local engine; a server
    /// has its own limit). A report that reads many rows but prints few pages, such as a summary of
    /// totals, stops here and not at <see cref="MaxPages"/>.
    /// </summary>
    /// <param name="rows">The most rows.</param>
    /// <returns>This report.</returns>
    public Report MaxRows(long rows)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(rows);
        RowLimit = rows;
        return this;
    }

    /// <summary>
    /// Stops with a <see cref="FerroreportException"/> if rendering takes longer than this. It counts
    /// the time your rows take to arrive.
    /// </summary>
    /// <param name="longest">The longest a render may take.</param>
    /// <returns>This report.</returns>
    public Report Timeout(TimeSpan longest)
    {
        ArgumentOutOfRangeException.ThrowIfLessThanOrEqual(longest, TimeSpan.Zero);
        TimeLimit = longest;
        return this;
    }

    /// <summary>Fixes the value of <c>new Date()</c> in the template's expressions, for reproducible output.</summary>
    /// <param name="now">The date and time to print, to the second.</param>
    /// <returns>This report.</returns>
    public Report Now(DateTime now)
    {
        Clock = now;
        return this;
    }

    /// <summary>
    /// Writes PDF/A, for archiving: <c>"2b"</c>, <c>"2u"</c>, <c>"2a"</c>, <c>"3b"</c>, <c>"3u"</c> or
    /// <c>"3a"</c> (level a is also tagged). Every font must be inside the document.
    /// </summary>
    /// <param name="conformance">The part and level.</param>
    /// <returns>This report.</returns>
    public Report PdfA(string conformance)
    {
        ArgumentException.ThrowIfNullOrEmpty(conformance);
        Conformance = conformance;
        return this;
    }

    /// <summary>
    /// Encrypts the PDF (AES-256). The passwords reach the local engine through its environment, not
    /// its command line.
    /// </summary>
    /// <param name="user">Opens the document; <c>""</c> opens it without asking.</param>
    /// <param name="owner">Lifts the permissions; null for none.</param>
    /// <returns>This report.</returns>
    public Report Password(string user, string? owner = null)
    {
        ArgumentNullException.ThrowIfNull(user);
        UserPassword = user;
        OwnerPassword = owner;
        return this;
    }

    /// <summary>
    /// What readers allow in an encrypted PDF without the owner password: <c>"print"</c>,
    /// <c>"copy"</c>, <c>"modify"</c>, <c>"annotate"</c>, <c>"fill"</c>, <c>"accessibility"</c>,
    /// <c>"assemble"</c> or <c>"all"</c>. Encrypts the PDF.
    /// </summary>
    /// <param name="permissions">What is allowed.</param>
    /// <returns>This report.</returns>
    public Report Permissions(params string[] permissions)
    {
        ArgumentNullException.ThrowIfNull(permissions);
        Allowed = string.Join(',', permissions);
        return this;
    }

    /// <summary>Carries a file inside the PDF (PDF/A-3 allows it), such as the XML of an electronic invoice. Local engine only.</summary>
    /// <param name="file">The file.</param>
    /// <returns>This report.</returns>
    /// <exception cref="InvalidOperationException">The engine is a server, which takes no attachments.</exception>
    public Report Attach(string file)
    {
        ArgumentException.ThrowIfNullOrEmpty(file);
        if (_engine.Address is not null)
        {
            throw new InvalidOperationException("attachments need the local engine: a server does not take them");
        }

        Attachments.Add(file);
        return this;
    }

    /// <summary>In PDF, says what the content is (tagged PDF), for screen readers: texts as paragraphs, images as figures.</summary>
    /// <param name="on">Whether to.</param>
    /// <returns>This report.</returns>
    public Report Tagged(bool on = true)
    {
        TagPdf = on;
        return this;
    }

    /// <summary>In CSV, puts an apostrophe before values a spreadsheet would run as a formula. Use it when the data comes from other people.</summary>
    /// <param name="on">Whether to.</param>
    /// <returns>This report.</returns>
    public Report CsvSafe(bool on = true)
    {
        GuardCsv = on;
        return this;
    }

    /// <summary>In Excel and ODS, writes numbers as numbers instead of as the formatted text.</summary>
    /// <param name="on">Whether to.</param>
    /// <returns>This report.</returns>
    public Report XlsxNumbers(bool on = true)
    {
        NumbersAsNumbers = on;
        return this;
    }

    /// <summary>Renders the report and returns the document's bytes.</summary>
    /// <param name="cancellationToken">Stops the render.</param>
    /// <returns>The document.</returns>
    /// <exception cref="FerroreportException">The report could not be rendered.</exception>
    /// <exception cref="OperationCanceledException"><paramref name="cancellationToken"/> was cancelled.</exception>
    public async Task<byte[]> RenderAsync(CancellationToken cancellationToken = default)
    {
        using var document = new MemoryStream();
        await RunAsync(document, _format ?? default(Format), cancellationToken).ConfigureAwait(false);
        return document.ToArray();
    }

    /// <summary>
    /// Renders the report to a stream as it is made (an HTTP response, for example); the stream is
    /// not closed. If rendering fails part of the way, what was already written stays written: use
    /// <see cref="RenderAsync"/> when the document must arrive whole or not at all.
    /// </summary>
    /// <param name="output">Where to write the document.</param>
    /// <param name="cancellationToken">Stops the render.</param>
    /// <returns>A task that ends with the document.</returns>
    /// <exception cref="FerroreportException">The report could not be rendered or written.</exception>
    /// <exception cref="OperationCanceledException"><paramref name="cancellationToken"/> was cancelled.</exception>
    public Task RenderToAsync(Stream output, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(output);
        return RunAsync(output, _format ?? default(Format), cancellationToken);
    }

    /// <summary>
    /// Renders the report to a file, page by page. The format follows the extension (<c>.pdf</c>,
    /// <c>.xlsx</c>, <c>.docx</c>, <c>.pptx</c>, <c>.ods</c>, <c>.odt</c>, <c>.csv</c>, <c>.html</c>)
    /// unless <see cref="Format"/> was called. If rendering fails, no file is left behind and one that
    /// was there before stays as it was.
    /// </summary>
    /// <param name="path">The file to write.</param>
    /// <param name="cancellationToken">Stops the render.</param>
    /// <returns>A task that ends with the file.</returns>
    /// <exception cref="FerroreportException">The report could not be rendered or written.</exception>
    /// <exception cref="OperationCanceledException"><paramref name="cancellationToken"/> was cancelled.</exception>
    public async Task RenderToAsync(string path, CancellationToken cancellationToken = default)
    {
        ArgumentException.ThrowIfNullOrEmpty(path);
        string file = Path.GetFullPath(path);
        Format format = _format ?? Formats.Of(file);
        string part = file + "." + Path.GetRandomFileName() + ".part";
        bool done = false;
        try
        {
            var output = new FileStream(part, new FileStreamOptions
            {
                Mode = FileMode.CreateNew,
                Access = FileAccess.Write,
                Options = FileOptions.Asynchronous,
                BufferSize = 0, // The document already arrives in large pieces.
            });
            await using (output.ConfigureAwait(false))
            {
                await RunAsync(output, format, cancellationToken).ConfigureAwait(false);
            }

            File.Move(part, file, overwrite: true);
            done = true;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            throw new FerroreportException($"cannot write {file}: {e.Message}", e);
        }
        finally
        {
            if (!done)
            {
                Files.Delete(part);
            }
        }
    }

    private async Task RunAsync(Stream output, Format format, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
        if (Interlocked.Exchange(ref _rendered, 1) != 0)
        {
            // The rows may be a cursor already at its end: a second document would come out empty.
            throw new InvalidOperationException("a Report renders once: make another one from the engine");
        }

        if (_engine.Address is null)
        {
            await LocalEngine.RunAsync(_engine, this, output, format, cancel).ConfigureAwait(false);
        }
        else
        {
            await ServerEngine.RunAsync(_engine, this, output, format, cancel).ConfigureAwait(false);
        }
    }
}
