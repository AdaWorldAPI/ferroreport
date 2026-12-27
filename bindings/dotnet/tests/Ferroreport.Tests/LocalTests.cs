using System;
using System.Collections.Generic;
using System.Data;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Threading;
using System.Threading.Tasks;
using CristianEncarnacion.Ferroreport;
using Xunit;

namespace Reports.Tests;

/// <summary>The engine as a child process.</summary>
public class LocalTests
{
    [EngineFact]
    public async Task RendersEveryFormat()
    {
        Ferroreport engine = Engine.Local();
        byte[] pdf = await Engine.Invoice(engine).RenderAsync();
        Assert.Equal("%PDF-", Engine.Start(pdf, 5));
        foreach (Format format in new[] { Format.Xlsx, Format.Docx, Format.Pptx, Format.Ods, Format.Odt })
        {
            Assert.Equal("PK", Engine.Start(await Engine.Invoice(engine).Format(format).RenderAsync(), 2));
        }

        string csv = Engine.Text(await Engine.Invoice(engine).Format(Format.Csv).RenderAsync());
        Assert.Contains("FX-1000", csv, StringComparison.Ordinal);
        Assert.Contains("Distribuidora Caribe", csv, StringComparison.Ordinal);
        string html = Engine.Text(await Engine.Invoice(engine).Format(Format.Html).RenderAsync());
        Assert.StartsWith("<!DOCTYPE html>", html, StringComparison.Ordinal);
        Assert.Contains("Ferro Industrial SRL", html, StringComparison.Ordinal);

        // The same bytes in a stream, which stays open.
        using var stream = new MemoryStream();
        await Engine.Invoice(engine).RenderToAsync(stream);
        Assert.Equal(pdf, stream.ToArray());
        Assert.True(stream.CanWrite);
    }

    [EngineFact]
    public async Task WritesAFileWholeOrNotAtAll()
    {
        Ferroreport engine = Engine.Local();
        using var folder = new TestFolder();
        string file = folder.File("invoice.xlsx");
        await Engine.Invoice(engine).RenderToAsync(file);
        Assert.Equal("PK", Engine.Start(await File.ReadAllBytesAsync(file), 2));

        // One that fails leaves what was there. (The engine keeps the rows of a workbook in a file
        // before it starts: they have to end.)
        await Assert.ThrowsAsync<FerroreportException>(() => engine.Template(Engine.Large).Rows(Engine.People(2000)).MaxPages(3).RenderToAsync(file));
        await Assert.ThrowsAsync<FerroreportException>(() => engine.Template(Engine.Large).Rows(Engine.People()).MaxPages(3).RenderToAsync(folder.File("never.pdf")));
        Assert.Equal(new[] { file }, Directory.GetFileSystemEntries(folder.Path));
        Assert.Equal("PK", Engine.Start(await File.ReadAllBytesAsync(file), 2));

        FerroreportException nowhere = await Assert.ThrowsAsync<FerroreportException>(
            () => Engine.Invoice(engine).RenderToAsync(folder.File(Path.Combine("missing", "invoice.pdf"))));
        Assert.StartsWith("cannot write ", nowhere.Message, StringComparison.Ordinal);
    }

    [EngineFact]
    public async Task ValuesArriveExactly()
    {
        const string Template = """
            <jasperReport name="values" pageWidth="900" pageHeight="100" columnWidth="900" leftMargin="0" rightMargin="0" topMargin="0" bottomMargin="0">
            <field name="amount" class="java.math.BigDecimal"/><field name="at" class="java.util.Date"/><field name="day" class="java.util.Date"/>
            <field name="sent" class="java.util.Date"/><field name="text" class="java.lang.String"/><field name="ratio" class="java.lang.Double"/>
            <detail><band height="20">
            <textField><reportElement x="0" y="0" width="200" height="20"/><textFieldExpression><![CDATA[$F{amount}.toPlainString()]]></textFieldExpression></textField>
            <textField pattern="yyyy-MM-dd HH:mm:ss"><reportElement x="200" y="0" width="150" height="20"/><textFieldExpression><![CDATA[$F{at}]]></textFieldExpression></textField>
            <textField pattern="yyyy-MM-dd"><reportElement x="350" y="0" width="150" height="20"/><textFieldExpression><![CDATA[$F{day}]]></textFieldExpression></textField>
            <textField pattern="HH:mm"><reportElement x="500" y="0" width="100" height="20"/><textFieldExpression><![CDATA[$F{sent}]]></textFieldExpression></textField>
            <textField><reportElement x="600" y="0" width="150" height="20"/><textFieldExpression><![CDATA[$F{text}]]></textFieldExpression></textField>
            <textField><reportElement x="750" y="0" width="150" height="20"/><textFieldExpression><![CDATA[$F{ratio}.toString()]]></textFieldExpression></textField>
            </band></detail></jasperReport>
            """;
        CultureInfo before = CultureInfo.CurrentCulture;
        CultureInfo.CurrentCulture = new CultureInfo("es-ES");
        try
        {
            var row = new Dictionary<string, object?>
            {
                ["amount"] = 7922816251426433759354395.0335m,
                ["at"] = new DateTime(2026, 3, 5, 23, 59, 58, DateTimeKind.Utc),
                ["day"] = new DateOnly(2026, 3, 5),
                ["sent"] = new DateTimeOffset(2026, 3, 5, 10, 30, 0, TimeSpan.FromHours(-4)),
                ["text"] = "Añasco 😀",
                ["ratio"] = 1234.5,
            };
            string csv = Engine.Text(await Engine.Local().Source(Template).Rows(new[] { row }).Format(Format.Csv).RenderAsync());
            Assert.Equal("7922816251426433759354395.0335,2026-03-05 23:59:58,2026-03-05,10:30,Añasco 😀,1234.5", csv.Trim());
        }
        finally
        {
            CultureInfo.CurrentCulture = before;
        }
    }

