using System;
using System.Collections.Generic;
using System.Data.SqlTypes;
using System.Globalization;
using System.Numerics;
using System.Text.Json;
using System.Text.Json.Nodes;
using CristianEncarnacion.Ferroreport;
using Xunit;

namespace Reports.Tests;

public class ValueTests
{
    [Fact]
    public void ValuesBecomeTheJsonTheEngineReads()
    {
        var row = new Dictionary<string, object?>
        {
            ["name"] = "Añasco \"x\"\n\\ 😀 <b>&'",
            ["price"] = 185.00m,
            ["qty"] = 3,
            ["ratio"] = 0.5,
            ["bad"] = double.NaN,
            ["when"] = new DateOnly(2026, 3, 5),
            ["at"] = new DateTime(2026, 3, 5, 10, 30, 0),
            ["logo"] = new byte[] { 1, 2, 3 },
            ["lines"] = new[] { new Dictionary<string, int> { ["n"] = 1 } },
            ["none"] = null,
            ["nothing"] = DBNull.Value,
            ["ctrl"] = "\u0001",
        };
        // System.Text.Json writes a quote as ", and what is outside the BMP as a pair of escapes.
        JsonElement back = JsonDocument.Parse(JsonLines.Text(row)).RootElement;
        Assert.Equal("Añasco \"x\"\n\\ 😀 <b>&'", back.GetProperty("name").GetString());
        row.Remove("name");
        Assert.Equal(
            "{\"price\":\"185.00\",\"qty\":3,\"ratio\":0.5,\"bad\":null,\"when\":\"2026-03-05\",\"at\":\"2026-03-05T10:30:00\","
                + "\"logo\":\"AQID\",\"lines\":[{\"n\":1}],\"none\":null,\"nothing\":null,\"ctrl\":\"\\u0001\"}",
            JsonLines.Text(row));
    }

    [Theory]
    [InlineData("es-ES")]
    [InlineData("de-CH")]
    [InlineData("ar-SA")]
    [InlineData("fa-IR")]
    [InlineData("sv-SE")]
    public void TheCultureOfTheThreadPlaysNoPart(string culture)
    {
        CultureInfo before = CultureInfo.CurrentCulture;
        CultureInfo.CurrentCulture = new CultureInfo(culture);
        try
        {
            Assert.Equal("\"-1234567.8900\"", JsonLines.Text(-1234567.8900m));
            Assert.Equal("-1234567.89", JsonLines.Text(-1234567.89));
            Assert.Equal("-1.5", JsonLines.Text(-1.5f));
            Assert.Equal("-7", JsonLines.Text((short)-7));
            Assert.Equal("-12345678901234567890", JsonLines.Text(BigInteger.Parse("-12345678901234567890", CultureInfo.InvariantCulture)));
            Assert.Equal("\"2026-03-05T14:30:09.12\"", JsonLines.Text(new DateTime(2026, 3, 5, 14, 30, 9, 120)));
            Assert.Equal("\"2026-03-05\"", JsonLines.Text(new DateOnly(2026, 3, 5)));
            Assert.Equal("\"14:30:09\"", JsonLines.Text(new TimeOnly(14, 30, 9)));
            Assert.Equal("\"-1.02:03:04\"", JsonLines.Text(-new TimeSpan(1, 2, 3, 4)));
        }
        finally
        {
            CultureInfo.CurrentCulture = before;
        }
    }

    [Fact]
    public void NumbersKeepEveryDigit()
    {
        Assert.Equal("\"79228162514264337593543950335\"", JsonLines.Text(decimal.MaxValue));
        Assert.Equal("\"0.0000000000000000000000000001\"", JsonLines.Text(0.0000000000000000000000000001m));
        Assert.Equal("\"1.10\"", JsonLines.Text(1.10m));
        Assert.Equal("18446744073709551615", JsonLines.Text(ulong.MaxValue));
        Assert.Equal("-9223372036854775808", JsonLines.Text(long.MinValue));
        Assert.Equal("0.1", JsonLines.Text(0.1f));
        Assert.Equal("0.30000000000000004", JsonLines.Text(0.1 + 0.2));
        Assert.Equal("null", JsonLines.Text(float.PositiveInfinity));
        Assert.Equal("null", JsonLines.Text(SqlDecimal.Null));
    }

