# Security

ferroreport is built to render templates and data that come from people you do not trust. This
page says what that means, what limits protect the process, and how to report a problem.

## Reporting a vulnerability

Please report security problems privately through GitHub's
[security advisories](https://github.com/cristianEncarnacion/ferroreport/security/advisories/new)
rather than in a public issue. Include a template and data that show the problem if you can. You
will get an answer within a few days, and a fix as soon as possible.

## Threat model

This section states what ferroreport trusts, what it treats as hostile, what the code enforces,
and what stays the operator's job.

### Trusted

- **The operator and host configuration:** command-line flags, environment variables
  (`FERROREPORT_*`), `--templates`, `--resources`, registered fonts (`--font`, `--font-set`,
  `Renderer::register_font`) and font extensions (`jasperreports_extension.properties`, read by
  `Renderer::load_font_extensions` in `crates/ferroreport/src/lib.rs`), `--db` connections and
  credentials, and signing keys and certificates (`--sign-key`, `--sign-cert`).
- **The binary and its release files.** When the Java or the .NET library downloads an engine binary on first
  run, it fetches over HTTPS and verifies the archive against the release's `SHA256SUMS`
  (`bindings/java/src/main/java/io/github/cristianencarnacion/ferroreport/Binary.java`; disable
  with `-Dferroreport.download=false`; `bindings/dotnet/src/Ferroreport/Binary.cs`; disable with
  `FERROREPORT_DOWNLOAD=0`).

### Not trusted

- **Templates:** JRXML, `.ferro`, style templates (`.jrtx`), and subreports supplied by callers or
  sent in a request. In `ferroreport serve`, `--db` is only attached to templates loaded from the
  operator's `--templates` directory, never to inline templates sent in `POST /render` (`prepare()`
  in `crates/ferroreport-cli/src/serve.rs`). A request for such a template cannot bring files
  (`resources` is refused with `400`), so its subreports, style templates and imported parts come
  only from the server's folders. Parsed templates are cached per template text and per folders
  and request files read, so one request's files never reach another request's template.
- **Rows and parameters.** On database-backed templates, `$P{}` values are sent as bound query
  parameters (`prepare()` in `crates/ferroreport/src/sql.rs`), and `serve` rejects request
  parameters that the main query pastes in as `$P!{}` SQL text (`pasted_params()` in
  `crates/ferroreport-cli/src/serve.rs`, tested by `finds_the_parameters_pasted_into_a_query`).
  With `--db`, a request also cannot set a parameter, send rows or set a locale when that value
  would be pasted into the text of any query the template, its datasets or its subreports run, or
  would choose which subreport is loaded (`crates/ferroreport-cli/src/guard.rs`). ferroreport
  follows these values through subreport and dataset parameters, parameters maps, default values,
  variables and `$R{}` texts; where it cannot tell which subreport will be loaded before the
  render, it refuses everything handed to it. Queries still run with the database user's rights:
  give `--db` a user that can only read what the reports need.
- **Images and other resources sent in a request** (`resources`, `data:` URIs, `byte[]` fields).
- **HTTP clients** talking to `ferroreport serve`, including request headers such as
  `X-Request-Id` (`request_id()` in `crates/ferroreport-cli/src/serve.rs` keeps only printable
  ASCII up to 128 characters, tested by
  `requests_keep_their_own_id_when_it_is_printable_and_short`).

### What is protected

- **The host.**
  - *No code runs.* Expressions are interpreted from a fixed allow-list (`eval()` in
    `crates/ferroreport/src/expr/eval.rs`, tested by `dangerous_expressions_are_rejected`),
    `.jasper` files are never deserialized (`ImageStore::load_report()` in
    `crates/ferroreport/src/image.rs` reads `.jrxml` or `.ferro` instead), XML `DOCTYPE`
    declarations and custom entities are refused (`parse_with()` in
    `crates/ferroreport/src/xml.rs`, tested by `rejects_doctype`), and HTML output escapes all
    template and data text with no scripts (`escape()` in `crates/ferroreport/src/html.rs`, tested
    by `html_pages_carry_the_report_as_text_and_escape_it` in
    `crates/ferroreport/tests/streaming.rs`).
  - *No files outside the resource folders.* Images, subreports, style templates, resource bundles
    and `.ferro` imports are confined to the configured roots by `check_relative()`,
    `ImageStore::resolve()` and `ImageStore::read_every()` (`crates/ferroreport/src/image.rs`,
    tested by `rejects_paths_outside_the_resource_directory`,
    `refuses_links_out_of_the_resource_directory`, and
    `templates_outside_the_resource_dirs_are_refused` in `crates/ferroreport/tests/subreports.rs`),
    refusing absolute paths, `..` and symlinks pointing outside; with no resource folder, nothing
    is read from disk. Named templates in `serve` are confined to `--templates` by `safe_name()`
    and a `canonicalize()` prefix check in `prepare()` (`crates/ferroreport-cli/src/serve.rs`,
    tested by `template_names_stay_relative`). SVG parsing disables external file and URL
    resolution (`svg::parse()` in `crates/ferroreport/src/svg.rs`).
  - *No network from templates or data.* `ImageStore::load_location()` and
    `ImageStore::load_report()` (`crates/ferroreport/src/image.rs`) refuse `://` locations (only
    `data:` URIs are accepted for images), `svg::parse()` disables remote hrefs, and `eval()` has
    no network operations.