    [EngineFact]
    public async Task OptionsReachTheEngine()
    {
        Ferroreport engine = Engine.Local();
        string locked = System.Text.Encoding.Latin1.GetString(await Engine.Invoice(engine).Password("abre", "dueño").Permissions("print", "copy").RenderAsync());
        Assert.Contains("/Encrypt", locked, StringComparison.Ordinal);
        using var folder = new TestFolder();
        await File.WriteAllTextAsync(folder.File("e-cf.xml"), "<ECF/>");
        string archived = System.Text.Encoding.Latin1.GetString(await Engine.Invoice(engine).PdfA("3b").Attach(folder.File("e-cf.xml")).RenderAsync());
        Assert.Contains("pdfaid", archived, StringComparison.Ordinal);
        Assert.Contains("e-cf.xml", archived, StringComparison.Ordinal);
        Assert.Contains("/StructTreeRoot", System.Text.Encoding.Latin1.GetString(await Engine.Invoice(engine).Tagged().RenderAsync()), StringComparison.Ordinal);
        await Assert.ThrowsAsync<FerroreportException>(() => Engine.Invoice(engine).PdfA("9z").RenderAsync());

        string spanish = Engine.Text(await engine.Template(Engine.Large).Rows(Engine.People(3)).Locale("es-ES").Format(Format.Csv).RenderAsync());
        Assert.Contains("1.001,50", spanish, StringComparison.Ordinal);
        Dictionary<string, object?> formula = new() { ["id"] = 1, ["name"] = "=1+1", ["department"] = "Sales", ["salary"] = 1.0 };
        string safe = Engine.Text(await engine.Template(Engine.Large).Rows(new[] { formula }).CsvSafe().Format(Format.Csv).RenderAsync());
        Assert.Contains("'=1+1", safe, StringComparison.Ordinal);
    }

    [EngineFact]
    public async Task AReportWithoutRowsIsNotAnError()
    {
        Ferroreport engine = Engine.Local();
        Assert.Equal("%PDF-", Engine.Start(await engine.Template(Engine.Large).Rows(Engine.People(0)).RenderAsync(), 5));
        Assert.Equal("%PDF-", Engine.Start(await engine.Template(Engine.Large).Rows(new PeopleReader(0)).RenderAsync(), 5));
        Assert.Equal("%PDF-", Engine.Start(await engine.Template(Engine.Large).RenderAsync(), 5));
        Assert.Equal("rows 1", Engine.Text(await engine.Source(Engine.Total).Rows(Engine.People(1)).Format(Format.Csv).RenderAsync()).Trim());
    }

    [EngineFact]
    public async Task ReadsADataReader()
    {
        using var table = new DataTable { Locale = CultureInfo.InvariantCulture };
        table.Columns.Add("id", typeof(int));
        table.Columns.Add("name", typeof(string));
        table.Columns.Add("department", typeof(string));
        table.Columns.Add("salary", typeof(decimal));
        table.Rows.Add(1, "Ana Rodríguez", "Engineering", 70132.18m);
        table.Rows.Add(2, "María Gómez", DBNull.Value, 100743.02m);
        using DataTableReader reader = table.CreateDataReader();
        string csv = Engine.Text(await Engine.Local().Template(Engine.Large).Rows(reader).Format(Format.Csv).RenderAsync());
        Assert.Contains("Ana Rodríguez", csv, StringComparison.Ordinal);
        Assert.Contains("María Gómez", csv, StringComparison.Ordinal);
        Assert.Contains("100,743.02", csv, StringComparison.Ordinal);
        Assert.False(reader.IsClosed);
    }

