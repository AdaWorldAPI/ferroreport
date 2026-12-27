using System;
using System.Buffers;
using System.Collections;
using System.Collections.Generic;
using System.Data.SqlTypes;
using System.Globalization;
using System.IO;
using System.Numerics;
using System.Text;
using System.Text.Encodings.Web;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Threading;
using System.Threading.Tasks;

namespace CristianEncarnacion.Ferroreport;

/// <summary>
/// Writes .NET values as the JSON the engine reads, one value per line, into a buffer that is sent
/// and used again: however many rows there are, this is the memory they take.
/// </summary>
internal sealed class JsonLines : IDisposable
{
    /// <summary>How much is written before it is worth sending.</summary>
    public const int Full = 1 << 16;

    private static readonly JsonWriterOptions Options = new()
    {
        // The engine reads UTF-8: no need to write `ñ` as an escape. It is not a web page.
        Encoder = JavaScriptEncoder.UnsafeRelaxedJsonEscaping,
        SkipValidation = true,
    };

    private readonly ArrayBufferWriter<byte> _text = new(Full + (Full >> 2));

    public JsonLines()
    {
        Json = new Utf8JsonWriter(_text, Options);
    }

    /// <summary>What writes the current line.</summary>
    public Utf8JsonWriter Json { get; }

    public bool IsFull => _text.WrittenCount >= Full;

    public ReadOnlyMemory<byte> WrittenMemory => _text.WrittenMemory;

    public void Dispose() => Json.Dispose();

    /// <summary>The JSON of one value.</summary>
    public static string Text(object? value)
    {
        using var lines = new JsonLines();
        Write(lines.Json, value);
        lines.Json.Flush();
        return Encoding.UTF8.GetString(lines.WrittenMemory.Span);
    }

    public void EndLine()
    {
        Json.Flush();
        Json.Reset();
        _text.Write("\n"u8);
    }

    public async ValueTask SendAsync(Stream to, CancellationToken cancel)
    {
        if (_text.WrittenCount > 0)
        {
            await to.WriteAsync(_text.WrittenMemory, cancel).ConfigureAwait(false);
            _text.ResetWrittenCount();
        }
    }

    /// <summary>Writes a value. Nothing here depends on the culture of the thread.</summary>
    public static void Write(Utf8JsonWriter json, object? value)
    {
        CultureInfo invariant = CultureInfo.InvariantCulture;
        switch (value)
        {
            case null or DBNull or INullable { IsNull: true }:
                json.WriteNullValue();
                break;
            case string s:
                json.WriteStringValue(s);
                break;
            case bool b:
                json.WriteBooleanValue(b);
                break;
            case Enum:
                json.WriteStringValue(value.ToString());
                break;
            case int n:
                json.WriteNumberValue(n);
                break;
            case long n:
                json.WriteNumberValue(n);
                break;
            case decimal d:
                // As text, so that every digit arrives: 185.00 stays 185.00.
                json.WriteStringValue(d.ToString(invariant));
                break;
            case double d:
                Finite(json, d, double.IsFinite(d));
                break;
            case float f:
                if (float.IsFinite(f))
                {
                    json.WriteNumberValue(f);
                }
                else
                {
                    json.WriteNullValue();
                }

                break;
            case Half h:
                Finite(json, (double)h, Half.IsFinite(h));
                break;
            case sbyte or byte or short or ushort or uint or ulong or BigInteger or Int128 or UInt128:
                json.WriteRawValue(((IFormattable)value).ToString(null, invariant), skipInputValidation: true);
                break;
            case DateTime t:
                // The date and time it shows, whatever its Kind: the engine prints them as they are.
                json.WriteStringValue(t.ToString("yyyy-MM-dd'T'HH':'mm':'ss.FFFFFFF", invariant));
                break;
            case DateTimeOffset t:
                json.WriteStringValue(t.ToString("yyyy-MM-dd'T'HH':'mm':'ss.FFFFFFFzzz", invariant));
                break;
            case DateOnly d:
                json.WriteStringValue(d.ToString("yyyy-MM-dd", invariant));
                break;
            case TimeOnly t:
                json.WriteStringValue(t.ToString("HH':'mm':'ss.FFFFFFF", invariant));
                break;
            case byte[] bytes:
                json.WriteBase64StringValue(bytes);
                break;
            case ReadOnlyMemory<byte> bytes:
                json.WriteBase64StringValue(bytes.Span);
                break;
            case Memory<byte> bytes:
                json.WriteBase64StringValue(bytes.Span);
                break;
            case JsonElement element:
                element.WriteTo(json);
                break;
            case JsonDocument document:
                document.WriteTo(json);
                break;
            case JsonNode node:
                node.WriteTo(json);
                break;
            case IEnumerable<KeyValuePair<string, object?>> map:
                json.WriteStartObject();
                foreach (KeyValuePair<string, object?> entry in map)
                {
                    json.WritePropertyName(entry.Key);
                    Write(json, entry.Value);
                }

                json.WriteEndObject();
                break;
            case IDictionary map:
                json.WriteStartObject();
                foreach (DictionaryEntry entry in map)
                {
                    json.WritePropertyName(Convert.ToString(entry.Key, invariant) ?? "");
                    Write(json, entry.Value);
                }

                json.WriteEndObject();
                break;
            case IEnumerable items:
                json.WriteStartArray();
                foreach (object? item in items)
                {
                    Write(json, item);
                }

                json.WriteEndArray();
                break;
            default:
                // Guid, TimeSpan, char, Uri...: their text.
                json.WriteStringValue(Convert.ToString(value, invariant));
                break;
        }
    }

    private static void Finite(Utf8JsonWriter json, double value, bool finite)
    {
        if (finite)
        {
            json.WriteNumberValue(value);
        }
        else
        {
            json.WriteNullValue();
        }
    }
}
