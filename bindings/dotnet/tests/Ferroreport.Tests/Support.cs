using System;
using System.Collections;
using System.Collections.Generic;
using System.Data.Common;
using System.IO;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using CristianEncarnacion.Ferroreport;
using Xunit;

// Some tests measure the memory of the process, or change its environment: one at a time.
[assembly: CollectionBehavior(DisableTestParallelization = true)]

namespace Reports.Tests;

/// <summary>A test that runs the engine: set FERROREPORT_BIN to a build of this repository.</summary>
public sealed class EngineFactAttribute : FactAttribute
{
    public EngineFactAttribute()
    {
        if (string.IsNullOrEmpty(Engine.Binary))
        {
            Skip = "set FERROREPORT_BIN to run the rendering tests";
        }
    }
}

internal static class Engine
{
    public static readonly string? Binary = Environment.GetEnvironmentVariable("FERROREPORT_BIN");

    public static readonly string Fixtures = FindFixtures();

    public static readonly string Large = Path.Combine(Fixtures, "09-large", "report.jrxml");

    /// <summary>A report that prints only how many rows it read.</summary>
    public const string Total = """
        <jasperReport name="total" pageWidth="200" pageHeight="100" columnWidth="200" leftMargin="0" rightMargin="0" topMargin="0" bottomMargin="0">
        <field name="id" class="java.lang.Integer"/><summary><band height="20"><textField><reportElement x="0" y="0" width="200" height="20"/>
        <textFieldExpression><![CDATA["rows " + $V{REPORT_COUNT}]]></textFieldExpression></textField></band></summary></jasperReport>
        """;

    public static Ferroreport Local() => Ferroreport.Local(Binary!);

    public static string Text(byte[] bytes) => Encoding.UTF8.GetString(bytes);

    public static string Start(byte[] bytes, int length) => Encoding.ASCII.GetString(bytes, 0, length);

    public static Report Invoice(Ferroreport engine) => Filled(engine.Template(Path.Combine(Fixtures, "02-invoice", "report.jrxml")));

    public static Report Filled(Report report) => report
        .Rows(InvoiceLines())
        .Param("COMPANY", "Ferro Industrial SRL")
        .Param("INVOICE_NO", "F-2026-0042")
        .Param("CUSTOMER", "Distribuidora Caribe, S.A.")
        .Param("ISSUED", new DateOnly(2026, 3, 5))
        .Param("TAX_RATE", 0.18m)
        .Now(new DateTime(2026, 3, 5, 10, 0, 0));

    public static List<Dictionary<string, object?>> InvoiceLines()
    {
        var rows = new List<Dictionary<string, object?>>();
        for (int i = 0; i < 46; i++)
        {
            rows.Add(new()
            {
                ["sku"] = "FX-" + (1000 + (7 * i)),
                ["description"] = i % 5 == 4 ? "Electric motor 5HP three-phase with mounting bracket \"heavy\" & warranty" : "Stainless steel valve 3/4\"",
                ["qty"] = 1 + (i % 9),
                ["price"] = 185.00m,
                ["discount"] = i % 3 == 0 ? 10.00m : null,
            });
        }

        return rows;
    }

    /// <summary>Rows made as they are asked for: <paramref name="count"/> of them, or without end; the one at <paramref name="failAt"/> throws.</summary>
    public static IEnumerable<Dictionary<string, object?>> People(int count = int.MaxValue, int failAt = -1, Action<int>? made = null)
    {
        for (int i = 0; i < count; i++)
        {
            if (i == failAt)
            {
                throw new InvalidOperationException($"row {i} failed");
            }

            made?.Invoke(i + 1);
            yield return new() { ["id"] = i + 1, ["name"] = $"Employee {i + 1}", ["department"] = "Sales", ["salary"] = 1000.5 + i };
        }
    }

    private static string FindFixtures()
    {
        for (DirectoryInfo? at = new(AppContext.BaseDirectory); at is not null; at = at.Parent)
        {
            string fixtures = Path.Combine(at.FullName, "fixtures");
            if (Directory.Exists(Path.Combine(fixtures, "09-large")))
            {
                return fixtures;
            }
        }

        throw new DirectoryNotFoundException("the repository's fixtures");
    }
}

/// <summary>A folder of its own for a test.</summary>
internal sealed class TestFolder : IDisposable
{
    public string Path { get; } = Directory.CreateTempSubdirectory("ferroreport-test-").FullName;

