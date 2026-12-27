#!/usr/bin/env python3
"""Keeps the HTTP server busy for a long time, to see that it does not grow.

    cargo build --release
    python3 tools/soak.py                          # 10 minutes, 16 clients
    python3 tools/soak.py --minutes 2 --json soak.json
    python3 tools/soak.py --self-test              # only the rules, on made-up samples

Every client sends one request after another, out of a shuffled list that goes over every
fixture (sent as template text), every output format, rows in the JSON body or one per line, and
answers whole or as they render. In between, some requests go wrong on purpose: broken templates
and bodies, wrong tokens, clients that leave half way through their answer or their request.
Some templates are changed a little each time, so that the template cache drops old ones, and
connections come from many addresses, so that the rate limiter's table fills up.

Every few seconds the server is measured: resident memory, open files, threads, and its own
metrics. The run fails when, leaving out the warm-up (the first fifth, and the large reports
that every run starts with):

  memory      the last quarter's median is over the first quarter's by more than --memory-margin
  files, threads   the same, by more than --count-margin; or more of them are left once the
              clients stop than there were before they started
  spool       bytes or files are left on disk once the clients stop
  renders     some are still counted as running once the clients stop
  answers     a panic, a 5xx, an answer cut short, or one that is not what the same request
              was answered with before

Exit status 0 when nothing fails. Linux only (reads /proc).
"""
import argparse
import base64
import collections
import hashlib
import http.client
import json
import pathlib
import random
import re
import statistics
import sys
import threading
import time

from http_check import NDJSON, NOW, ROOT, STREAM, TOKEN, Checks, Server, fixture_request, lines, many_rows

FORMATS = ("pdf", "xlsx", "docx", "pptx", "ods", "odt", "csv", "html")
JSON = "application/json"
WARM_UP = 0.2
# The requests that every run starts with: the largest fixture as PDF and as Excel, each in the
# four ways to ask, again and again.
HEAVY = 48
# What a fixture's folder has for the tools rather than for the template.
NOT_RESOURCES = {"report.jrxml", "data.json", "params.json", "expected.json", "data.sql", "fonts.txt", "fontsets.txt",
                 "java-locale", "APPROXIMATE", "ORACLE-SKIP", "standard-fonts"}


def fixture_requests():
    """For each fixture: its name, the head of a request with its template as text (and the
    files next to it as resources), and its rows."""
    out = []
    for fx in sorted(p for p in (ROOT / "fixtures").iterdir() if (p / "report.jrxml").exists()):
        _, head, rows = fixture_request(fx)
        files = {f.name: base64.b64encode(f.read_bytes()).decode() for f in sorted(fx.iterdir())
                 if f.is_file() and f.name not in NOT_RESOURCES}
        out.append((fx.name, {**head, "template": (fx / "report.jrxml").read_text(), "resources": files}, rows))
    return out