- **Availability.** Structural caps apply on every entry point: XML depth (`MAX_DEPTH = 100` in
  `crates/ferroreport/src/xml.rs`, tested by `rejects_deep_nesting`), expression depth
  (`MAX_DEPTH = 256` in `crates/ferroreport/src/expr/parser.rs`, tested by
  `rejects_expressions_nested_too_deep`), finite template sizes up to 10 million (`number()` in
  `crates/ferroreport/src/jrxml.rs`, tested by `sizes_that_are_not_numbers_of_points_are_refused`
  in `crates/ferroreport/tests/hostile.rs`), style-template and `.ferro` import nesting
  (`MAX_STYLE_TEMPLATES = 8` in `jrxml.rs`; depth 16 in `imports()` in
  `crates/ferroreport/src/template.rs`), image dimensions before decoding (`MAX_PIXELS = 64_000_000`
  in `crates/ferroreport/src/image.rs` for PNG, GIF and TIFF, tested by
  `refuses_images_claiming_huge_sizes`; JPEG has no pixel cap: only its header is read, its pixels
  are never decompressed and its bytes are passed on as they are),
  subreport/table/list nesting and total runs (`MAX_SUBREPORT_DEPTH = 8`,
  `MAX_SUBREPORT_RUNS = 500_000` in `crates/ferroreport/src/fill.rs`, tested by
  `runaway_recursion_is_stopped` in `crates/ferroreport/tests/subreports.rs`), and single JSON row
  size (`MAX_ROW_BYTES = 256 MB` in `crates/ferroreport/src/data.rs`). Page, row and time limits
  are enforced by `Limits::check_pages()` and the free functions `check_time()` and `count_rows()` in
  `crates/ferroreport/src/fill.rs` (tested by `limits_stop_a_render`,
  `a_row_limit_stops_a_report_that_reads_more_than_it_prints` and
  `the_row_limit_counts_the_rows_of_subreports_and_datasets` in
  `crates/ferroreport/tests/streaming.rs`, `the_time_limit_reaches_tables_inside_the_report` in
  `crates/ferroreport/tests/hostile.rs`, and `the_row_limit_counts_the_rows_of_subreport_queries`
  in `crates/ferroreport/tests/sql.rs`). In `serve`, `check()` refuses to bind a non-local address
  without `--token` or `--allow-anonymous` (tested by `a_public_address_needs_a_token`),
  `answer()` enforces `--max-body`, `--max-rows` goes to `Renderer::max_rows` and its
  `Error::Limit` is answered `413` by `status_of()` (tested by
  `a_report_that_reads_too_many_rows_is_answered_413_and_counted`), `RateLimiter::allow()`
  enforces `--rate-limit` (tested by `clients_are_limited_per_minute`), and `Spool` in
  `crates/ferroreport-cli/src/spool.rs` enforces `--spool-memory` and `--spool-disk` (tested by
  `refuses_what_does_not_fit`). Mutation tests (`crates/ferroreport/tests/hostile.rs`) run on every
  push, and libFuzzer targets live in `fuzz/fuzz_targets/` (`template.rs`, `expression.rs`,
  `rows.rs`, `query.rs`).
- **Other requests on the same server.** Input, limit and spool errors return `400`, `413`, `422`
  or `507` (`status_of()` in `crates/ferroreport-cli/src/serve.rs`, tested by
  `errors_are_answered_with_the_status_that_says_whose_they_are`). An unexpected panic during a
  render is caught with `std::panic::catch_unwind` in the worker loop (`run()`) and in
  `respond_streaming()`, answers `500` (or aborts a chunked stream without the closing `0` chunk
  if bytes were already sent, `Streamed::send()`, tested by
  `a_streamed_document_ends_with_the_last_chunk_only_when_it_is_whole`), and the server keeps
  serving other requests.
