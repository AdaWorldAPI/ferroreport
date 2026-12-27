using System;
using System.Collections.Generic;
using System.Formats.Tar;
using System.IO;
using System.IO.Compression;
using System.Net;
using System.Net.Http;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using CristianEncarnacion.Ferroreport;
using Xunit;

namespace Reports.Tests;

public class BinaryTests
{
    private static readonly byte[] Program = Encoding.UTF8.GetBytes(string.Concat(System.Linq.Enumerable.Repeat("#!engine", 100)));

    private static string Exe => OperatingSystem.IsWindows() ? "ferroreport.exe" : "ferroreport";

    [Fact]
    public void TheVersionComesFromTheProject() => Assert.Matches(@"^\d+\.\d+\.\d+$", Ferroreport.Version);

    [Fact]
    public void TheRightReleaseFileIsChosen()
    {
        Assert.Equal("ferroreport-linux-x86_64.tar.gz", Binary.Asset(false, false, true, Architecture.X64));
        Assert.Equal("ferroreport-linux-aarch64.tar.gz", Binary.Asset(false, false, true, Architecture.Arm64));
        Assert.Equal("ferroreport-macos-aarch64.tar.gz", Binary.Asset(false, true, false, Architecture.Arm64));
        Assert.Equal("ferroreport-macos-x86_64.tar.gz", Binary.Asset(false, true, false, Architecture.X64));
        Assert.Equal("ferroreport-windows-x86_64.zip", Binary.Asset(true, false, false, Architecture.X64));
        Assert.Throws<FerroreportException>(() => Binary.Asset(true, false, false, Architecture.Arm64));
        Assert.Throws<FerroreportException>(() => Binary.Asset(false, false, true, Architecture.S390x));
        Assert.Throws<FerroreportException>(() => Binary.Asset(false, false, false, Architecture.X64));
    }

    [Fact]
    public void TheListOfDigestsIsRead()
    {
        const string Sums = "aa11  ferroreport-linux-x86_64.tar.gz\r\nbb22 *ferroreport-windows-x86_64.zip\n";
        Assert.True(Binary.Listed(Sums, "ferroreport-linux-x86_64.tar.gz", "AA11"));
        Assert.True(Binary.Listed(Sums, "ferroreport-windows-x86_64.zip", "bb22"));
        Assert.False(Binary.Listed(Sums, "ferroreport-linux-x86_64.tar.gz", "bb22"));
        Assert.False(Binary.Listed(Sums, "other.tar.gz", "aa11"));
        Assert.False(Binary.Listed("", "other.tar.gz", ""));
    }

    [Theory]
    [InlineData("ferroreport-linux-x86_64.tar.gz")]
    [InlineData("ferroreport-windows-x86_64.zip")]
    public async Task ADownloadIsCheckedBeforeItIsInstalled(string asset)
    {
        using var folder = new TestFolder();
        string target = Path.Combine(folder.Path, "1.2.3", Exe);
        byte[] archive = asset.EndsWith(".zip", StringComparison.Ordinal) ? Zip() : TarGz();
        string digest = Convert.ToHexString(SHA256.HashData(archive)).ToLowerInvariant();

        // Not the file the release lists: nothing is written.
        using (HttpClient tampered = Serving(asset, archive, $"{new string('0', 64)}  {asset}\n"))
        {
            FerroreportException wrong = await Assert.ThrowsAsync<FerroreportException>(
                () => Binary.DownloadAsync(tampered, "https://releases.test/v1/", asset, target, CancellationToken.None));
            Assert.Contains("SHA256SUMS", wrong.Message, StringComparison.Ordinal);
            Assert.Empty(Directory.GetFileSystemEntries(folder.Path));
        }

        using HttpClient http = Serving(asset, archive, $"{digest}  {asset}\n");
        await Binary.DownloadAsync(http, "https://releases.test/v1/", asset, target, CancellationToken.None);
        Assert.Equal(Program, await File.ReadAllBytesAsync(target));
        Assert.Single(Directory.GetFiles(Path.GetDirectoryName(target)!));
        if (!OperatingSystem.IsWindows())
        {
            Assert.True(File.GetUnixFileMode(target).HasFlag(UnixFileMode.UserExecute));
        }

        // A release that is not there.
        FerroreportException missing = await Assert.ThrowsAsync<FerroreportException>(
            () => Binary.DownloadAsync(http, "https://releases.test/v1/", "other.tar.gz", target, CancellationToken.None));
        Assert.Contains("404", missing.Message, StringComparison.Ordinal);
    }

