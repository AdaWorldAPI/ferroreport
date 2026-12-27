using CristianEncarnacion.Ferroreport;

var builder = WebApplication.CreateBuilder(args);

// One engine for the whole application. FERROREPORT_URL makes it a `ferroreport serve` instead of
// a child process per report; nothing else changes.
string? server = builder.Configuration["FERROREPORT_URL"];
builder.Services.AddSingleton(server is null
    ? Ferroreport.Local()
    : Ferroreport.Server(new Uri(server), builder.Configuration["FERROREPORT_TOKEN"]));

var app = builder.Build();
string template = Path.Combine(AppContext.BaseDirectory, "reports", "invoice.jrxml");

app.MapGet("/invoices/{id:long}", async (long id, HttpContext http, Ferroreport engine, string format = "pdf") =>
{
    if (id != 1)
    {
        http.Response.StatusCode = StatusCodes.Status404NotFound;
        return;
    }

    Format? output = format switch { "pdf" => Format.Pdf, "xlsx" => Format.Xlsx, _ => null };
    if (output is null)
    {
        http.Response.StatusCode = StatusCodes.Status400BadRequest;
        await http.Response.WriteAsync("Use pdf or xlsx", http.RequestAborted);
        return;
    }

    http.Response.ContentType = output.Value.MediaType();
    http.Response.Headers.ContentDisposition = $"attachment; filename=invoice-{id}.{format}";

    // The document leaves as it is made, and a client that closes the connection stops the render.
    await engine.Template(template)
        .Rows(Lines())
        .Param("COMPANY", "Example Stationery")
        .Param("INVOICE_NO", "INV-1")
        .Param("CUSTOMER", "Example Books")
        .Param("ISSUED", new DateOnly(2026, 1, 15))
        .Param("TAX_RATE", 0.10m)
        .Format(output.Value)
        .RenderToAsync(http.Response.Body, http.RequestAborted);
});

app.Run();

// The lines of the invoice: from a database, this is `.Rows(await command.ExecuteReaderAsync())`.
static IEnumerable<Dictionary<string, object?>> Lines()
{
    yield return new()
    {
        ["sku"] = "P-1", ["description"] = "Notebook", ["qty"] = 2, ["price"] = 4.50m, ["discount"] = 0m,
    };
}