- **Secrets.** PDF encryption passwords (`Encryption`'s `Debug` impl redacts them in
  `crates/ferroreport/src/crypt.rs`; `Report.java` passes them via environment variables), signing
  passwords (`FERROREPORT_SIGN_PASSWORD` in `crates/ferroreport-cli/src/signing.rs`), database
  passwords (`FERROREPORT_DB_PASSWORD` in `crates/ferroreport-cli/src/db.rs`), and the bearer token
  (compared in constant time by `same_secret()` in `crates/ferroreport-cli/src/serve.rs`, whose
  answers `secrets_compare_exactly` tests) are never written to rendered output or access logs
  (`AccessLog::line()` in `crates/ferroreport-cli/src/serve.rs`, tested by
  `an_access_log_line_is_one_json_object`). Pass secrets through environment variables rather than
  CLI arguments or `--db` URLs so they stay out of process lists and URL parse errors. Note that
  the JSON access log's `error` field can quote up to 300 characters of a malformed input value.

### Out of scope, or the operator's job

- **TLS.** `ferroreport serve` speaks plain HTTP (`TcpListener` and `tiny_http::Server` in
  `serve::run()`). Put a reverse proxy in front to terminate TLS.
- **Access control beyond one bearer token.** `serve` checks a single shared `--token` (`answer()`
  in `crates/ferroreport-cli/src/serve.rs`) for every route except `GET /health`. Per-user or
  per-route authorization belongs in the caller or proxy.
- **Keeping one tenant's templates from another's in a shared `--templates` folder.** Any client
  with the bearer token can request any relative path inside `--templates` (`safe_name()` in
  `serve.rs`). Run separate instances or enforce tenant routing in a proxy.
- **Renders with no limits set.** `Limits::default()` (`crates/ferroreport/src/fill.rs`) and
  `Renderer::max_rows` leave time, page and row limits unset (and `serve --timeout 0` disables its
  timeout). Without limits, untrusted templates or data can exhaust CPU, memory or disk.
- **Timing side channels.** Only the bearer token comparison is constant-time (`same_secret()` in
  `serve.rs`); render duration, template cache hits (`TemplateCache`) and error paths are not.
- **Bugs in PDF readers** (and other viewers opening exported XLSX, DOCX, PPTX, ODS, ODT, CSV or
  HTML files).
- **CSV formula injection without `--csv-safe`.** `CsvOptions::default()` in
  `crates/ferroreport/src/csv.rs` leaves `guard_formulas` off to match JasperReports byte for byte
  (tested by `spots_formulas_but_not_numbers`); enable `--csv-safe` (`csvSafe`, `csv_safe=True`,
  `CsvOptions::guard_formulas`) when untrusted CSV output may be opened in a spreadsheet.

### Default limits by entry point

Structural caps (nesting, image pixels, subreport depth and runs) are always on. Operational limits
differ by entry point:

| Entry point | Time limit | Page limit | Row limit | Request / row size |
|---|---|---|---|---|
| `ferroreport serve` (`crates/ferroreport-cli/src/main.rs` `serve()`) | `60 s` (`--timeout`, `0` for none) | none (`--max-pages`) | none (`--max-rows`) | `50 MB` body (`--max-body`; first line only for NDJSON); `256 MB` per streamed row (`MAX_ROW_BYTES`); `32 MB` spool memory / `4 GB` spool disk |
| `ferroreport watch` (`crates/ferroreport-cli/src/main.rs`, the preview check) | `10 s` (fixed) | `50` (fixed) | none | none beyond `MAX_ROW_BYTES` |
| `ferroreport render` (`crates/ferroreport-cli/src/main.rs` `render()`) | none (`--timeout`) | none (`--max-pages`) | none (`--max-rows`) | `256 MB` per JSON row (`--max-row`, `MAX_ROW_BYTES`) |
| Rust library (`Renderer::new()`, `crates/ferroreport/src/lib.rs`) | none (`Limits::default()`) | none (`Limits::default()`) | none (`Renderer::max_rows`) | `256 MB` per JSON row in `JsonRows` (`MAX_ROW_BYTES`) |
| Python (`bindings/python/src/lib.rs` `render()`) | none (`timeout=`) | none (`max_pages=`) | none (`max_rows=`) | `256 MB` per JSON row via `JsonRows` |
| JavaScript / Wasm (`bindings/wasm/src/lib.rs` `render()`) | none (no clock in Wasm) | none (`maxPages`) | none (`maxRows`) | bounded by Wasm / JS memory |
| Java (`Ferroreport.local()`, `Report.java`) | none (`.timeout()`) | none (`.maxPages()`) | none (`.maxRows()`) | `256 MB` per JSON row (calls `ferroreport render`); `Ferroreport.server()` uses the server's limits |

