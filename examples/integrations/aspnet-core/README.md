# ASP.NET Core invoice example

Run this directory with the .NET 8 SDK or newer:

```sh
dotnet run --urls http://localhost:8080
```

It references the [.NET library](../../../bindings/dotnet/README.md) of this repository. The
library uses `FERROREPORT_BIN` if set, then looks for the engine on the PATH, and can download its
matching release on first use. To use a local build, set `FERROREPORT_BIN` to the absolute path of
the executable before starting the app. To use a `ferroreport serve` instead, set `FERROREPORT_URL`
(and `FERROREPORT_TOKEN`).

Download the sample invoice in either format:

```sh
curl --fail 'http://localhost:8080/invoices/1?format=pdf' -o invoice.pdf
curl --fail 'http://localhost:8080/invoices/1?format=xlsx' -o invoice.xlsx
```

Each report is streamed to the HTTP response as it is made, and a client that goes away stops its
render. The in-memory sample contains invoice 1.
