using System;
using System.Collections.Generic;
using System.Formats.Tar;
using System.IO;
using System.IO.Compression;
using System.Linq;
using System.Net.Http;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Threading;
using System.Threading.Tasks;

namespace CristianEncarnacion.Ferroreport;

/// <summary>
/// Finds the engine: the <c>ferroreport</c> program this library runs. In order:
/// <c>FERROREPORT_BIN</c>; the <c>PATH</c>; the copy downloaded before into the user's cache
/// directory; and a download of the release with this library's version, checked against the
/// release's SHA-256 list, unless that is turned off.
/// </summary>
internal static class Binary
{
    private const string Releases = "https://github.com/cristianEncarnacion/ferroreport/releases";

    private static readonly SemaphoreSlim Looking = new(1, 1);
    private static volatile string? s_found;

    private static string Exe => OperatingSystem.IsWindows() ? "ferroreport.exe" : "ferroreport";

    public static async Task<string> LocateAsync(CancellationToken cancel)
    {
        if (s_found is string known && File.Exists(known))
        {
            return known;
        }

        await Looking.WaitAsync(cancel).ConfigureAwait(false);
        try
        {
            if (s_found is string found && File.Exists(found))
            {
                return found;
            }

            return s_found = await FindAsync(Environment.GetEnvironmentVariable, cancel).ConfigureAwait(false);
        }
        finally
        {
            Looking.Release();
        }
    }

    /// <summary>Looks for the program, with the environment given.</summary>
    internal static async Task<string> FindAsync(Func<string, string?> environment, CancellationToken cancel)
    {
        string? configured = environment("FERROREPORT_BIN");
        if (!string.IsNullOrEmpty(configured))
        {
            return File.Exists(configured)
                ? configured
                : throw new FerroreportException($"FERROREPORT_BIN points to {configured}, which is not a file");
        }

        foreach (string entry in (environment("PATH") ?? "").Split(Path.PathSeparator, StringSplitOptions.RemoveEmptyEntries))
        {
            string candidate = Path.Combine(entry.Trim('"'), Exe);
            if (IsProgram(candidate))
            {
                return Path.GetFullPath(candidate);
            }
        }

        string? cache = CacheFolder(environment);
        string? cached = cache is null ? null : Path.Combine(cache, Ferroreport.Version, Exe);
        if (cached is not null && IsProgram(cached))
        {
            return cached;
        }

        if (!MayDownload(environment))
        {
            throw new FerroreportException(
                $"The ferroreport engine was not found. Install it ({Releases}) and put it on the PATH, or point FERROREPORT_BIN to it.");
        }

        if (cached is null)
        {
            throw new FerroreportException(
                "The ferroreport engine was not found, and this user has no home directory to download it to. Install it and set FERROREPORT_BIN, or set XDG_CACHE_HOME.");
        }

        Architecture cpu = OperatingSystem.IsWindows() ? RuntimeInformation.ProcessArchitecture : RuntimeInformation.OSArchitecture;
        string asset = Asset(OperatingSystem.IsWindows(), OperatingSystem.IsMacOS(), OperatingSystem.IsLinux(), cpu);
        using var http = new HttpClient(new SocketsHttpHandler { ConnectTimeout = TimeSpan.FromSeconds(20) }) { Timeout = TimeSpan.FromMinutes(5) };
        await DownloadAsync(http, $"{Releases}/download/v{Ferroreport.Version}/", asset, cached, cancel).ConfigureAwait(false);
        return cached;
    }

    internal static bool MayDownload(Func<string, string?> environment)
    {
        if (AppContext.TryGetSwitch("Ferroreport.Download", out bool on))
        {
            return on;
        }

        string? value = environment("FERROREPORT_DOWNLOAD");
        return value != "0" && !string.Equals(value, "false", StringComparison.OrdinalIgnoreCase);
    }

    /// <summary>The same folder as the Java library's, so they share the copy. Null when there is nowhere safe.</summary>
    internal static string? CacheFolder(Func<string, string?> environment)
    {
        if (environment("XDG_CACHE_HOME") is { Length: > 0 } xdg)
        {
            return Path.Combine(xdg, "ferroreport");
        }

        if (OperatingSystem.IsWindows() && environment("LOCALAPPDATA") is { Length: > 0 } local)
        {
            return Path.Combine(local, "ferroreport");
        }

        string home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        return home.Length == 0 ? null : Path.Combine(home, ".cache", "ferroreport");
    }

