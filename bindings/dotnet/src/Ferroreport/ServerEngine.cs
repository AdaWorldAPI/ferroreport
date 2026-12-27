using System;
using System.Globalization;
using System.IO;
using System.Net;
using System.Net.Http;
using System.Net.Http.Headers;
using System.Text;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;

namespace CristianEncarnacion.Ferroreport;

/// <summary>
/// The engine as a server: the request on the first line, then one row per line. The rows leave as
/// they are read (from a query, say) and the server reads them as the report needs them, so neither
/// side ever holds them all.
/// </summary>
internal static class ServerEngine
{
    private static readonly HttpClient Http = new(new SocketsHttpHandler
    {
        AllowAutoRedirect = false,
        ConnectTimeout = TimeSpan.FromSeconds(10),
        // So that a server that moves (a new container) is found again.
        PooledConnectionLifetime = TimeSpan.FromMinutes(5),
    })
    {
        // A large report takes as long as it takes: Report.Timeout is the limit.
        Timeout = Timeout.InfiniteTimeSpan,
    };

    public static async Task RunAsync(Ferroreport engine, Report report, Stream output, Format format, CancellationToken cancel)
    {
        using CancellationTokenSource stop = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        if (report.TimeLimit is TimeSpan longest && longest < TimeSpan.FromDays(49))
        {
            stop.CancelAfter(longest);
        }

        Uri address = engine.Address!;
        using var lines = new JsonLines();
        await HeadAsync(lines, report, format, stop.Token).ConfigureAwait(false);
        using var body = new Body(lines, report.Data);
        using var request = new HttpRequestMessage(HttpMethod.Post, address.GetLeftPart(UriPartial.Path).TrimEnd('/') + "/render")
        {
            Version = HttpVersion.Version11,
            Content = body,
        };
        if (engine.Token is not null)
        {
            request.Headers.Authorization = new AuthenticationHeaderValue("Bearer", engine.Token);
        }

        try
        {
            using HttpResponseMessage response = await Http.SendAsync(request, HttpCompletionOption.ResponseHeadersRead, stop.Token).ConfigureAwait(false);
            if (response.StatusCode != HttpStatusCode.OK)
            {
                string text = await response.Content.ReadAsStringAsync(stop.Token).ConfigureAwait(false);
                throw new FerroreportException(ErrorOf(text, (int)response.StatusCode));
            }

            Stream document = await response.Content.ReadAsStreamAsync(stop.Token).ConfigureAwait(false);
            await Files.CopyAsync(document, output, stop.Token).ConfigureAwait(false);
        }
        catch (Exception e) when (e is not FerroreportException)
        {
            bool late = stop.IsCancellationRequested;
            await stop.CancelAsync().ConfigureAwait(false);
            Exception? rows = await body.EndAsync().ConfigureAwait(false);
            cancel.ThrowIfCancellationRequested();
            throw (rows, late, e) switch
            {
                (not null, _, _) => new FerroreportException(rows.Message, rows.InnerException),
                (_, true, _) => LocalEngine.TooLong(report.TimeLimit!.Value),
                (_, _, OutputException { InnerException: OperationCanceledException c }) => new OperationCanceledException("the output was cancelled", c, c.CancellationToken),
                (_, _, OutputException) => new FerroreportException(e.Message, e.InnerException),
                (_, _, HttpRequestException or IOException) => new FerroreportException($"cannot reach the ferroreport server at {address}: {(e.InnerException ?? e).Message}", e),
                _ => new FerroreportException(e.Message, e),
            };
        }
        finally
        {
            // The caller gets the rows back only when nobody is reading them.
            await stop.CancelAsync().ConfigureAwait(false);
            await body.EndAsync().ConfigureAwait(false);
        }
    }

