using System;
using System.Collections.Generic;
using System.Data.Common;
using System.IO;
using System.Threading;
using System.Threading.Tasks;

namespace CristianEncarnacion.Ferroreport;

/// <summary>The rows could not be read: the inner exception is the caller's own.</summary>
internal sealed class RowsException(Exception cause) : Exception("cannot read the rows: " + cause.Message, cause);

/// <summary>The rows of a report, read one at a time while it renders.</summary>
internal abstract class Rows
{
    /// <summary>Reads the next row and writes it as a line; false when there are no more.</summary>
    protected abstract ValueTask<bool> NextAsync(JsonLines lines, CancellationToken cancel);

    /// <summary>Lets go of what reading opened.</summary>
    protected abstract void End();

    /// <summary>Sends every row to <paramref name="to"/>, after what <paramref name="lines"/> already holds.</summary>
    /// <returns>How many rows there were.</returns>
    /// <exception cref="RowsException">A row could not be read.</exception>
    public async Task<long> SendAsync(JsonLines lines, Stream to, CancellationToken cancel)
    {
        long count = 0;
        try
        {
            while (true)
            {
                cancel.ThrowIfCancellationRequested();
                bool more;
                try
                {
                    more = await NextAsync(lines, cancel).ConfigureAwait(false);
                }
                catch (Exception e)
                {
                    throw new RowsException(e);
                }

                if (!more)
                {
                    break;
                }

                count++;
                if (lines.IsFull)
                {
                    await lines.SendAsync(to, cancel).ConfigureAwait(false);
                }
            }
        }
        finally
        {
            try
            {
                End();
            }
            catch (Exception)
            {
                // The rows were read, or failed with an error that says more than this one.
            }
        }

        await lines.SendAsync(to, cancel).ConfigureAwait(false);
        return count;
    }

    /// <summary>Rows from a sequence of dictionaries.</summary>
    public sealed class FromSequence(IEnumerable<IReadOnlyDictionary<string, object?>> rows) : Rows
    {
        private IEnumerator<IReadOnlyDictionary<string, object?>>? _at;

        protected override ValueTask<bool> NextAsync(JsonLines lines, CancellationToken cancel)
        {
            _at ??= rows.GetEnumerator();
            if (!_at.MoveNext())
            {
                return ValueTask.FromResult(false);
            }

            JsonLines.Write(lines.Json, _at.Current);
            lines.EndLine();
            return ValueTask.FromResult(true);
        }

        protected override void End() => _at?.Dispose();
    }

    /// <summary>Rows from a query. The reader stays its owner's to close.</summary>
    public sealed class FromReader(DbDataReader reader) : Rows
    {
        private string[]? _names;

        protected override async ValueTask<bool> NextAsync(JsonLines lines, CancellationToken cancel)
        {
            if (!await reader.ReadAsync(cancel).ConfigureAwait(false))
            {
                return false;
            }

            if (_names is null)
            {
                _names = new string[reader.FieldCount];
                for (int i = 0; i < _names.Length; i++)
                {
                    _names[i] = reader.GetName(i);
                }
            }

            lines.Json.WriteStartObject();
            for (int i = 0; i < _names.Length; i++)
            {
                lines.Json.WritePropertyName(_names[i]);
                JsonLines.Write(lines.Json, reader.GetValue(i));
            }

            lines.Json.WriteEndObject();
            lines.EndLine();
            return true;
        }

        protected override void End()
        {
        }
    }
}