    public string File(string name) => System.IO.Path.Combine(Path, name);

    public void Dispose() => Directory.Delete(Path, recursive: true);
}

/// <summary>A stream that forgets what it is given, and tells.</summary>
internal sealed class Watched(Action<ReadOnlyMemory<byte>> written) : Stream
{
    public override bool CanRead => false;

    public override bool CanSeek => false;

    public override bool CanWrite => true;

    public override long Length => throw new NotSupportedException();

    public override long Position { get => throw new NotSupportedException(); set => throw new NotSupportedException(); }

    public override void Flush()
    {
    }

    public override int Read(byte[] buffer, int offset, int count) => throw new NotSupportedException();

    public override long Seek(long offset, SeekOrigin origin) => throw new NotSupportedException();

    public override void SetLength(long value) => throw new NotSupportedException();

    public override void Write(byte[] buffer, int offset, int count) => written(buffer.AsMemory(offset, count));

    public override ValueTask WriteAsync(ReadOnlyMemory<byte> buffer, CancellationToken cancellationToken = default)
    {
        written(buffer);
        return ValueTask.CompletedTask;
    }
}

/// <summary>A query of <c>id, name, department, salary</c> that makes its rows as they are read.</summary>
internal sealed class PeopleReader(int count, int stallAt = -1) : DbDataReader
{
    private static readonly string[] Names = ["id", "name", "department", "salary"];

    private int _at;
    private int _reading;

    /// <summary>How many rows were read.</summary>
    public int RowsRead => _at;

    /// <summary>Whether a read is going on.</summary>
    public bool Busy => Volatile.Read(ref _reading) != 0;

    public override int FieldCount => Names.Length;

    public override int Depth => 0;

    public override bool HasRows => count > 0;

    public override bool IsClosed => false;

    public override int RecordsAffected => -1;

    public override object this[int ordinal] => GetValue(ordinal);

    public override object this[string name] => GetValue(GetOrdinal(name));

    public override async Task<bool> ReadAsync(CancellationToken cancellationToken)
    {
        Interlocked.Increment(ref _reading);
        try
        {
            if (_at == stallAt)
            {
                await Task.Delay(Timeout.Infinite, cancellationToken);
            }

            return Read();
        }
        finally
        {
            Interlocked.Decrement(ref _reading);
        }
    }

    public override bool Read() => _at < count && ++_at > 0;

    public override string GetName(int ordinal) => Names[ordinal];

    public override int GetOrdinal(string name) => Array.IndexOf(Names, name);

    public override object GetValue(int ordinal) => ordinal switch
    {
        0 => _at,
        1 => "Employee " + _at,
        2 => _at % 7 == 0 ? DBNull.Value : "Sales",
        _ => 1000.50m + _at,
    };

    public override bool IsDBNull(int ordinal) => GetValue(ordinal) is DBNull;

    public override bool NextResult() => false;

    public override int GetValues(object[] values) => throw new NotSupportedException();

    public override IEnumerator GetEnumerator() => throw new NotSupportedException();

    public override string GetDataTypeName(int ordinal) => GetFieldType(ordinal).Name;

    public override Type GetFieldType(int ordinal) => GetValue(ordinal).GetType();

    public override bool GetBoolean(int ordinal) => (bool)GetValue(ordinal);

    public override byte GetByte(int ordinal) => (byte)GetValue(ordinal);

    public override long GetBytes(int ordinal, long dataOffset, byte[]? buffer, int bufferOffset, int length) => throw new NotSupportedException();

    public override char GetChar(int ordinal) => (char)GetValue(ordinal);

    public override long GetChars(int ordinal, long dataOffset, char[]? buffer, int bufferOffset, int length) => throw new NotSupportedException();

    public override DateTime GetDateTime(int ordinal) => (DateTime)GetValue(ordinal);

    public override decimal GetDecimal(int ordinal) => (decimal)GetValue(ordinal);

    public override double GetDouble(int ordinal) => (double)GetValue(ordinal);

    public override float GetFloat(int ordinal) => (float)GetValue(ordinal);

    public override Guid GetGuid(int ordinal) => (Guid)GetValue(ordinal);

    public override short GetInt16(int ordinal) => (short)GetValue(ordinal);

    public override int GetInt32(int ordinal) => (int)GetValue(ordinal);

    public override long GetInt64(int ordinal) => (long)GetValue(ordinal);

    public override string GetString(int ordinal) => (string)GetValue(ordinal);
}
