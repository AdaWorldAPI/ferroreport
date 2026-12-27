using System;
using System.Buffers;
using System.IO;
using System.Threading;
using System.Threading.Tasks;

namespace CristianEncarnacion.Ferroreport;

/// <summary>The document could not be handed over: the inner exception is the output stream's.</summary>
internal sealed class OutputException(Exception cause) : Exception("cannot write the document: " + cause.Message, cause);

internal static class Files
{
    /// <summary>Deletes a file if it is there. One left behind is not worth failing a report for.</summary>
    public static void Delete(string file)
    {
        try
        {
            File.Delete(file);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
        }
    }

    /// <summary>Deletes a folder and what is in it.</summary>
    public static void DeleteFolder(string folder)
    {
        try
        {
            Directory.Delete(folder, recursive: true);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
        }
    }

    /// <summary>Copies the document as it arrives, telling a failure to write it from one to read it.</summary>
    /// <exception cref="OutputException"><paramref name="to"/> could not be written.</exception>
    public static async Task CopyAsync(Stream from, Stream to, CancellationToken cancel)
    {
        byte[] piece = ArrayPool<byte>.Shared.Rent(1 << 16);
        try
        {
            int n;
            while ((n = await from.ReadAsync(piece, cancel).ConfigureAwait(false)) > 0)
            {
                try
                {
                    await to.WriteAsync(piece.AsMemory(0, n), cancel).ConfigureAwait(false);
                }
                catch (Exception e)
                {
                    throw new OutputException(e);
                }
            }

            try
            {
                await to.FlushAsync(cancel).ConfigureAwait(false);
            }
            catch (Exception e)
            {
                throw new OutputException(e);
            }
        }
        finally
        {
            ArrayPool<byte>.Shared.Return(piece);
        }
    }
}