    /// <summary>Everything but the rows, on the first line.</summary>
    private static async Task HeadAsync(JsonLines lines, Report report, Format format, CancellationToken cancel)
    {
        string? template = report.TemplateText;
        if (report.TemplatePath is not null)
        {
            try
            {
                template = await File.ReadAllTextAsync(report.TemplatePath, cancel).ConfigureAwait(false);
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                throw new FerroreportException($"{report.TemplatePath}: {e.Message}", e);
            }
        }

        Utf8JsonWriter json = lines.Json;
        json.WriteStartObject();
        if (template is not null)
        {
            json.WriteString("template", template);
        }
        else
        {
            json.WriteString("templateName", report.TemplateName);
        }

        json.WriteString("format", format.Id());
        json.WriteString("locale", report.LocaleTag);
        if (report.Clock is DateTime now)
        {
            json.WriteString("now", now.ToString("yyyy-MM-dd'T'HH':'mm':'ss", CultureInfo.InvariantCulture));
        }

        Flag("tagged", report.TagPdf);
        Say("pdfa", report.Conformance);
        Say("password", report.UserPassword);
        Say("ownerPassword", report.OwnerPassword);
        Say("permissions", report.Allowed);
        Flag("csvSafe", report.GuardCsv);
        Flag("xlsxNumbers", report.NumbersAsNumbers);
        json.WritePropertyName("params");
        JsonLines.Write(json, report.Parameters);
        json.WriteEndObject();
        lines.EndLine();

        void Say(string name, string? value)
        {
            if (value is not null)
            {
                json.WriteString(name, value);
            }
        }

        void Flag(string name, bool on)
        {
            if (on)
            {
                json.WriteBoolean(name, true);
            }
        }
    }

    /// <summary>The message in a server's <c>{"error": "..."}</c> answer.</summary>
    internal static string ErrorOf(string body, int status)
    {
        try
        {
            using JsonDocument answer = JsonDocument.Parse(body);
            if (answer.RootElement.ValueKind == JsonValueKind.Object
                && answer.RootElement.TryGetProperty("error", out JsonElement error)
                && error.ValueKind == JsonValueKind.String)
            {
                return error.GetString()!;
            }
        }
        catch (JsonException)
        {
            // A proxy's page, for example.
        }

        string text = string.IsNullOrWhiteSpace(body) ? "" : ": " + body.Trim();
        return string.Create(CultureInfo.InvariantCulture, $"the server answered {status}{text}");
    }

    /// <summary>The body of a request, produced as it is sent.</summary>
    private sealed class Body : HttpContent
    {
        private readonly JsonLines _lines;
        private readonly Rows? _rows;
        private Task? _sending;
        private RowsException? _failed;

        public Body(JsonLines lines, Rows? rows)
        {
            _lines = lines;
            _rows = rows;
            Headers.ContentType = new MediaTypeHeaderValue("application/x-ndjson");
        }

        /// <summary>Waits until no row is being read. Returns why they failed.</summary>
        public async Task<Exception?> EndAsync()
        {
            if (_sending is not null)
            {
                await _sending.ConfigureAwait(ConfigureAwaitOptions.SuppressThrowing);
            }

            return _failed;
        }

        protected override Task SerializeToStreamAsync(Stream stream, TransportContext? context) =>
            SerializeToStreamAsync(stream, context, CancellationToken.None);

        protected override Task SerializeToStreamAsync(Stream stream, TransportContext? context, CancellationToken cancellationToken) =>
            // On the pool: a sequence that blocks would block whoever is rendering.
            _sending is null || _rows is null
                ? _sending = Task.Run(() => SendAsync(stream, cancellationToken), CancellationToken.None)
                : throw new IOException("the connection was lost, and the rows cannot be read twice");

        protected override bool TryComputeLength(out long length)
        {
            length = _lines.WrittenMemory.Length;
            return _rows is null;
        }

        private async Task SendAsync(Stream stream, CancellationToken cancel)
        {
            if (_rows is null)
            {
                await stream.WriteAsync(_lines.WrittenMemory, cancel).ConfigureAwait(false);
                return;
            }

            try
            {
                await _rows.SendAsync(_lines, stream, cancel).ConfigureAwait(false);
            }
            catch (RowsException e) when (!cancel.IsCancellationRequested)
            {
                // Breaks the request off: a report from half of the rows would be a wrong report.
                _failed = e;
                throw;
            }
        }
    }
}
