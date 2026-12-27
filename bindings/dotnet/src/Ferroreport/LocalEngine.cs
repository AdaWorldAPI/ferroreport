using System;
using System.Collections.ObjectModel;
using System.ComponentModel;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Text;
using System.Threading;
using System.Threading.Tasks;

namespace CristianEncarnacion.Ferroreport;

/// <summary>
/// The engine as a child process: rows go in through its standard input as they are read, and the
/// document comes out through its standard output as it is made. The two (and its error output) are
/// attended at the same time, so neither side ever waits for a full pipe.
/// </summary>
internal static class LocalEngine
{
    /// <summary>How long after the time limit the engine has to say so itself.</summary>
    private static readonly TimeSpan Grace = TimeSpan.FromSeconds(1);

    public static async Task RunAsync(Ferroreport engine, Report report, Stream output, Format format, CancellationToken cancel)
    {
        string binary = engine.Binary ?? await Binary.LocateAsync(cancel).ConfigureAwait(false);
        string folder;
        try
        {
            // Everything temporary goes here, the engine's own files too: a render that is stopped
            // leaves nothing behind. Only this user can read it.
            folder = Directory.CreateTempSubdirectory("ferroreport-").FullName;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            throw new FerroreportException("cannot create a temporary folder: " + e.Message, e);
        }

        try
        {
            ProcessStartInfo start = await PrepareAsync(binary, report, format, folder, cancel).ConfigureAwait(false);
            await RunAsync(start, report, output, cancel).ConfigureAwait(false);
        }
        finally
        {
            Files.DeleteFolder(folder);
        }
    }

    private static async Task<ProcessStartInfo> PrepareAsync(string binary, Report report, Format format, string folder, CancellationToken cancel)
    {
        var start = new ProcessStartInfo(binary)
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
        };
        string template;
        if (report.TemplatePath is null)
        {
            template = Path.Combine(folder, "template.jrxml");
            await File.WriteAllTextAsync(template, report.TemplateText, cancel).ConfigureAwait(false);
        }
        else
        {
            // Whole, so that no name can be taken for an option.
            template = Path.GetFullPath(report.TemplatePath);
        }

        Collection<string> args = start.ArgumentList;
        void Add(string option, string value)
        {
            args.Add(option);
            args.Add(value);
        }

        args.Add("render");
        args.Add(template);
        Add("-o", "-");
        Add("-f", format.Id());
        args.Add("-q");
        Add("-l", report.LocaleTag);
        if (report.Data is not null)
        {
            Add("-d", "-");
        }

        if (report.Parameters.Count > 0)
        {
            string file = Path.Combine(folder, "params.json");
            await File.WriteAllTextAsync(file, JsonLines.Text(report.Parameters), cancel).ConfigureAwait(false);
            Add("-p", file);
        }

        foreach (string directory in report.ResourceFolders)
        {
            Add("-r", Path.GetFullPath(directory));
        }

        if (report.PageLimit is int pages)
        {
            Add("--max-pages", pages.ToString(CultureInfo.InvariantCulture));
        }

        if (report.RowLimit is long rows)
        {
            Add("--max-rows", rows.ToString(CultureInfo.InvariantCulture));
        }

        if (report.TimeLimit is TimeSpan longest)
        {
            Add("--timeout", Seconds(longest));
        }

        if (report.Clock is DateTime now)
        {
            Add("--now", now.ToString("yyyy-MM-dd'T'HH':'mm':'ss", CultureInfo.InvariantCulture));
        }

        if (report.TagPdf)
        {
            args.Add("--tagged");
        }

        if (report.Conformance is not null)
        {
            Add("--pdfa", report.Conformance);
        }

        if (report.Allowed is not null)
        {
            Add("--permissions", report.Allowed);
        }

        foreach (string file in report.Attachments)
        {
            Add("--attach", Path.GetFullPath(file));
        }

        if (report.GuardCsv)
        {
            args.Add("--csv-safe");
        }

        if (report.NumbersAsNumbers)
        {
            args.Add("--xlsx-numbers");
        }

        // The passwords are this report's, or none: never what this process happens to have.
        SetOrRemove(start, "FERROREPORT_PDF_USER_PASSWORD", report.UserPassword);
        SetOrRemove(start, "FERROREPORT_PDF_OWNER_PASSWORD", report.OwnerPassword);
        foreach (string name in OperatingSystem.IsWindows() ? new[] { "TMP", "TEMP" } : ["TMPDIR"])
        {
            start.Environment[name] = folder;
        }