class Load:
    """What the clients send, and what they were answered."""

    def __init__(self, server, seed):
        self.server = server
        self.fixtures = fixture_requests()
        self.large = b"".join(many_rows(20_000)())
        self.stop = threading.Event()
        self.lock = threading.Lock()
        self.kinds = collections.Counter()
        self.statuses = collections.Counter()
        # (fixture, format) -> the first answer: its status and a hash of its body.
        self.first = {}
        self.problems = []
        self.count = 0
        self.seed = seed
        self.work = self.endless(random.Random(seed))

    def endless(self, rng):
        """Every fixture, format and way to ask, shuffled, again and again."""
        every = [(fx, fmt, by_line, streaming) for fx in self.fixtures for fmt in FORMATS
                 for by_line in (False, True) for streaming in (False, True)]
        # What takes the most memory first, from all clients at once: it gets to its peak during
        # the warm-up, not whenever the shuffle brings several large reports together.
        for _ in range(HEAVY // 8):
            yield from (e for e in every if e[0][0] == "09-large" and e[1] in ("pdf", "xlsx"))
        while True:
            rng.shuffle(every)
            yield from every

    def next(self):
        with self.lock:
            self.count += 1
            return next(self.work), self.count

    def problem(self, text):
        with self.lock:
            self.problems.append(text)

    def note(self, kind, status):
        with self.lock:
            self.kinds[kind] += 1
            self.statuses[str(status)] += 1

    def connect(self, rng):
        # Any address of 127.0.0.0/8 is this machine: each connection is another client.
        source = f"127.{rng.randrange(256)}.{rng.randrange(256)}.{rng.randrange(1, 255)}"
        return http.client.HTTPConnection("127.0.0.1", self.server.port, timeout=900, source_address=(source, 0))

    def client(self, number):
        rng = random.Random(self.seed * 1000 + number)
        conn, used = self.connect(rng), 0
        while not self.stop.is_set():
            # A connection answers some requests, not all of them.
            if used > 0 and rng.random() < 0.05:
                conn.close()
                conn, used = self.connect(rng), 0
            dice = rng.random()
            try:
                if dice < 0.02:
                    self.leaves(rng)
                elif dice < 0.07:
                    used += self.goes_wrong(rng, conn)
                else:
                    used += self.renders(rng, conn)
            except (OSError, http.client.HTTPException) as e:
                self.problem(f"a request got no answer: {type(e).__name__}: {e}")
                conn.close()
                conn, used = self.connect(rng), 0
        conn.close()

    def ask(self, conn, path, body, headers, token=TOKEN):
        conn.request("POST", path, body=body, headers={"Authorization": f"Bearer {token}", **headers})
        r = conn.getresponse()
        return r.status, r.read()

    def renders(self, rng, conn):
        ((name, head, rows), fmt, by_line, streaming), n = self.next()
        head = {**head, "format": fmt}
        if rng.random() < 0.2:
            # Another template for the cache, the same report.
            head["template"] += f"<!-- {n} -->"
        body = lines(head, rows) if by_line else json.dumps({**head, "data": rows}).encode()
        status, got = self.ask(conn, "/render", body, {"Content-Type": NDJSON if by_line else JSON, **(STREAM if streaming else {})})
        self.note(fmt, status)
        what = f"{name} {fmt} ({'lines' if by_line else 'json'}{', as it renders' if streaming else ''})"
        if status >= 500:
            self.problem(f"{what}: HTTP {status} {got[:200].decode(errors='replace')}")
            return 1
        answer = (status, hashlib.sha256(got).hexdigest() if status == 200 else "")
        with self.lock:
            before = self.first.setdefault((name, fmt), answer)
        if answer != before:
            self.problem(f"{what}: HTTP {status}, not the answer it had before (HTTP {before[0]})")
        return 1

    def goes_wrong(self, rng, conn):
        """A request with a mistake: refused, with the status its mistake has."""
        name, head, rows = rng.choice(self.fixtures)
        template = head["template"]
        cut = {**head, "template": template[: rng.randrange(1, len(template) - 20)]}
        kind, want, path, body, headers, token = rng.choice([
            ("a template cut short", 422, "/render", json.dumps({**cut, "data": rows}).encode(), {}, TOKEN),
            ("a template cut short, rows by line", 422, "/render", lines(cut, rows), {"Content-Type": NDJSON, **STREAM}, TOKEN),
            ("not JSON", 400, "/render", b'{"template": ', {}, TOKEN),
            ("an unknown format", 400, "/render", json.dumps({**head, "format": "doc", "data": rows}).encode(), {}, TOKEN),
            ("no such template", 404, "/render/none", b"{}", {}, TOKEN),
            ("a wrong token", 401, "/render", b"{}", {}, "wrong"),
            ("a wrong last row", 422, "/render/09-large/report", lines({"now": NOW}, rows[:50]) + b"{not a row\n", {"Content-Type": NDJSON}, TOKEN),
        ])
        status, got = self.ask(conn, path, body, {"Content-Type": JSON, **headers}, token)
        self.note("wrong on purpose", status)
        if status != want:
            self.problem(f"{kind} ({name}): HTTP {status} instead of {want}: {got[:200].decode(errors='replace')}")
        return 1

    def leaves(self, rng):
        """A client that closes its connection early: with its answer half read, or with its
        request half sent."""
        half_sent = rng.random() < 0.5
        body = self.large
        conn = self.connect(rng)
        try:
            conn.connect()
            conn.sock.sendall((f"POST /render/09-large/report HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {TOKEN}\r\n"
                               f"Content-Type: {NDJSON}\r\nPrefer: respond-streaming\r\nContent-Length: {len(body)}\r\n\r\n").encode())
            conn.sock.sendall(body[: rng.randrange(len(body))] if half_sent else body)
            got = 0
            while not half_sent and got < 100_000:
                piece = conn.sock.recv(1 << 14)
                if not piece:
                    self.problem("a stream ended before the client left")
                    break
                got += len(piece)
        finally:
            conn.close()
        self.note("leaves half way", "none")


def measure(server, load, started):
    """One sample. `None` when the server is gone."""
    proc = pathlib.Path(f"/proc/{server.proc.pid}")
    if server.proc.poll() is not None:
        return None
    # Counted before asking for the metrics, which opens a connection.
    files = len(list((proc / "fd").iterdir()))
    threads = int(re.search(r"^Threads:\s+(\d+)", (proc / "status").read_text(), re.M)[1])
    m = server.metrics()
    return {
        "seconds": round(time.time() - started, 1),
        "memory_mib": round(server.memory()[0], 2),
        "files": files,
        "threads": threads,
        "spool_disk_bytes": int(m["ferroreport_spool_disk_bytes"]),
        "renders_in_flight": int(m["ferroreport_renders_in_flight"]),
        "panics": int(m["ferroreport_panics_total"]),
        "requests": load.count if load else 0,
    }


def judge(checks, before, samples, after, memory_margin, count_margin):
    """What the samples say. `before` and `after` are samples with no client at work."""
    warm = [s for s in samples if s["seconds"] >= WARM_UP * samples[-1]["seconds"] and s["requests"] >= 2 * HEAVY] if samples else []
    quarter = len(warm) // 4
    if quarter < 3:
        checks.add("long enough to tell", False, f"{len(warm)} samples after the warm-up: a longer run, or a shorter --every, is needed")
        return
    for key, name, unit, margin in (("memory_mib", "memory", " MiB", memory_margin), ("files", "open files", "", count_margin),
                                    ("threads", "threads", "", count_margin)):
        first = statistics.median(s[key] for s in warm[:quarter])
        last = statistics.median(s[key] for s in warm[-quarter:])
        checks.add(f"{name} stays flat", last - first <= margin,
                   f"{first:g}{unit} in the first quarter, {last:g}{unit} in the last (at most {margin:g}{unit} more), "
                   f"peak {max(s[key] for s in samples):g}{unit}")
    for key, name in (("files", "open files"), ("threads", "threads")):
        checks.add(f"{name} are given back", after[key] <= before[key] + 2, f"{before[key]} before the clients, {after[key]} after them")
    checks.add("nothing left on disk", after["spool_disk_bytes"] == 0 and after.get("spool_files", 0) == 0,
               f"{after['spool_disk_bytes']} bytes, {after.get('spool_files', 0)} files (at most {max(s['spool_disk_bytes'] for s in samples) / 2**20:.1f} MiB while it ran)")
    checks.add("no render left running", after["renders_in_flight"] == 0, f"{after['renders_in_flight']} in flight")
    checks.add("no panics", after["panics"] == 0, f"{after['panics']}")


def idle(server, load, started, like=None, seconds=60):
    """A sample once the server has nothing to do. The threads that wait for connections end by
    themselves 5 seconds after their last one, so with `like`, whose counts are waited for, the
    server is asked less often than that."""
    end = time.time() + seconds
    while True:
        s = measure(server, load, started)
        if s is None:
            return None
        s["spool_files"] = server.spool_files()
        back = like is None or (s["threads"] <= like["threads"] and s["files"] <= like["files"])
        if (back and s["renders_in_flight"] == 0 and s["spool_disk_bytes"] == 0) or time.time() > end:
            return s
        time.sleep(7 if like else 0.5)


def self_test():
    """The rules of `judge` on made-up samples: a flat server passes, a leak of each kind fails."""
    def run(change=lambda s, i: None, end=lambda s: None):
        rng = random.Random(1)
        samples = []
        for i in range(100):
            # Memory climbs while the caches fill, then moves up and down.
            s = {"seconds": i * 2.0, "memory_mib": 60 + min(i, 15) * 4 + rng.uniform(-3, 3), "files": 40 + rng.randrange(20),
                 "threads": 24 + rng.randrange(6), "spool_disk_bytes": rng.randrange(10**6), "renders_in_flight": 2, "panics": 0,
                 "requests": i * 100}
            change(s, i)
            samples.append(s)
        before = {"files": 10, "threads": 8}
        after = {"files": 10, "threads": 8, "spool_disk_bytes": 0, "renders_in_flight": 0, "panics": samples[-1]["panics"]}
        end(after)
        checks = Checks()
        checks.add = lambda name, ok, detail: checks.rows.append((name, ok))
        judge(checks, before, samples, after, 32, 10)
        return sorted(name for name, ok in checks.rows if not ok)

    def grows(key, by):
        return lambda s, i: s.update({key: s[key] + by * i})

    cases = [
        ("a flat server", run(), []),
        ("0.7 MiB more in each sample", run(grows("memory_mib", 0.7)), ["memory stays flat"]),
        ("an open file more every other sample", run(grows("files", 0.5), lambda s: s.update(files=60)), ["open files are given back", "open files stays flat"]),
        ("a thread more every other sample", run(grows("threads", 0.5), lambda s: s.update(threads=58)), ["threads are given back", "threads stays flat"]),
        ("three open files left", run(end=lambda s: s.update(files=13)), ["open files are given back"]),
        ("bytes left on disk", run(end=lambda s: s.update(spool_disk_bytes=1)), ["nothing left on disk"]),
        ("a render that never ended", run(end=lambda s: s.update(renders_in_flight=1)), ["no render left running"]),
        ("a panic", run(lambda s, i: s.update(panics=int(i > 50))), ["no panics"]),
    ]
    checks = Checks()
    for name, got, want in cases:
        checks.add(name, got == want, "fails " + ", ".join(got) if got else "passes")
    return checks


def finish(checks):
    print(f"\n{len(checks.rows) - checks.failed} of {len(checks.rows)} checks passed")
    sys.exit(1 if checks.failed else 0)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--bin", default=str(ROOT / "target" / "release" / "ferroreport"))
    ap.add_argument("--minutes", type=float, default=10)
    ap.add_argument("--clients", type=int, default=16)
    ap.add_argument("--every", type=float, default=2, help="seconds between samples (default: 2)")
    ap.add_argument("--memory-margin", type=float, default=32, metavar="MIB", help="how much more memory is not a leak (default: 32)")
    ap.add_argument("--count-margin", type=float, default=10, metavar="N", help="how many more open files or threads are not a leak (default: 10)")
    ap.add_argument("--seed", type=int, default=1, help="another order of the requests")
    ap.add_argument("--json", help="write the samples and the checks to this file")
    ap.add_argument("--self-test", action="store_true", help="check the rules on made-up samples, without a server")
    args = ap.parse_args()
    if args.self_test:
        finish(self_test())
    # Every document goes through a file, so that files are opened and closed all the time.
    server = Server(pathlib.Path(args.bin).resolve(), "--spool-memory", "0", "--rate-limit", "1000000000")
    checks, samples = Checks(), []
    try:
        load = Load(server, args.seed)
        started = time.time()
        before = idle(server, load, started)
        threads = [threading.Thread(target=load.client, args=(i,), daemon=True) for i in range(args.clients)]
        for t in threads:
            t.start()
        told = started
        while time.time() - started < args.minutes * 60:
            time.sleep(args.every)
            s = measure(server, load, started)
            if s is None:
                break
            samples.append(s)
            if time.time() - told >= 30:
                told = time.time()
                print(f"      {s['seconds']:5.0f} s  {s['requests']:7,} requests  {s['memory_mib']:6.1f} MiB  {s['files']:3} files  {s['threads']:3} threads", flush=True)
        load.stop.set()
        for t in threads:
            t.join(120)
        after = idle(server, load, started, like=before)
        checks.add("the server is still there", after is not None, "yes" if after else f"it ended with status {server.proc.poll()}")
        if after:
            judge(checks, before, samples, after, args.memory_margin, args.count_margin)
        good = sum(1 for status, _ in load.first.values() if status == 200)
        checks.add("answers", not load.problems and good > 0,
                   f"{load.count:,} renders of {len(load.first)} documents ({good} rendered, the others refused every time)"
                   if not load.problems else f"{len(load.problems)} wrong: " + "; ".join(load.problems[:5]))
        if args.json:
            pathlib.Path(args.json).write_text(json.dumps({
                "minutes": args.minutes, "clients": args.clients, "seed": args.seed, "before": before, "after": after,
                "requests": dict(load.kinds), "statuses": dict(load.statuses), "problems": load.problems[:100],
                "refused": sorted(f"{name} {fmt}" for (name, fmt), (status, _) in load.first.items() if status != 200),
                "samples": samples, "checks": checks.rows}, indent=1) + "\n")
    finally:
        server.stop()
        said = server.proc.stderr.read().decode(errors="replace").splitlines()[1:]
        if said:
            print("the server said:\n  " + "\n  ".join(said[-20:]))
    finish(checks)


if __name__ == "__main__":
    main()