    [EngineFact]
    public async Task ALargeReaderIsNeverInMemory()
    {
        const int Count = 100_000;
        using var folder = new TestFolder();
        var peaks = new long[2];
        var reader = new PeopleReader(Count);
        int pieces = 0;
        long bytes = 0;

        // What is alive in this process after the first pages and at any later moment.
        using (var file = new FileStream(folder.File("people.pdf"), FileMode.Create))
        {
            using var watched = new Watched(piece =>
            {
                file.Write(piece.Span);
                bytes += piece.Length;
                if (pieces++ % 20 == 0)
                {
                    int half = reader.RowsRead < Count / 5 ? 0 : 1;
                    peaks[half] = Math.Max(peaks[half], GC.GetTotalMemory(forceFullCollection: true));
                }
            });
            await Engine.Local().Template(Engine.Large).Rows(reader).RenderToAsync(watched);
        }

        Assert.Equal(Count, reader.RowsRead);
        Assert.True(bytes > 4_000_000, $"{bytes} bytes");
        Assert.True(peaks[0] > 0 && peaks[1] > 0, "measured before and after");
        Assert.True(peaks[1] - peaks[0] < 1_000_000, $"from {peaks[0]} to {peaks[1]} bytes alive");
    }

    [EngineFact]
    public async Task RowsAreReadAsNeededAndLimitsStopThem()
    {
        Ferroreport engine = Engine.Local();
        int made = 0;
        // Rows without end: only a stream can stop after the pages it was allowed.
        FerroreportException tooLong = await Assert.ThrowsAsync<FerroreportException>(
            () => engine.Template(Engine.Large).Rows(Engine.People(made: n => made = n)).MaxPages(20).RenderAsync());
        Assert.Contains("more than 20 pages", tooLong.Message, StringComparison.Ordinal);
        Assert.True(made < 200_000, $"{made} rows made");

        FerroreportException tooMany = await Assert.ThrowsAsync<FerroreportException>(
            () => engine.Source(Engine.Total).Rows(Engine.People()).MaxRows(1000).MaxPages(1).RenderAsync());
        Assert.Contains("reads more than 1000 rows", tooMany.Message, StringComparison.Ordinal);
        string counted = Engine.Text(await engine.Source(Engine.Total).Rows(Engine.People(1000)).MaxRows(1000).Format(Format.Csv).RenderAsync());
        Assert.Equal("rows 1000", counted.Trim());

        FerroreportException slow = await Assert.ThrowsAsync<FerroreportException>(
            () => engine.Template(Engine.Large).Rows(Engine.People()).Timeout(TimeSpan.FromMilliseconds(1)).RenderAsync());
        Assert.Contains("took longer than 0.001 s", slow.Message, StringComparison.Ordinal);
    }

    [EngineFact]
    public async Task MuchInAndMuchOutAtOnce()
    {
        // Megabytes each way: more than any pipe holds, so both have to move for either to end.
        int lines = 0;
        using var counting = new Watched(piece => lines += piece.Span.Count((byte)'\n'));
        await Engine.Local().Template(Engine.Large).Rows(Engine.People(60_000)).Format(Format.Csv).RenderToAsync(counting);
        Assert.True(lines > 60_000, $"{lines} lines");
    }

    [EngineFact]
    public async Task ManyAtOnce()
    {
        Ferroreport engine = Engine.Local();
        Task<byte[]>[] all = Enumerable.Range(0, 40).Select(_ => Engine.Invoice(engine).RenderAsync()).ToArray();
        byte[][] documents = await Task.WhenAll(all).WaitAsync(TimeSpan.FromMinutes(2));
        Assert.All(documents, d => Assert.Equal(documents[0], d));
    }

    [EngineFact]
    public async Task AFailureOfTheRowsIsReported()
    {
        Ferroreport engine = Engine.Local();
        using var folder = new TestFolder();
        foreach (int at in new[] { 0, 5, 20_000 })
        {
            FerroreportException e = await Assert.ThrowsAsync<FerroreportException>(
                () => engine.Template(Engine.Large).Rows(Engine.People(failAt: at)).RenderToAsync(folder.File("never.pdf")));
            Assert.Equal($"cannot read the rows: row {at} failed", e.Message);
            Assert.IsType<InvalidOperationException>(e.InnerException);
        }

        Assert.Empty(Directory.GetFileSystemEntries(folder.Path));
    }