        return start;
    }

    private static void SetOrRemove(ProcessStartInfo start, string name, string? value)
    {
        if (value is null)
        {
            start.Environment.Remove(name);
        }
        else
        {
            start.Environment[name] = value;
        }
    }

    private static async Task RunAsync(ProcessStartInfo start, Report report, Stream output, CancellationToken cancel)
    {
        using var process = new Process { StartInfo = start };
        try
        {
            process.Start();
        }
        catch (Exception e) when (e is Win32Exception or IOException)
        {
            throw new FerroreportException($"cannot run the ferroreport engine at {start.FileName}: {e.Message}", e);
        }

        // Whatever stops the render (the caller, the clock, rows or an output that fail) kills the
        // engine: its pipes close, and everything that was waiting for them ends.
        using CancellationTokenSource stop = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        using CancellationTokenRegistration kill = stop.Token.UnsafeRegister(static p => Kill((Process)p!), process);
        using Timer? clock = StartClock(report.TimeLimit, stop, out Func<bool> late);

        Task<Exception?> rows = Task.Run(() => FeedAsync(process, report.Data, stop), CancellationToken.None);
        Task<string> errors = ReadAsync(process.StandardError.BaseStream);
        Exception? failed = null;
        try
        {
            await Files.CopyAsync(process.StandardOutput.BaseStream, output, stop.Token).ConfigureAwait(false);
        }
        catch (Exception e)
        {
            failed = e;
            await stop.CancelAsync().ConfigureAwait(false);
        }

        await process.WaitForExitAsync(CancellationToken.None).ConfigureAwait(false);
        int status = process.ExitCode;
        bool tooLate = late();

        // The engine is done. Rows still being read are not needed: the caller gets them back only
        // when nobody is reading them.
        await stop.CancelAsync().ConfigureAwait(false);
        Exception? rowsFailed = await rows.ConfigureAwait(false);
        string message = await errors.ConfigureAwait(false);
        if (failed is null && rowsFailed is null && status == 0)
        {
            return;
        }

        cancel.ThrowIfCancellationRequested();
        if (rowsFailed is not null)
        {
            throw new FerroreportException(rowsFailed.Message, rowsFailed.InnerException);
        }

        if (failed is OutputException { InnerException: OperationCanceledException stopped } && !tooLate)
        {
            // The output has a cancellation of its own, such as an HTTP client that left.
            throw new OperationCanceledException("the output was cancelled", stopped, stopped.CancellationToken);
        }

        if (failed is OutputException && !tooLate)
        {
            throw new FerroreportException(failed.Message, failed.InnerException);
        }

        if (tooLate)
        {
            throw TooLong(report.TimeLimit!.Value);
        }

        throw new FerroreportException(Error(message, status), failed);
    }

    public static FerroreportException TooLong(TimeSpan limit) =>
        new($"limit exceeded: rendering took longer than {Seconds(limit)} s", new TimeoutException());

    private static string Seconds(TimeSpan time) => time.TotalSeconds.ToString("0.#######", CultureInfo.InvariantCulture);

    /// <summary>
    /// The engine keeps the time itself, but not while it waits for a row: this is for rows that
    /// don't come.
    /// </summary>
    private static Timer? StartClock(TimeSpan? limit, CancellationTokenSource stop, out Func<bool> late)
    {
        int rang = 0;
        late = () => Volatile.Read(ref rang) != 0;
        if (limit is not TimeSpan longest || longest + Grace >= TimeSpan.FromDays(49))
        {
            return null;
        }

        return new Timer(
            _ =>
            {
                Volatile.Write(ref rang, 1);
                try
                {
                    stop.Cancel();
                }
                catch (ObjectDisposedException)
                {
                    // The report was done just now.
                }
            },
            null,
            longest + Grace,
            Timeout.InfiniteTimeSpan);
    }

    /// <summary>Writes the rows as JSON, one per line, as the engine asks for them. Returns why they failed.</summary>
    private static async Task<Exception?> FeedAsync(Process process, Rows? rows, CancellationTokenSource stop)
    {
        // The stream itself: the writer around it would use the console's encoding.
        Stream input = process.StandardInput.BaseStream;
        try
        {
            if (rows is not null)
            {
                using var lines = new JsonLines();
                if (await rows.SendAsync(lines, input, stop.Token).ConfigureAwait(false) == 0)
                {
                    // Nothing at all is not JSON for the engine.
                    await input.WriteAsync("[]"u8.ToArray(), stop.Token).ConfigureAwait(false);
                }
            }

            return null;
        }
        catch (RowsException e) when (!stop.IsCancellationRequested)
        {
            // Killed before its input closes: a report of half the rows would be a wrong report.
            await stop.CancelAsync().ConfigureAwait(false);
            return e;
        }
        catch (Exception e) when (e is IOException or OperationCanceledException or RowsException)
        {
            // The engine closed its input: it stopped (an error it reports itself), was stopped, or
            // needed no more rows.
            return null;
        }
        finally
        {
            try
            {
                await input.DisposeAsync().ConfigureAwait(false);
            }
            catch (IOException)
            {
            }
        }
    }

    private static async Task<string> ReadAsync(Stream errors)
    {
        using var text = new MemoryStream();
        try
        {
            await errors.CopyToAsync(text).ConfigureAwait(false);
        }
        catch (IOException)
        {
            // Nothing more to read.
        }

        return Encoding.UTF8.GetString(text.GetBuffer(), 0, (int)text.Length).Trim();
    }

    /// <summary>The engine's last word is a line that starts with "error: " (warnings may come before it).</summary>
    internal static string Error(string text, int status)
    {
        const string Mark = "error: ";
        int at = text.StartsWith(Mark, StringComparison.Ordinal) ? 0 : text.LastIndexOf("\n" + Mark, StringComparison.Ordinal) + 1;
        if (string.CompareOrdinal(text, at, Mark, 0, Mark.Length) == 0)
        {
            return text[(at + Mark.Length)..];
        }

        return text.Length > 0 ? text : string.Create(CultureInfo.InvariantCulture, $"the engine stopped with status {status}");
    }

    private static void Kill(Process process)
    {
        try
        {
            // With its children: FERROREPORT_BIN may be a script that runs the engine.
            process.Kill(entireProcessTree: true);
        }
        catch (Exception e) when (e is InvalidOperationException or Win32Exception or AggregateException or NotSupportedException)
        {
            // It ended by itself.
        }
    }
}