    [Fact]
    public void DatesAreWrittenAsTheyShow()
    {
        var noon = new DateTime(2026, 3, 5, 12, 0, 0);
        Assert.Equal("\"2026-03-05T12:00:00\"", JsonLines.Text(DateTime.SpecifyKind(noon, DateTimeKind.Utc)));
        Assert.Equal("\"2026-03-05T12:00:00\"", JsonLines.Text(DateTime.SpecifyKind(noon, DateTimeKind.Local)));
        Assert.Equal("\"2026-03-05T12:00:00-04:00\"", JsonLines.Text(new DateTimeOffset(noon, TimeSpan.FromHours(-4))));
        Assert.Equal("\"2026-03-05T12:00:00.1234567+00:00\"", JsonLines.Text(new DateTimeOffset(noon.AddTicks(1234567), TimeSpan.Zero)));
    }

    [Fact]
    public void OtherValuesBecomeTextOrTheirJson()
    {
        Assert.Equal("\"Friday\"", JsonLines.Text(DayOfWeek.Friday));
        Assert.Equal("\"x\"", JsonLines.Text('x'));
        Assert.Equal("\"0f8fad5b-d9cb-469f-a165-70867728950e\"", JsonLines.Text(Guid.Parse("0f8fad5b-d9cb-469f-a165-70867728950e")));
        Assert.Equal("{\"a\":[1,true]}", JsonLines.Text(JsonNode.Parse("{\"a\": [1, true]}")));
        Assert.Equal("{\"a\":1.50}", JsonLines.Text(JsonDocument.Parse("{\"a\": 1.50}").RootElement));
        Assert.Equal("[1,[\"b\"]]", JsonLines.Text(new object[] { 1, new List<string> { "b" } }));
        // Half of a surrogate pair is not text: it is replaced, not sent on as broken JSON.
        Assert.Equal("a\uFFFD", JsonDocument.Parse(JsonLines.Text("a\uD83D")).RootElement.GetString());
        // Something that holds itself is an error, not the end of the process.
        var loop = new Dictionary<string, object?>();
        loop["self"] = loop;
        Assert.Throws<InvalidOperationException>(() => JsonLines.Text(loop));
    }

    [Fact]
    public void FormatsFollowFileNames()
    {
        Assert.Equal(Format.Xlsx, Formats.Of("Sales.XLSX"));
        Assert.Equal(Format.Html, Formats.Of("preview.htm"));
        Assert.Equal(Format.Pdf, Formats.Of("invoice"));
        Assert.Equal(Format.Ods, Formats.Of("sales.ods"));
        Assert.Equal(Format.Odt, Formats.Of("letter.odt"));
        Assert.Equal(Format.Pptx, Formats.Of("Board.PPTX"));
        Assert.Equal("text/csv; charset=utf-8", Format.Csv.MediaType());
        foreach (Format format in Enum.GetValues<Format>())
        {
            Assert.Equal(format, Formats.Of("a." + format.Id()));
            Assert.NotEmpty(format.MediaType());
        }
    }

    [Fact]
    public void WrongUseIsSaidAtOnce()
    {
        Ferroreport local = Ferroreport.Local();
        Assert.Throws<InvalidOperationException>(() => local.Named("invoice"));
        Assert.Throws<ArgumentException>(() => local.Template(""));
        Assert.Throws<ArgumentOutOfRangeException>(() => local.Source("").Timeout(TimeSpan.Zero));
        Assert.Throws<ArgumentException>(() => Ferroreport.Server(new Uri("ftp://reports")));
        Assert.Throws<InvalidOperationException>(() => Ferroreport.Server(new Uri("http://reports")).Named("a").Attach("invoice.xml"));
    }

    [Fact]
    public void TheMessageIsTheEnginesLastWord()
    {
        Assert.Equal("bad template", LocalEngine.Error("warning: a font\nerror: bad template", 1));
        Assert.Equal("one\ntwo", LocalEngine.Error("error: one\ntwo", 1));
        Assert.Equal("Killed", LocalEngine.Error("Killed", 137));
        Assert.Equal("the engine stopped with status 137", LocalEngine.Error("", 137));
        Assert.Equal("no \"x\"", ServerEngine.ErrorOf("{\"error\": \"no \\\"x\\\"\"}", 422));
        Assert.Equal("the server answered 502: <html>", ServerEngine.ErrorOf("<html>", 502));
        Assert.Equal("the server answered 503", ServerEngine.ErrorOf("", 503));
    }
}