    /// <summary>The release file for a machine, such as <c>ferroreport-linux-x86_64.tar.gz</c>.</summary>
    internal static string Asset(bool windows, bool mac, bool linux, Architecture cpu)
    {
        const string Build = "build it from source and set FERROREPORT_BIN.";
        string name = cpu switch
        {
            Architecture.X64 => "x86_64",
            Architecture.Arm64 => "aarch64",
            _ => throw new FerroreportException($"There is no ferroreport build for the processor `{cpu}`: {Build}"),
        };
        if (windows)
        {
            return cpu == Architecture.X64
                ? "ferroreport-windows-x86_64.zip"
                : throw new FerroreportException($"There is no ferroreport build for Windows on ARM yet: {Build}");
        }

        if (mac)
        {
            return $"ferroreport-macos-{name}.tar.gz";
        }

        return linux
            ? $"ferroreport-linux-{name}.tar.gz"
            : throw new FerroreportException($"There is no ferroreport build for this system: {Build}");
    }

    /// <summary>Downloads a release file, checks it and leaves the program in <paramref name="target"/>.</summary>
    internal static async Task DownloadAsync(HttpClient http, string from, string asset, string target, CancellationToken cancel)
    {
        try
        {
            byte[] archive = await http.GetByteArrayAsync(new Uri(from + asset), cancel).ConfigureAwait(false);
            string sums = await http.GetStringAsync(new Uri(from + "SHA256SUMS"), cancel).ConfigureAwait(false);
            if (!Listed(sums, asset, Convert.ToHexString(SHA256.HashData(archive))))
            {
                throw new FerroreportException($"The download of {asset} does not match the release's SHA256SUMS; nothing was installed.");
            }

            Directory.CreateDirectory(Path.GetDirectoryName(target)!);
            string part = target + "." + Path.GetRandomFileName() + ".part";
            try
            {
                using (var program = new FileStream(part, FileMode.CreateNew, FileAccess.Write))
                {
                    Extract(archive, asset, program);
                }

                if (!OperatingSystem.IsWindows())
                {
                    const UnixFileMode Read = UnixFileMode.UserRead | UnixFileMode.GroupRead | UnixFileMode.OtherRead;
                    const UnixFileMode Execute = UnixFileMode.UserExecute | UnixFileMode.GroupExecute | UnixFileMode.OtherExecute;
                    File.SetUnixFileMode(part, Read | Execute | UnixFileMode.UserWrite);
                }

                try
                {
                    File.Move(part, target, overwrite: true);
                }
                catch (Exception e) when ((e is IOException or UnauthorizedAccessException) && File.Exists(target))
                {
                    // Another process installed it first and is running it (Windows).
                }
            }
            finally
            {
                Files.Delete(part);
            }
        }
        catch (Exception e) when (e is HttpRequestException or IOException or InvalidDataException or UnauthorizedAccessException
            || (e is OperationCanceledException && !cancel.IsCancellationRequested))
        {
            throw new FerroreportException(
                $"Could not download the ferroreport engine {Ferroreport.Version} ({e.Message}). Install it and set FERROREPORT_BIN, or put `ferroreport` on the PATH.",
                e);
        }
    }

    /// <summary>Whether <paramref name="sums"/> (lines of "digest  name") lists a file with that digest.</summary>
    internal static bool Listed(string sums, string name, string digest)
    {
        foreach (string line in sums.Split('\n'))
        {
            string[] parts = line.Split((char[]?)null, 2, StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
            if (parts.Length == 2 && (parts[1] == name || parts[1] == "*" + name))
            {
                return string.Equals(parts[0], digest, StringComparison.OrdinalIgnoreCase);
            }
        }

        return false;
    }

    /// <summary>Copies the program out of a release's <c>.zip</c> or <c>.tar.gz</c>.</summary>
    internal static void Extract(byte[] archive, string asset, Stream program)
    {
        static bool Named(string entry) => entry[(entry.LastIndexOf('/') + 1)..] is "ferroreport" or "ferroreport.exe";

        using var bytes = new MemoryStream(archive, writable: false);
        if (asset.EndsWith(".zip", StringComparison.Ordinal))
        {
            using var zip = new ZipArchive(bytes, ZipArchiveMode.Read);
            ZipArchiveEntry? entry = zip.Entries.FirstOrDefault(e => Named(e.FullName));
            if (entry is not null)
            {
                using Stream content = entry.Open();
                content.CopyTo(program);
                return;
            }
        }
        else
        {
            using var gzip = new GZipStream(bytes, CompressionMode.Decompress);
            using var tar = new TarReader(gzip);
            while (tar.GetNextEntry() is TarEntry entry)
            {
                if (entry.EntryType is TarEntryType.RegularFile or TarEntryType.V7RegularFile && Named(entry.Name))
                {
                    entry.DataStream?.CopyTo(program);
                    return;
                }
            }
        }

        throw new InvalidDataException("the archive does not hold the ferroreport program");
    }

    private static bool IsProgram(string file)
    {
        try
        {
            const UnixFileMode Execute = UnixFileMode.UserExecute | UnixFileMode.GroupExecute | UnixFileMode.OtherExecute;
            return File.Exists(file) && (OperatingSystem.IsWindows() || (File.GetUnixFileMode(file) & Execute) != 0);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            return false;
        }
    }
}
