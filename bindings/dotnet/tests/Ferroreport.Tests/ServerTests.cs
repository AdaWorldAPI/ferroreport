using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Threading;
using System.Threading.Tasks;
using CristianEncarnacion.Ferroreport;
using Xunit;

namespace Reports.Tests;

/// <summary>A <c>ferroreport serve</c> for the tests of a class.</summary>
public sealed class ServerFixture : IAsyncLifetime
{
    private Process? _process;

    public Uri Address { get; private set; } = new("http://127.0.0.1/");

    public async Task InitializeAsync()
    {
        if (string.IsNullOrEmpty(Engine.Binary))
        {
            return;
        }

        using (var probe = new TcpListener(IPAddress.Loopback, 0))
        {
            probe.Start();
            Address = new($"http://127.0.0.1:{((IPEndPoint)probe.LocalEndpoint).Port}/");
        }

        var start = new ProcessStartInfo(Engine.Binary) { UseShellExecute = false };
        foreach (string arg in new[]
        {
            "serve", "--port", $"{Address.Port}", "--token", "s3cret", "--max-rows", "200000",
            "--templates", Path.Combine(Engine.Fixtures, "02-invoice"),
        })
        {
            start.ArgumentList.Add(arg);
        }

        _process = Process.Start(start);
        for (int attempt = 0; ; attempt++)
        {
            try
            {
                using var client = new TcpClient();
                await client.ConnectAsync(IPAddress.Loopback, Address.Port);
                return;
            }
            catch (SocketException) when (attempt < 300)
            {
                await Task.Delay(100);
            }
        }
    }

    public Task DisposeAsync()
    {
        _process?.Kill();
        _process?.Dispose();
        return Task.CompletedTask;
    }
}

public class ServerTests(ServerFixture server) : IClassFixture<ServerFixture>
{
    private Ferroreport Remote => Ferroreport.Server(server.Address, "s3cret");

    [EngineFact]
    public async Task RendersTheSameDocument()
    {
        byte[] pdf = await Engine.Invoice(Remote).RenderAsync();
        Assert.Equal(await Engine.Invoice(Engine.Local()).RenderAsync(), pdf);
        string html = Engine.Text(await Engine.Filled(Remote.Named("report")).Format(Format.Html).RenderAsync());
        Assert.Contains("<svg class=\"page\"", html, StringComparison.Ordinal);
        Assert.Equal("PK", Engine.Start(await Engine.Invoice(Remote).Format(Format.Xlsx).RenderAsync(), 2));
        Assert.Equal("%PDF-", Engine.Start(await Remote.Template(Engine.Large).RenderAsync(), 5));
        Assert.Equal("%PDF-", Engine.Start(await Remote.Template(Engine.Large).Rows(Engine.People(0)).RenderAsync(), 5));
        string locked = System.Text.Encoding.Latin1.GetString(await Engine.Invoice(Remote).Password("", "dueño").Permissions("print").RenderAsync());
        Assert.Contains("/Encrypt", locked, StringComparison.Ordinal);
    }

    [EngineFact]
    public async Task RowsAreStreamed()
    {
        int lines = 0;
        using var counting = new Watched(piece => lines += piece.Span.Count((byte)'\n'));
        await Remote.Template(Engine.Large).Rows(new PeopleReader(200_000)).Format(Format.Csv).RenderToAsync(counting);
        Assert.True(lines > 200_000, $"{lines} lines");
    }

    [EngineFact]
    public async Task ItsErrorsAreReported()
    {
        FerroreportException bad = await Assert.ThrowsAsync<FerroreportException>(() => Remote.Source("<jasperReport").RenderAsync());
        Assert.Contains("XML", bad.Message, StringComparison.Ordinal);
        FerroreportException none = await Assert.ThrowsAsync<FerroreportException>(() => Remote.Named("no such").RenderAsync());
        Assert.Contains("no such", none.Message, StringComparison.Ordinal);
        FerroreportException denied = await Assert.ThrowsAsync<FerroreportException>(() => Engine.Invoice(Ferroreport.Server(server.Address, "wrong")).RenderAsync());
        Assert.Contains("token", denied.Message, StringComparison.Ordinal);
        // One row more than the server's --max-rows: its limit, answered before the document.
        FerroreportException tooMany = await Assert.ThrowsAsync<FerroreportException>(
            () => Remote.Template(Engine.Large).Rows(Engine.People(200_001)).Format(Format.Csv).RenderAsync());
        Assert.Contains("reads more than 200000 rows", tooMany.Message, StringComparison.Ordinal);
        // An answer that comes before the rows have all been sent is still the server's answer.
        FerroreportException early = await Assert.ThrowsAsync<FerroreportException>(() => Remote.Source("<jasperReport").Rows(Engine.People(200_000)).RenderAsync());
        Assert.Contains("XML", early.Message, StringComparison.Ordinal);
        FerroreportException nobody = await Assert.ThrowsAsync<FerroreportException>(() => Ferroreport.Server(new Uri("http://127.0.0.1:1")).Source("<a/>").RenderAsync());
        Assert.Contains("cannot reach the ferroreport server", nobody.Message, StringComparison.Ordinal);
    }

    [EngineFact]
    public async Task AFailureOfTheRowsIsReported()
    {
        // No document comes back from half of the rows.
        FerroreportException broken = await Assert.ThrowsAsync<FerroreportException>(
            () => Remote.Template(Engine.Large).Rows(Engine.People(200_000, failAt: 50_000)).RenderAsync());
        Assert.Equal("cannot read the rows: row 50000 failed", broken.Message);
    }

    [EngineFact]
    public async Task StopsWhenToldTo()
    {
        using var cancel = new CancellationTokenSource();
        var reader = new PeopleReader(int.MaxValue, stallAt: 3000);
        Task<byte[]> render = Remote.Template(Engine.Large).Rows(reader).RenderAsync(cancel.Token);
        while (!reader.Busy || reader.RowsRead < 3000)
        {
            await Task.Delay(10);
        }

        await cancel.CancelAsync();
        OperationCanceledException e = await Assert.ThrowsAnyAsync<OperationCanceledException>(() => render.WaitAsync(TimeSpan.FromSeconds(30)));
        Assert.Equal(cancel.Token, e.CancellationToken);
        Assert.False(reader.Busy);

        var late = new PeopleReader(int.MaxValue, stallAt: 10);
        FerroreportException slow = await Assert.ThrowsAsync<FerroreportException>(
            () => Remote.Template(Engine.Large).Rows(late).Timeout(TimeSpan.FromSeconds(0.3)).RenderAsync());
        Assert.Contains("took longer than 0.3 s", slow.Message, StringComparison.Ordinal);
        Assert.False(late.Busy);
    }
}