    [EngineFact]
    public async Task TheEnginesErrorsAreReported()
    {
        Ferroreport engine = Engine.Local();
        FerroreportException bad = await Assert.ThrowsAsync<FerroreportException>(() => engine.Source("<jasperReport").RenderAsync());
        Assert.Contains("XML", bad.Message, StringComparison.Ordinal);
        Assert.False(bad.Message.StartsWith("error", StringComparison.Ordinal), bad.Message);
        // The same with rows on their way that nobody will read.
        FerroreportException early = await Assert.ThrowsAsync<FerroreportException>(() => engine.Source("<jasperReport").Rows(Engine.People()).RenderAsync());
        Assert.Equal(bad.Message, early.Message);
        FerroreportException none = await Assert.ThrowsAsync<FerroreportException>(() => engine.Template("no-such.jrxml").RenderAsync());
        Assert.Contains("no-such.jrxml", none.Message, StringComparison.Ordinal);
        FerroreportException noEngine = await Assert.ThrowsAsync<FerroreportException>(() => Ferroreport.Local("no-such-engine").Source("<a/>").RenderAsync());
        Assert.Contains("no-such-engine", noEngine.Message, StringComparison.Ordinal);
    }

    [EngineFact]
    public async Task AnOutputThatFailsStopsTheEngine()
    {
        Ferroreport engine = Engine.Local();
        using var full = new Watched(_ => throw new IOException("disk full"));
        FerroreportException e = await Assert.ThrowsAsync<FerroreportException>(() => engine.Template(Engine.Large).Rows(Engine.People()).RenderToAsync(full));
        Assert.Equal("cannot write the document: disk full", e.Message);
        // A client that left is a cancellation, not an error of the report.
        using var gone = new Watched(_ => throw new OperationCanceledException());
        await Assert.ThrowsAsync<OperationCanceledException>(() => engine.Template(Engine.Large).Rows(Engine.People()).RenderToAsync(gone));
    }

    [EngineFact]
    public async Task CancellingKillsTheEngine()
    {
        using var folder = new TestFolder();
        string binary = Engine.Binary!;
        if (!OperatingSystem.IsWindows())
        {
            // Writes down the engine's process number and becomes it.
            binary = folder.File("engine.sh");
            await File.WriteAllTextAsync(binary, $"#!/bin/sh\necho \"$$ $TMPDIR\" > '{folder.File("pid")}'\nexec '{Engine.Binary}' \"$@\"\n");
            File.SetUnixFileMode(binary, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
        }

        Ferroreport engine = Ferroreport.Local(binary);
        foreach (Format format in new[] { Format.Pdf, Format.Xlsx })
        {
            // While rows flow, and while the next one does not come.
            foreach (int stallAt in new[] { -1, 3000 })
            {
                using var cancel = new CancellationTokenSource();
                var reader = new PeopleReader(int.MaxValue, stallAt);
                Task render = engine.Template(Engine.Large).Rows(reader).Format(format).RenderToAsync(folder.File("never.out"), cancel.Token);
                while (reader.RowsRead < 3000)
                {
                    await Task.Delay(10);
                }

                await Task.Delay(100);
                Assert.False(render.IsCompleted);
                var clock = Stopwatch.StartNew();
                await cancel.CancelAsync();
                OperationCanceledException e = await Assert.ThrowsAnyAsync<OperationCanceledException>(() => render.WaitAsync(TimeSpan.FromSeconds(30)));
                Assert.Equal(cancel.Token, e.CancellationToken);
                Assert.True(clock.Elapsed < TimeSpan.FromSeconds(10), $"{clock.Elapsed}");
                Assert.False(reader.Busy);
                Assert.False(File.Exists(folder.File("never.out")));
                if (!OperatingSystem.IsWindows())
                {
                    string[] child = (await File.ReadAllTextAsync(folder.File("pid"))).Trim().Split(' ', 2);
                    Assert.Throws<ArgumentException>(() => Process.GetProcessById(int.Parse(child[0], CultureInfo.InvariantCulture)));
                    // Neither what this library wrote nor what the engine was writing (the rows of an XLSX).
                    Assert.False(Directory.Exists(child[1]), child[1]);
                }
            }
        }

        // Cancelled before it starts.
        await Assert.ThrowsAnyAsync<OperationCanceledException>(() => Engine.Invoice(engine).RenderAsync(new CancellationToken(canceled: true)));
    }

    [EngineFact]
    public async Task TheTimeLimitCountsTheWaitForRows()
    {
        var reader = new PeopleReader(int.MaxValue, stallAt: 10);
        var clock = Stopwatch.StartNew();
        FerroreportException e = await Assert.ThrowsAsync<FerroreportException>(
            () => Engine.Local().Template(Engine.Large).Rows(reader).Timeout(TimeSpan.FromSeconds(0.5)).RenderAsync());
        Assert.Contains("took longer than 0.5 s", e.Message, StringComparison.Ordinal);
        Assert.True(clock.Elapsed < TimeSpan.FromSeconds(20), $"{clock.Elapsed}");
        Assert.False(reader.Busy);
    }

    [EngineFact]
    public async Task AReportRendersOnce()
    {
        Report report = Engine.Invoice(Engine.Local());
        await report.RenderAsync();
        await Assert.ThrowsAsync<InvalidOperationException>(() => report.RenderAsync());
    }
}