## What a template cannot do

- **Run code.** Expressions are interpreted from a fixed list of operations (string, number, date
  and collection methods, formatting). There is no reflection, no class loading, no `Runtime`, no
  Groovy `execute()`, and compiled `.jasper` files are never deserialized: a subreport named
  `x.jasper` is read from `x.jrxml`.
- **Read files outside its resource directories.** Images and subreports are read only from the
  template's own directory and the ones you add. Absolute paths, `..` and symbolic links that
  point outside those directories are refused. Without a resource directory nothing is read
  from disk (the JavaScript build never touches it).
- **Use the network.** `http://`, `https://` and `file://` locations are not fetched.
- **Expand XML entities.** Templates with a `DOCTYPE` are refused, so entity bombs and external
  entities (XXE) cannot work.

## Limits on resources

A template or its data cannot make a render use unbounded stack, memory or time:

| Limit | Value |
|---|---|
| Element nesting in a template | 100 levels |
| Expression nesting (parentheses, operators, calls) | 256 levels |
| Image size | 64 million pixels, checked before decoding |
| Subreport nesting | 8 levels |
| Subreports, tables and lists filled in one render | 500,000 |
| Sizes in a template (widths, heights, font sizes) | finite numbers up to 10 million; `inf`, `NaN` and the like are refused |
| Pages in a report | yours to set: `--max-pages`, `Limits::max_pages`, `max_pages=`, `maxPages` |
| Rows read in one render (the report's and those of its subreports, tables, lists, charts and crosstabs, together) | yours to set: `--max-rows`, `Renderer::max_rows`, `max_rows=`, `maxRows`, `.maxRows(n)` |
| Time for a render | yours to set: `--timeout`, `Limits::timeout`, `timeout=`; 60 s by default in `ferroreport serve` |
| One row of JSON data | 256 MB by default (`--max-row`, `JsonRows::max_row_bytes`); the buffer never grows past the limit before the row is refused |
| HTTP request body (`ferroreport serve`) | 50 MB by default (`--max-body`). Rows sent one per line (`application/x-ndjson`) are read as they are needed and have no size limit of their own: the time, page and row limits stop them |
| Memory for one document waiting to be sent | 32 MB by default (`--spool-memory`); the rest goes to a file |
| Disk for documents waiting to be sent, all requests together | 4 GB by default (`--spool-disk`); over it the answer is `507` |

Other inputs grow the work in proportion to their size: pages follow the rows of the data. That
is what the page, row and time limits are for: set them whenever templates or data come from other
people. A report can read many rows and print few pages (only a summary, totals by group with an
empty detail, one chart over all the rows): the row limit stops it at the first row past it,
where the page limit would not stop it at all. The time limit is checked on every page, every few hundred rows and at every
subreport, table and list, so it also stops work that happens inside them. (In the browser
build there is no clock to check: use `maxPages` and `maxRows` there.)

Memory does not grow with the report: rows are read as they are needed and each page is
written as it is finished, in PDF, Excel, Word, CSV and HTML alike. What is kept until the end
is small and grows only with what the report declares: page totals waiting for the last page
("page X of Y"), Excel's styles, merged ranges, pictures and links, the PDF's bookmarks and
named anchors. Encrypted PDFs are encrypted object by object as they are written.

## PDF encryption

`--user-password`, `--owner-password` and `--permissions` (and the template's
`net.sf.jasperreports.export.pdf.encrypted` properties) encrypt PDFs with AES-256, the standard
security handler of PDF 2.0 (revision 6). Keys, salts and initialization vectors come from the
operating system's random numbers. Without an owner password, a random one nobody knows is used,
so the permissions cannot be lifted. Permissions are honoured by readers, not enforced by
cryptography: anyone who can open the document can read it, so use a user password for
documents that must stay private. Pass passwords through `FERROREPORT_PDF_USER_PASSWORD` and
`FERROREPORT_PDF_OWNER_PASSWORD` rather than the command line, where other users of the machine
can see them; ferroreport never writes them to its output or its logs.

## How this is tested

- **Mutation tests on every push.** Each test template and its data are damaged thousands of
  ways (bytes flipped, pieces cut, repeated and swapped, numbers blown up, markup injected) and
  rendered to PDF, Excel and CSV on a 1 MB stack under a page and time limit. The engine must
  answer with a document or an error: a panic or a hang fails the build. Run other mutations
  with `HOSTILE_SEED=<n> cargo test --test hostile`. These tests found, before any release
  carried them, an infinite loop on an infinite cell height, a crash in the Excel exporter on
  negative sizes, a crash on a color with non-ASCII characters and an overflow on a font of
  size 0.
- **Attack templates.** Deep nesting, image bombs, links out of the resource directory and
  subreports that multiply are each covered by a test.
- **Dependencies.** `cargo deny` runs on every push and once a week: known vulnerabilities,
  licenses (permissive only) and sources (crates.io only).

## The HTTP server

`ferroreport serve` listens on `127.0.0.1` unless told otherwise, and refuses to start on any
other address without a token (`--token` or `FERROREPORT_TOKEN`): requests must then send
`Authorization: Bearer <token>`, compared in constant time. If the port can only be reached by
your own services (a private network, a sidecar), say so with `--allow-anonymous` or
`FERROREPORT_ALLOW_ANONYMOUS=1`. The Docker image listens on `0.0.0.0`, so it needs one or the
other. Template names in URLs must be
relative paths inside `--templates`. A failure while rendering one request answers `500` and
does not stop the server. `GET /health` answers without the token (it only says the server is up); every other
path, `GET /metrics` included, needs it.

The access log (`--access-log`, plain or `json`) holds the method, the path without its query,
the status, the time, the request ID and, for a render, the template's name, the format and how
many pages, rows and bytes came out, and the error message the client was sent (its first 300
characters). It never holds the token, the request body, parameter values or rows, except that
an error message can quote the value that could not be read (`cannot convert ... to ...`), and
it can quote a template name or a field name from the request. A client's `X-Request-Id` is kept only when it is
printable ASCII of 128 characters or fewer, so it cannot break a log line or a header.

Every render runs under `--timeout` (60 seconds unless you change it), `--max-pages` and
`--max-rows` (no limit unless you set one); a render that goes over answers `413` and is counted
in `ferroreport_render_limited_total`. The number of renders at
once is `--workers`, and `--rate-limit <n>` caps the requests per minute from one client address
(over it, the answer is `429` with `Retry-After`). Behind a reverse proxy every request comes
from the proxy's address, so set the limit there instead.

A document is kept until it is complete (in memory up to `--spool-memory`, then in a file in
`--spool-dir`, unlinked as soon as it is created so that it cannot outlive the server) and
sent with its length, so an error is never half a document. The files of all requests together
stay under `--spool-disk`; a document that does not fit is answered with `507`. A client can
ask for the document as it renders instead (`Prefer: respond-streaming`): nothing is kept
then, a client that disconnects stops its render within milliseconds, and a render that fails
after its first bytes ends the response in a way HTTP clients report as an error rather than
as a complete document. Without that header, a client that disconnects is only noticed when
the document is sent, so its render costs at most `--timeout`.

## Spreadsheet exports

XLSX and CSV exports contain the report's text exactly as JasperReports writes it. A value that
starts with `=`, `+`, `-` or `@` is written as text in XLSX, but spreadsheet programs may treat
it as a formula when they open a CSV file. If your data comes from other people and the CSV
will be opened in a spreadsheet, turn on the formula guard (`--csv-safe`, `csv_safe=True`,
`csvSafe: true`, `CsvOptions::guard_formulas`): such values get an apostrophe in front, which
spreadsheets show as text. Plain numbers such as `-12.50` are left alone. It is off by default
so that the CSV stays byte for byte what JasperReports writes.

## HTML output

The HTML export writes the report's text as text. Everything that comes from the template or the
data is escaped, so a value such as `<script>` shows as those characters and cannot run. The
page holds no scripts and loads nothing from the network: images are embedded.

## The Java library

The Java library runs the engine as a child process (or talks to a server). If no engine is
installed it downloads the release with its own version from this project's GitHub releases over
HTTPS and checks it against the release's SHA-256 list before installing it in the user's cache
directory. Where programs may not be fetched at run time, install the engine in the image and
set `-Dferroreport.download=false`.

## Dependencies

`cargo deny` (see `deny.toml`) reports no known vulnerabilities in the dependencies. Two are
listed as no longer maintained, with no known flaws: `chrono` (dates) and `ttf-parser` (fonts,
which only reads the fonts built in and the ones you register).