    [Fact]
    public async Task TheProgramIsLookedForInOrder()
    {
        using var folder = new TestFolder();
        string bin = Directory.CreateDirectory(folder.File("bin")).FullName;
        string cache = Directory.CreateDirectory(folder.File(Path.Combine("cache", "ferroreport", Ferroreport.Version))).FullName;
        var environment = new Dictionary<string, string?>
        {
            ["PATH"] = folder.File("nowhere") + Path.PathSeparator + bin,
            ["XDG_CACHE_HOME"] = folder.File("cache"),
            ["FERROREPORT_DOWNLOAD"] = "0",
        };
        Task<string> Find() => Binary.FindAsync(name => environment.GetValueOrDefault(name), CancellationToken.None);

        FerroreportException none = await Assert.ThrowsAsync<FerroreportException>(Find);
        Assert.Contains("FERROREPORT_BIN", none.Message, StringComparison.Ordinal);

        Install(Path.Combine(cache, Exe));
        Assert.Equal(Path.Combine(cache, Exe), await Find());
        Install(Path.Combine(bin, Exe));
        Assert.Equal(Path.Combine(bin, Exe), await Find());
        Install(folder.File("mine"));
        environment["FERROREPORT_BIN"] = folder.File("mine");
        Assert.Equal(folder.File("mine"), await Find());
        environment["FERROREPORT_BIN"] = folder.File("gone");
        FerroreportException gone = await Assert.ThrowsAsync<FerroreportException>(Find);
        Assert.Contains("not a file", gone.Message, StringComparison.Ordinal);
    }

    [Fact]
    public void TheDownloadCanBeTurnedOff()
    {
        Assert.True(Binary.MayDownload(_ => null));
        Assert.False(Binary.MayDownload(_ => "0"));
        Assert.False(Binary.MayDownload(_ => "False"));
        AppContext.SetData("Ferroreport.Download", "false"); // As runtimeconfig.json does.
        try
        {
            Assert.False(Binary.MayDownload(_ => "1"));
        }
        finally
        {
            AppContext.SetData("Ferroreport.Download", null);
        }
    }

    private static void Install(string file)
    {
        File.WriteAllBytes(file, Program);
        if (!OperatingSystem.IsWindows())
        {
            File.SetUnixFileMode(file, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
        }
    }

    private static byte[] TarGz()
    {
        using var bytes = new MemoryStream();
        using (var gzip = new GZipStream(bytes, CompressionMode.Compress))
        using (var tar = new TarWriter(gzip))
        {
            tar.WriteEntry(new PaxTarEntry(TarEntryType.Directory, "ferroreport-linux-x86_64/"));
            tar.WriteEntry(new PaxTarEntry(TarEntryType.RegularFile, "ferroreport-linux-x86_64/README.md") { DataStream = new MemoryStream("hello"u8.ToArray()) });
            tar.WriteEntry(new PaxTarEntry(TarEntryType.RegularFile, "ferroreport-linux-x86_64/ferroreport") { DataStream = new MemoryStream(Program) });
        }

        return bytes.ToArray();
    }

    private static byte[] Zip()
    {
        using var bytes = new MemoryStream();
        using (var zip = new ZipArchive(bytes, ZipArchiveMode.Create))
        {
            zip.CreateEntry("ferroreport-windows-x86_64/README.md");
            using Stream entry = zip.CreateEntry("ferroreport-windows-x86_64/ferroreport.exe").Open();
            entry.Write(Program);
        }

        return bytes.ToArray();
    }

    private static HttpClient Serving(string asset, byte[] archive, string sums) => new(new Release(asset, archive, sums));

    private sealed class Release(string asset, byte[] archive, string sums) : HttpMessageHandler
    {
        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken cancellationToken)
        {
            string path = request.RequestUri!.AbsolutePath;
            HttpContent? content = path == "/v1/" + asset ? new ByteArrayContent(archive) : path == "/v1/SHA256SUMS" ? new StringContent(sums) : null;
            return Task.FromResult(new HttpResponseMessage(content is null ? HttpStatusCode.NotFound : HttpStatusCode.OK) { Content = content });
        }
    }
}
