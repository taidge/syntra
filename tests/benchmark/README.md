# Repeatable capacity and integration acceptance

These tools record measured workload parameters and failures. They do not imply
a hardware-independent latency SLO or Amazon S3 production acceptance.

## Windows loopback failures

On Windows with PowerShell 7.2 or later, start the browser regression in
one terminal and wrap the workspace command in a second terminal. Use a
fresh output directory and trace name each time.

```powershell
$target = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).target_directory
$captureDir = Join-Path $target ("parallel-" + [guid]::NewGuid())
New-Item -ItemType Directory $captureDir | Out-Null
./scripts/watch-loopback.ps1 -TracePath "$captureDir/tcp.jsonl" -Run {
    python -B tests/office/run_rust_tests.py "$captureDir/office"
}
```

Run `python -B scripts/inspect-loopback.py "$captureDir/tcp.jsonl"` after exit.
Check `exit_code` independently of bind errors. A terminating PowerShell
error records code 1. The sampler waits for its final probe before closing
the trace. Use a separate path for the foreground report. An eight-case
Writer run wrote both files and passed 18 bind probes. A failing control
preserved the foreground exception and recorded its nonzero status.
The report points to one-based JSONL line numbers. The `concurrent.api`
and `concurrent.upload` lists identify samples showing the respective
test process alongside `syntra-server`. For timed requests it
selects the preceding sample, all samples intersecting the request and the
next sample. It compares the TCP query and bind probe intervals separately.
The last reported millisecond is included because Rust truncates timestamps.
A matching PID created after the recorded request start is excluded.
A process seen only before a request cannot establish identity at failure.
An untimed error stays uncorrelated. An empty overlap is a sampling gap.

Keep the JSONL, Rust log and original Playwright report together. The
wrapper preserves the native exit code and refuses to overwrite a trace.
It records suite names, failed test names and request errors by phase and
OS code. The `utc` field on a transport event records when the log arrived.
For test server registration, login and health check failures, use `requestStart` and
`requestFailed` instead. These UTC timestamps bracket the request inside
the Rust test process before libtest flushes captured output. Match
`processId` to the sample's instance and check its creation time to avoid
PID reuse. Keep surrounding samples when the failure lies between probes.
A sample spans the process
and TCP queries from `utc` to `tableEnd`, followed by one disposable
127.0.0.1 bind to port zero through `probeEnd`. Use these timestamps
when aligning parallel events. A sample started before exit can finish
after the exit record. The configured interval is the pause between queries.

`pool` excludes the union of system reservations in the dynamic IPv4 range.
`observed` counts distinct local ports there, including wildcard IPv6
listeners that may reserve IPv4 ports. `unobserved` is the difference.
It does not measure bind capacity. The probe tests only one allocation.
Per-process counts cover the workspace server, API and upload test binaries
identified by path, PID and launch time. System counters include other
processes. Free memory is in KiB.

A later workspace run failed in `api_tests::test_health_check` before the
client connected. The local bind returned 10055. That run had no
concurrent trace or request interval. After adding health check timing,
the repeat with Firefox recorded 131 successful bind probes and at most
888 observed ports. Eleven samples included both the API tests and the
browser server. None included both upload tests and the browser server.
All 149 API tests passed. This repeat cannot establish the cause of the
earlier bind failure.

All the Windows runs below passed the eight upload tests. The table
counts samples showing both an upload test process and a browser server.
Every bind probe succeeded. The dynamic pool had 15,224 ports.

|Browser cases|Concurrent Rust workload|Samples with both processes|Bind probes|Peak observed ports|
|---|---|---:|---:|---:|
|141|Workspace, first run|3|196|820|
|141|Workspace, second run|2|61|1,214|
|147|Workspace|2|161|787|
|149|Upload only|2|4|989|
|149|Workspace|0|141|998|
|151|Upload only, first run|3|5|611|
|151|Upload only, second run|2|4|817|
|183|Workspace, first run|2|258|888|
|183|Workspace, second run|2|73|757|

The two 183-case runs completed the upload tests in 4.35 and 4.10 seconds.
The concurrent samples showed 820 and 831 observed ports in the first run,
743 and 731 in the second. The second run recorded 48 and 21 sockets in
the same upload process. Neither trace contained a transport error.
Two further runs recorded 166 and 157 probes, including three and one
samples with both processes. The eight upload tests passed in all four
runs. During the PDF save investigation, two workspace runs recorded
312 and 255 probes, with peaks of 814 and 938 observed ports. Only
the second captured the upload process alongside a browser server
(two samples with 33 and 21 sockets in the upload process). All eight upload tests passed in
3.99 seconds in that run. Neither run showed a bind or transport error.
During the 52-case Writer run, 149 samples recorded a peak of 866 observed
ports. Two samples included both the upload regression and the browser
server. All bind probes succeeded and the workspace produced no transport
errors. Two further Windows traces taken during workspace tests and the
60- and 62-case Writer runs recorded 195 and 248 successful bind probes.
Peaks were 1,024 and 1,097 observed ports, with two concurrent upload
samples in each run. Neither trace recorded a transport error. The first
browser run had six unrelated HTML row-count assertions and the second
workspace run had a table property assertion. The original 10055 still
lacks a matching failure window.

Two more workspace runs overlapped the HTTP print deadline control and
a 29-case release browser run, respectively. The first trace recorded 205
successful bind probes, 3 samples with both processes, and a peak of 707
observed ports. The second recorded 103, 2, and 906. Both runs passed all
eight upload tests (3.80 and 3.99 seconds) with no transport error.

A further workspace run overlapped 40 Writer table tests followed by 24
Firefox startup and filter tests. The 83 successful bind probes included
two simultaneous observations of the upload test and the Firefox test
server, with 32 and 14 sockets in the upload process. The trace peaked
at 1,148 observed ports and contained no transport errors. Both samples
were taken during the batch print of the Writer downloads.

During another run all eight upload tests and 24 Writer saves passed.
Three of 52 successful probes saw both processes, with a peak of 918
observed ports across the trace. Server saves took 1,034–1,266 ms and
the browser observed completion in 1,577–2,228 ms. No transport failure
was logged.

A registration request sent to a bound loopback socket without a listener
produced 10061. The wrapper preserved the failing Cargo status, the PID and
the 2,048 ms request window. The log arrived 78 ms later. Synthetic errors
also distinguished bind 10055, connection refusal 10061, timeout and
unclassified failures without logging request URLs or credentials.

## SQLite lock classification

Run the lock, registration and invitation tests from the workspace root.

```powershell
cargo test --locked -p syntra-server --lib database::diagnostics::tests
cargo test --locked -p syntra-server --test database_backpressure_http --test invitation_consume_regressions
```

The driver must retain the extended SQLite result after rollback. The tests
create a competing writer, a stale WAL snapshot and a shared-cache table lock.
All three produce HTTP 503 policy from the low byte of the native result.
A trigger abort with the same text as a busy writer must produce HTTP 500.
The HTTP test checks both blocked upload and document save, then retries
the upload after releasing the lock and dropping the trigger. Expect 201.

Simultaneous signups with duplicate usernames originally returned two 201
responses. Both duplicate usernames and duplicate emails must now produce
one 201, one 409 and one session. An aborted session insert must leave no
account. A rejected invitation must remain usable with another username.
The admin import must report each conflicting row and preserve valid rows.

## Writer registration and save timing

Build the release assets once with `./scripts/test-e2e.ps1 -Release -Grep 'Writer anchors wrap both sides'`.
Run the workspace suite under [loopback sampling](#windows-loopback-failures) and start the following command during linking.

```powershell
$target = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).target_directory
$report = Join-Path $target ("writer-" + [guid]::NewGuid() + ".json")
$cases = 'Writer body page counts distinguish continuous|Writer columns|Writer body page counts follow field positions|Writer body page counts bind footnote|Writer anchors|Writer body page counts follow parity|Writer body page counts bind running'
./scripts/test-e2e.ps1 -Release -SkipBuild -Workers 2 -DatabaseTrace -Grep $cases -ReportCopy $report
if ($LASTEXITCODE) { throw "Keep the first failure and its browser trace" }
$instance = (Get-Content $report -Raw | ConvertFrom-Json).config.metadata.instance
python -B scripts/inspect-writer-save.py $report "$target/$instance/server.stdout.log"
```

The report links each registration, unequal-column save and version poll to
one HTTP completion by request ID. The two client times start immediately
before editing. `save_ms` ends when Playwright observes the browser response.
`observed_ms` ends when the test driver reads the advanced version through
the API. This second measurement includes polling intervals. A save can
already be durable before either observation. Neither timestamp measures
when the editor paints the change.

Server counters are in microseconds. Compare writer admission, connection
checkout, time in SQL, the final transaction and its initial lock wait.
The transaction includes the begin wait and overlaps SQL execution.
Summing those counters would double-count time. The checker rejects retries,
missing or reused receipts, wrong transaction stages, unfinished writes and
stale versions. Run `python -B scripts/test_writer_save.py` to exercise the
evidence checks.

On Windows, all 52 cases passed with two workers and the original five-second
poll timeout. Firefox 162.0.1 and Chromium 161.0.8219.4 each ran 26 cases.
The workspace suite ran concurrently, but its linking phase finished before
the browser tests started. The current selection includes the new picture
wrapping case, so it differs from the original failure run.

| Request | Count | Server | Writer queue | Checkout | SQL | Begin | Transaction |
|---|---:|---:|---:|---:|---:|---:|---:|
| Registration | 52 | 36198 | 12 | 119 | 932 | 212 | 741 |
| Unequal-column save | 8 | 13947 | 2 | 128 | 12110 | 14 | 11515 |
| Version poll | 40 | 1401 | 0 | 89 | 526 | — | — |

Values are independent maxima in microseconds. The eight saves reached the
browser listener 1,040 to 1,091 ms after editing began. The driver read a new
version after 1,929 to 2,002 ms. An earlier run failed 12 cases across the
two browsers with the same undefined variable in column layout. Its report
and traces were kept separate from these timings.

A later 92-case Writer run during workspace tests passed on both browsers.
The stored first run and server log matched all 92 registrations. Eight
unequal-column edits completed saves in 1,046 to 1,104 ms and observed the
new version in 1,939 to 2,016 ms. The original sampler shadowed the report
path, so the copy failed after the tests. Its incomplete TCP trace is
excluded from concurrency counts. The eight-case retest with separate
paths did not overlap a workspace link. A further run paired eight Writer
tests with eight upload tests. Three of five samples saw the upload test
and server together. All probes succeeded, with a peak of 490 ports.
Both test suites passed and all eight save traces matched the server log.

In a subsequent two-worker release run, Firefox and Chromium each passed
46 Writer tests during a workspace test run and a release build. The
checker matched 92 registrations, eight saves and 40 version requests to
server log entries. Server times peaked at 53,008, 5,305 and 1,857 µs
respectively. The longest writer queue delay was 9 µs. The workspace
sampler recorded 236 samples with a peak of 868 ports, 14 API overlaps,
two upload overlaps and no failed bind probe. The TCP trace ended before
the browser run finished. No sampled linker was matched to any of the
140 completions, so this run does not establish contention during linking.

### Writer saves during Windows linking

Pass `--loopback <path-to-tcp.jsonl>` to the command above using the
recording from the same run. The sampler records only linkers descended
from its own foreground process. It groups each PID with its creation time
to separate reused IDs. A PID in `linkers_at_completion` was created before
the server logged completion and was still alive at a subsequent sample.
A short-lived linker can escape sampling. This establishes overlap only,
without measuring CPU use or proving that a particular I/O was blocked.

In a second run the sampler saw 53 distinct linkers, up to 23 at once.
The two-worker release suite passed 52 cases. Six of 52 registrations,
four of eight saves and 19 of 39 polls completed during observed linker
lifetimes. The slowest registration took 168.299 ms at the server and the
slowest save took 765.265 ms, including 760.234 ms in SQL. The longest
writer queue wait across the eight saves was 6 µs. All eight new versions
were observed within 2,299 ms. In 128 TCP samples there were no failed
bind probes, including two samples concurrent with the upload tests.

A separate two-worker run started before rebuilding the browser assets
and was still active during that link phase. Keep its four Chromium
failures separate from the release measurements. At least 21 linkers were
alive at each of the following server log timestamps. The lowest sampled
free physical memory was 18,600 KiB.

| Case | Evidence | Interpretation |
|---|---|---|
| flow-tracks | PUT `eb49c136-c81d-41e2-b28c-ea27be35013f`, 503 | 3,011,916 µs in checkout, including any writer queue time, at blob reservation |
| flow-gaps | PUT began at 01:03:23.646 UTC, no response in the browser trace | The same instance recorded a 17,048,320 µs save ending at 01:03:40.696 UTC. Reservation took 5,509,201 µs and local file creation took 11,138,379 µs. The timestamps match but the missing browser request ID prevents a definitive join. |
| column anchors | PUT `e9718f81-320a-4c23-8b9e-ed4629a89568`, 503 | 3,007,191 µs in checkout at blob finalization |
| two-sided wrapping | POST `9daa8cff-9b1e-4316-80d7-ee102f510bd6`, 503 | Database operation timeout during blob reservation before layout checks |

These traces predate the split between `writer_queue_timeout` and
`checkout_timeout`. Both consume the same bounded deadline and return
503. Future pressure logs expose the cumulative writer wait and the
reservation, finalization and metadata commit waits separately. A
`sqlite_lock_contention` result requires a native SQLite lock code.

In a two-worker Writer note run concurrent with a Rust workspace build,
Firefox received one 503 during a save. The server recorded 3,009,584 µs
in the writer queue at blob reservation, out of 3,011,667 µs total. All
11 issued statements completed. The monitor also sampled a document
metadata commit at 1,194,380 µs, but that sample preceded the queue
timeout and did not record the completion time. The same release build
passed all 20 cases in a separate run after the workspace build ended.

To compare intervals within the same pool, match `connection_sequence`
and `transaction_sequence` across `in_flight` and `finished_slow` or
`failed`. Subtract `report_delay_us` from each log timestamp to estimate
the observation or completion time. Subtract `transaction_phase_elapsed_us`
again for the phase start. The bounded pending slot prioritizes failures,
so a missing completion gives no upper bound. These intervals alone do
not identify a lock holder or distinguish file I/O from scheduler delay.

### Matching SQLite writes to HTTP requests

With `-DatabaseTrace`, each request records up to 32 intervals. The server
emits them when the handler returns. No SQLite callback logs while holding
the writer lock. Each interval carries the server-generated request ID, its
offset from the request start and its duration. The request start in Unix
microseconds is an estimate for cross-process comparison. Use monotonic
offsets within a request. A Windows worker thread ID belongs to the
transaction or file creation interval only. A queued future can move
between executor threads and has no worker ID.

The Writer checker matches each save to its local creates, reservation,
finalization and metadata queues and final transaction. For a failed
browser run, pass the server log alone to retain failed requests. Use
one service instance per log. The checker rejects missing, duplicated,
truncated and inconsistent intervals. It matches monitor records by
request ID, connection sequence and transaction sequence. A worker can
finish after the HTTP deadline. Its unmatched observations stay under
`unmatched_monitor` and are excluded from completed HTTP transactions.

Run this isolated release control from the workspace root with the built
server. It takes an external SQLite write lock, waits for the monitor to
observe the first reservation, then issues a second save. The second
writer has a 1.6 s checkout budget and SQLite has an 11 s busy timeout.
The failed save must time out before file creation. After releasing the
lock, the first save and a retry of the second must both succeed.

```powershell
$target = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).target_directory
$report = Join-Path $target ("write-queue-" + [guid]::NewGuid() + ".json")
python -B scripts/benchmark-http.py --binary "$target/release/syntra-server.exe" --output $report --check-write-queue
if ($LASTEXITCODE) { throw "Inspect $report" }
$instance = (Get-Content $report -Raw | ConvertFrom-Json).instance
python -B scripts/inspect-writer-save.py "$instance/stdout.log"
```

On Windows, connection 2, transaction 3 was observed waiting for BEGIN
at 1,371,911 µs and finished at 3,136,838 µs, including 74 µs in COMMIT.
The second request waited 1,611,355 µs inside that reservation and returned
503 with `writer_queue_timeout`. Its retry succeeded. In a separate run
with a 2.35 s operation timeout, the first request also returned 503.
The same worker completed its reservation at 3,128,521 µs. Both monitor
samples remained separate from its earlier, completed read transaction.

On the same release binary, 46 Chromium and 46 Firefox Writer tests passed.
The checker matched 92 registrations, 40 polls and eight saves. Those saves
contained 24 writer waits, eight file creates and eight metadata commits.
Their independent maxima were 1, 108 and 227 µs respectively. Server time
for a save peaked at 4,545 µs. Only the isolated control reproduced a queue
timeout. It does not establish what caused the earlier stalls during linking.

## SQLite cold checkout

Build the server library test once from the workspace root. Run the binary
directly so the Cargo build lock cannot serialize the test behind another build.

```powershell
$artifacts = cargo test --locked -p syntra-server --lib --no-run --message-format=json
if ($LASTEXITCODE) { throw 'Test build failed' }
$binary = $artifacts | ForEach-Object { $_ | ConvertFrom-Json } |
    Where-Object { $_.executable -and $_.target.name -eq 'syntra_server' } |
    Select-Object -ExpandProperty executable
./scripts/benchmark-sqlite-checkout.ps1 -TestBinary $binary
```

Run the last line once at idle and again while compiling. Keep the two
`sqlite-*.json` reports with identical binary hashes. The script samples rustc
and Clippy CPU counters before and after the 40 unlocked checkouts. A counter
increase on the same process confirms overlap. An idle label means neither
sample saw a compiler. Other workloads and short builds can escape those
observations. Reject ambiguous runs.

Each sample starts with a fresh file and single-slot pool. The test alternates
3 s and 15 s deadlines for 20 pairs. Compare p95 and maximum elapsed times,
worker queue delay, SQLite open, WAL setup and pool acquisition separately.
Inspect the last and longest stages and the number of active setup workers
on timeout. The final control holds an exclusive lock in rollback journal
mode. It must time out in WAL setup, with one active worker and no leaked
lease after unlocking. Exclude that control from latency statistics.

On Windows during compilation, the 3 s group had a p95 of 5.584 ms
and a maximum of 6.665 ms. The 15 s group had a p95 of 4.864 ms and
a maximum of 4.979 ms. WAL setup took the longest in all 40 samples.
The locked control spent 3,002,516 of 3,003,681 microseconds in WAL setup,
with one active setup worker at timeout. This run did not reproduce the
intermittent timeout on an unlocked file.

During the numbering regression, the same server test binary
`0BE69556DDC93F7A0BEBC790ACD93A1FFDAA3A257F8B9DA4CD43D9043F393CA8`
passed both runs and the forced exclusive-lock controls. With compiler
activity, p95 / maximum for the 3 s and 15 s groups were 6.331 / 6.988
and 5.897 / 5.943 ms. With no compiler observed they were 6.374 / 8.393
and 8.668 / 36.577 ms. A run with changing compiler activity was excluded.

Paired Windows runs with and without compiler activity used test binary
`24FB47EFCA2EA2777EF846B8C8DB73E9A4B5BB562CEE620A48BB60841DE7AC67`.
The next table shows p95 / maximum elapsed time in milliseconds. Each
deadline group contains 20 distinct unlocked databases. The two deadline
groups alternate, so the difference does not measure a causal effect of
the deadline.

| Compiler activity | Deadline | Checkout | Pool acquisition | Worker queue | Open | WAL setup |
|---|---|---|---|---|---|---|
| Idle | 3 s | 4.335 / 5.047 | 0.058 / 0.748 | 0.117 / 0.224 | 0.262 / 0.607 | 3.811 / 3.951 |
| Building | 3 s | 984.931 / 1388.615 | 0.154 / 0.620 | 0.176 / 0.232 | 0.453 / 0.990 | 984.202 / 1387.781 |
| Idle | 15 s | 3.886 / 4.577 | 0.097 / 0.101 | 0.060 / 0.071 | 0.225 / 0.259 | 3.523 / 4.208 |
| Building | 15 s | 4872.782 / 9027.816 | 0.138 / 0.168 | 0.183 / 3.119 | 0.516 / 1.227 | 4872.048 / 9023.133 |

Both compiler snapshots were empty in the idle run. In the build run,
four processes accumulated CPU time across both snapshots. Each of the
80 unlocked checkouts completed with one setup worker. WAL setup was
the longest stage in every sample. Only the two exclusive-lock controls
timed out, after 3010.842 ms at idle and 3003.534 ms during compilation.
These timings cannot distinguish storage waits from thread scheduling
delay. The two runs began at 17:04:34 and 15:32:03 UTC on 2026-12-26,
respectively.

During a Windows workspace run alongside a release build, all four
`gc_backlog_regressions` cases exhausted the startup budget. WAL setup
took 14,923–14,960 ms of 15,005–15,014 ms total. The isolated suite then
passed in 4.40 s and the next workspace run passed. No worker trace was
captured for these four failures, so the stage alone cannot establish
the cause.

### Windows SQLite worker tracing

Run `./scripts/benchmark-sqlite-checkout.ps1 -TestBinary $binary -TraceThreads -IntervalMs 25`
while the workload is active. The test-only setup counter records the native
thread ID. The observer reads only this child process, including thread
creation time, scheduler state, pending I/O flag and cycle counter. Two process-wide I/O readings bracket each thread snapshot.
For a snapshot wholly inside a stage, `pending_windows` records the
window and changes in read, write and other operation and byte counters
if the worker had pending I/O. `process_io_delta` spans the first and last
complete counter pairs, including a single complete pair. A missing
endpoint leaves that observation out of the I/O calculation. A pending
flag without a complete pair still contributes to the pending count. Rerun
`python -B scripts/inspect-sqlite-checkout.py <raw-report.json>` to rebuild the
`.threads.json` summary. Retain both files even on a natural timeout.

The clock readings bracket the monotonic stage timeline. The inspector
keeps only complete observations inside the overlap of all possible stage
windows. It rejects PID mismatch, observed thread ID reuse, backwards time
and a missing lock control. Slow queries, gaps between polls and partial
snapshots reduce coverage. A ready thread with an unchanged cycle count
at two observations suggests scheduling delay. A pending I/O flag alone
does not identify a file. Use a file and scheduler trace to establish cause.

On Windows with concurrent compilation, three traced runs of the same
binary used 25, 10 and 10 ms polling intervals. All 120 unlocked checkouts
finished within 20.436 ms. No unlocked worker observation fit entirely
inside a stage. The three deliberate lock controls timed out during WAL
setup and yielded 63, 89 and 88 usable observations. Of these, 234 were
`Wait.ExecutionDelay`, four were `Ready`, one was `Running` and one had
unknown state. None showed pending I/O. A fourth run without tracing
completed all 40 unlocked checkouts within 40.297 ms. The load differed
between runs. These controls do not establish a cause for the original
unlocked timeouts.

A subsequent run overlapped a release build and the Writer pagination
suite. With 10 ms polling, all 40 unlocked checkouts completed. The
3 s and 15 s groups peaked at 5.600 ms and 41.378 ms respectively.
No unlocked stage contained a complete worker observation. The locked
control timed out in WAL setup after 3.002 s. All 96 usable observations
showed `Wait.ExecutionDelay` with no pending I/O.

During the regional numbering tests with compilation running, four
unlocked WAL stages lasting 36.365–39.313 ms each contained one complete
observation. All four workers were in `Wait.Executive` with pending I/O.
That run recorded only one process counter reading per observation, so
the transfer sizes are unknown. After adding paired readings, 120
unlocked checkouts in three runs peaked at 12.713 ms. No unlocked stage
contained a full snapshot. The three lock controls had 93, 97 and 95
complete samples, all in `Wait.ExecutionDelay` with no pending I/O or
counter changes. The replay test also covers a single pending snapshot
with one 4,096-byte write, a missing endpoint and counter regression.
During a subsequent workspace build and Writer regression, another 40
unlocked checkouts peaked at 14.752 ms (3 s deadline) and 14.596 ms
(15 s deadline). No complete unlocked observation fit within a stage.

A further paired run of `D9A3E4083B091C0B746614E4BD9DF74F8EDB17097F7D9C7FC1CE39990F8BFDD8`
used 10 ms polling. With compiler CPU activity the maxima were 7.529 ms
and 8.266 ms. With no compiler observed they were 6.012 ms and 4.465 ms.
All 80 unlocked checkouts passed without a complete in-stage observation.
The exclusive controls had 95 and 94 observations in `Wait.ExecutionDelay`
with no pending I/O. A third run changed compiler state and was excluded.
The browser suite was running during these comparisons.

## Calc sheet switching, saves and filter history

Install the dependencies in `e2e` with `npm ci` and install Playwright Chromium
and Firefox. From the repository root on an idle host, run
`./scripts/benchmark-calc-ui.ps1 -Samples 3`.
Add `-SkipBuild` only when the release server and `syntra-web-release` are current.
For each workload the same build runs first with one worker, then two, each on a fresh server.
Each repetition uses a fresh browser context without retries. Diverting
the collaboration socket keeps the experiment focused on the REST write.

The save workload waits for the sheet addition to receive HTTP 200 and
reach Saved before installing the formula interception. This preparation
is outside the action timers. The only measured PUT must contain the
second sheet's A1 formula `=6*7`. The interceptor retains the first request's
timestamps and counts later PUTs through download completion. A second
request fails the test. The CSV must still contain 42 and name the sheet
captured before the switch.

This separation follows a Windows batch where 24 tests passed but replay
rejected two Firefox rows. The recorded route sends followed their own
response callbacks by 1,552 and 1,574 ms. The previous interceptor could
overwrite the first send on every subsequent PUT. The server logged
seven metadata commits in the serial workload and eight in the parallel
workload. The old logs do not retain the body of every write, so the
specific edits behind those extra commits cannot be reconstructed.
Exclude that batch and keep older measurements separate from the new
workload when comparing latency.

The script prints a `calc-ui-<id>` directory under Cargo's workspace target.
Once the release build is ready, each workload and worker count gets one
attempt even when an earlier browser process failed. Keep the available
reports from an incomplete batch for diagnosis. An exception, nonzero
exit or missing report fails the batch before comparison. A failed build
stops the run immediately. Run `./scripts/test-calc-benchmark.ps1` to check
these failure paths with isolated simulated launches.
Keep all four Playwright reports (`save-workers-1.json`, `save-workers-2.json`,
`filter-workers-1.json`, `filter-workers-2.json`) and `comparison.json` together. The latter records
CPU, OS, browser versions, samples, medians and parallel/serial ratios.

Keep the four matching `*.host.json` exit samples alongside the reports.
The launcher takes two snapshots one second apart after server readiness,
then one more after Playwright exits. No background sampler runs during the
tests. The `hosts` table and CI summary separate the lead-in (`lead`) from
the interval between the second and last snapshots (`run`). Run CPU includes
browser startup, the tests, the server, teardown and unrelated processes.
The counters give logical CPUs, interval, busy percentage from cumulative
CPU deltas, and free MiB at the end of each interval.

For each phase, `compilerMs` sums CPU deltas of rustc and Clippy processes
matched by PID and start time. Any increase before rounding gives
`observed`. With no matched increase, an identity seen only once gives
`unknown`, otherwise the label is `none observed`. Treat either observed
activity or unmatched processes as a reason to investigate before baseline
acceptance. Processes starting and finishing between samples may be missed.
These counters alone cannot establish an idle host.

Replay checks the exit instance against the report and the exit timestamp
against both Playwright completion and the next lead-in. Separate SHA-256
digests in `hostInputs` cover the exit records. The four original Playwright
hashes in `inputs` still identify the first-run reports used for startup checks.

A Windows release run with three repetitions recorded 48.07% and 48.27%
CPU busy before the serial and parallel save tests, then 41.47% and 25.85%
before the filter tests. The serial filter sample saw four compiler processes
at only one endpoint. All seven actions overlapped across the two browsers
in all three parallel rounds. The four reports passed offline replay.
The verifier rejected 55 modified bundles, including a missing sample,
reversed timestamps, a wrong server instance and a decreasing CPU counter.

Each raw report includes the batch ID and SHA-256 digests of the server
executable, bootstrap script, generated JavaScript and WASM. The comparison requires four distinct server instances,
binds the four raw files by digest and checks every filter upload against
the size and SHA-256 of the checked-out `filtered.xlsx`. It checks the OS,
instance and browser version recorded by the filter test against its timing
sample. The startup verifier also compares all four digests, CPU, OS, commit
and workflow run across the startup and timing reports. Both verifiers
check each file listed in `scripts/calc-sources.json` against its recorded SHA-256.
Use the same source revision and line endings when replaying evidence.
After downloading the CI artifact, run
`node scripts/compare-calc-ui.mjs <calc-ui-directory> 3 --verify`.
This read-only check recomputes every median and overlap from the original
samples. It rejects mixed machines, batches, builds, or edited summaries.
CI also checks the source commit and workflow run ID against the current job.
An offline match establishes consistency within the bundle. Check its commit
and run ID against the CI run before using it for independent acceptance.
The launcher runs serial saves, parallel saves, serial filters and parallel
filters in order. Each host sample must start after the preceding run ends.
Replay checks the Playwright project IDs, repeat and retry configuration,
worker identities, successful outcomes and run boundaries. Serial samples
carry no barrier number. Parallel samples must visit each barrier round in
chronological order on each slot, even when both partners agree on the
same incorrect label.

Use the complete monotonic interval from the first action start to the last
action end to check elapsed time against the test duration. For containment
and ordering within one slot, include the full UTC uncertainty envelope.
Only the inner interval counts towards guaranteed cross-browser overlap.

Serial intervals must be disjoint. In a two-worker benchmark each project
gets one worker. Every round needs one Chromium sample and one Firefox
sample. The workers meet before navigation, switching sheets and releasing
the paused PUT in the save workload. In the filter workload they meet
before clearing the filter, undoing and redoing. Each pair must use the same
round number throughout the workload. For each of these six actions the
verifier requires a positive intersection with the same action on the other
browser in every round. Downloads follow the real PUT responses without
an extra wait.

For the short PUT intervals one worker publishes a common deadline 250 ms
ahead in a marker filename. Both workers sleep until 20 ms before the
deadline and use a monotonic clock for the final wait. All synchronization
is outside the action clocks. Save measurements include client overhead
and cannot isolate database time.

The attachments record each action's clock origin and relative start and
end. Replay checks the file, case title, order, bounds and duration.
`overlaps` includes waits between actions in the same sample.
`actionOverlaps` lists actual intersections, including those between
different actions. Both lists record the sample IDs, absolute times,
duration and browser pairing.

The `rounds` table in `comparison.json` and the CI summary reports the
guaranteed intersection for each matching action in each round. Three
rounds produce 21 entries. A download that does not meet its partner
has `sharedMs` equal to zero, even if it coincides with another action.

GitHub Actions reports `concurrent` and `overlapMs` per metric beside the
medians. They count the repetitions with a simultaneous action in the
other worker and the total shared milliseconds. Summing across both
workers would count an intersection twice. Medians include every
repetition. A zero count gives no evidence for performance under contention.

* `loadMs` starts at navigation and ends after the editor reports Saved,
  the formula input is enabled and two animation frames have elapsed.
* `switchMs` starts before the sheet click and ends after the active tab and
  cleared formula input are verified and two animation frames have elapsed.
* `saveMs` runs from releasing the paused PUT through request completion.
* `downloadMs` runs from the CSV export request through download completion.
* `clearMs`, `undoMs` and `redoMs` time the corresponding action in
  `filtered.xlsx` through checking visible row labels, the total, continued
  attachment of the original B3 node and two animation frames. The B2 focus
  click before undo belongs only to the enclosing interval.

The save test also records the response header arrival and server-generated
request ID. For a timing batch the isolated server traces completed requests.
The launcher disables the child `write_trace` target. Emitting each SQLite
interval after measuring handler time but before logging completion would
shift the inferred handler window and delay delivery. Keep `-DatabaseTrace`
and `-PdfSaveTrace` out of timing runs. Both the save test after download
and the scheduler replay reject logs containing write intervals.

A local Windows release run with three samples per browser and worker
count recorded 384 write intervals and 508 completions across four servers
before isolation. With the same binaries and summary logging, all 508
completions remained and there were zero intervals. All 12 PUTs matched
their scheduler windows. The paired actions overlapped in all 21 rounds.
Startup CPU was 9.9–12.5% with zero observed compiler CPU. Median save
times for one and two workers were 6.517 and 7.493 ms in Firefox, 6.648
and 8.457 ms in Chromium. These local samples check the instrumentation
and do not establish a speedup or reproduce the slow requests.

After the download the test reads the matching line from its own instance.
The `calc-save-trace` attachment and the timing row must have the same unique
request ID. Replay rejects incomplete transactions and impossible intervals.
The handler must finish by header arrival, allowing one millisecond for clock
precision. Compare durations within each clock. No absolute clock offset
between the browser worker and server is assumed.

Server trace fields are microseconds. `checkout_wait_us` includes time
queued for a write (`writer_wait_us`). `document_write_us` includes object
reservation and completion in SQL as well as storage I/O. `sql_run_us`
accumulates SQL across the request. The last transaction must be the
document metadata update. Its elapsed time includes the wait for
`BEGIN IMMEDIATE`. These intervals overlap and should never be summed.

For the local release benchmark, one PUT must complete exactly one
local write. The following seven consecutive intervals are measured
in microseconds. Their sum must fit inside `document_write_us`.

|Field|Interval|
|---|---|
|`local_reserve_us`|Acquire the database lease for the blob|
|`local_copy_us`|Copy the write buffer and prepare the blocking task|
|`local_queue_us`|Submit the task and wait for a blocking worker to start|
|`local_prepare_us`|Check the root, each path component and the leaf, then create parent directories|
|`local_write_us`|Create, write and close the file|
|`local_resume_us`|Return the result from the worker to the awaiting task|
|`local_finish_us`|Mark the blob ready in the database|

The server also reports `local_create_us`, `local_write_all_us` and
`local_close_us` separately. Their sum is `local_write_us`. Count it once.
These are wall times. A slow file call can include time off CPU.
The two database intervals include their own queueing. The writer
queue timer follows the task's active stage, including across yields.
`reserve_wait_us` and `finish_wait_us` must each fit inside the matching
lease interval. `commit_wait_us` precedes the document metadata
transaction. These three waits are part of `writer_wait_us` and must
never be added to it. Other operations without a stage contribute only
to the request total. The local worker
owns the lease through the write, even if the request is cancelled.
Failed writes and S3 operations do not contribute to the local counters.

`afterHeadersMs` measures the remaining interval from response headers
to the request-finished event.

These are automation wall times in milliseconds. Frame callbacks approximate
paint readiness. The test also checks the exported sheet ID and CSV result.

Local release batch `calc-ui-7639d32809d941c495bd771dfc719f1d` ran on
2026-12-28 on Windows 11 Pro 10.0.26300, i7-14700KF. Each cell shows the
one-worker and two-worker medians in ms over three repetitions. Sampling
every two seconds found rustc, cl or link processes in 42 of 58 snapshots.
Repeat on an independent idle runner before setting thresholds.

|Browser|Load|Switch|Save|Download|Clear|Undo|Redo|
|---|---|---|---|---|---|---|---|
|Firefox 162.0.1|1603.3 / 1834.9|979.7 / 1016.9|9.5 / 26.6|83.1 / 79.9|484.6 / 506.9|255.4 / 258.3|237.2 / 265.1|
|Chromium 161.0.8219.4|1009.0 / 1232.1|684.1 / 679.3|9.5 / 10.0|184.3 / 209.3|272.3 / 295.0|181.5 / 203.9|177.0 / 209.2|

All 24 samples passed. Replaying the four raw reports gave the following
intersections in ms for the same action across browsers. Two additional
intersections involved different actions. Startup replay matched the
four reports to a separate run with two cold starts, two filter tests
and 20 injected failures. There were no unexpected startup incidents.

|Round|Load|Switch|Save|Download|Clear|Undo|Redo|
|---|---:|---:|---:|---:|---:|---:|---:|
|1|1173.704|678.718|17.066|79.863|301.097|203.498|209.173|
|2|1232.061|679.350|8.986|78.474|291.381|203.944|207.138|
|3|1301.574|724.497|10.021|85.612|294.995|209.806|212.360|

On 2026-12-29 the same host ran release batch
`calc-ui-8e30029d70df48afbd355d9d003ef4c0` after the other browser
suites finished. None of 58 two-second snapshots showed cargo, rustc,
cl, link or lld-link. The four reports passed replay against six first
runs including both cold starts, two separate filter controls and 22
injected failures. All 24 timing samples passed.

|Browser|Load|Switch|Save|Download|Clear|Undo|Redo|
|---|---|---|---|---|---|---|---|
|Firefox 162.0.1|1557.13 / 1654.14|987.99 / 1013.96|8.64 / 19.59|80.09 / 103.72|465.37 / 492.53|250.81 / 269.59|236.38 / 273.15|
|Chromium 161.0.8219.4|1035.24 / 1194.46|691.71 / 681.71|10.30 / 20.13|168.83 / 188.17|262.05 / 277.84|190.38 / 195.71|177.04 / 195.56|

Same-action intersections in ms follow. In round 1 Firefox save also
overlapped Chromium download by 6.532 ms. Both browsers showed increased
save medians under contention. An independent host is still needed.

|Round|Load|Switch|Save|Download|Clear|Undo|Redo|
|---|---:|---:|---:|---:|---:|---:|---:|
|1|1202.388|678.686|13.221|103.369|291.123|206.623|207.549|
|2|1194.463|683.830|18.094|110.331|277.843|192.801|186.433|
|3|1175.794|681.709|19.593|103.721|277.143|195.714|195.555|

#### Calc save request timing

The SQLite pool queues short writes to the blob registry, document
metadata and garbage collection before lending a connection. The
queue shares the checkout deadline and admission bound. Its guard
belongs to the blocking callback until it exits, including after a
caller timeout. Reads, candidate scans, object I/O and general callbacks
can proceed independently. SQLite still arbitrates other writers.

Windows release batch `calc-ui-d456023788a541c79260adc45b3f83ed`
on 2026-12-29 passed all 24 tests. The four raw reports matched the
two startup reports and all 18 damaged timing bundles were rejected.
No compiler, linker or Cargo process was seen in 58 two-second samples.
Each cell gives serial and parallel medians over three runs in ms.

|Browser|Load|Switch|Save|Download|Clear|Undo|Redo|
|---|---|---|---|---|---|---|---|
|Firefox 162.0.1|1524.50 / 1657.74|1005.53 / 1037.15|9.94 / 25.73|90.55 / 96.19|482.28 / 517.02|248.72 / 268.20|228.92 / 260.04|
|Chromium 161.0.8219.4|1169.24 / 1180.68|707.87 / 678.93|6.62 / 22.39|166.56 / 197.64|260.62 / 279.17|192.19 / 193.35|170.36 / 194.11|

|Browser|Handler|Writer queue|Document write|SQL|Metadata transaction|Begin wait|Outside handler before headers|After headers|
|---|---|---|---|---|---|---|---|---|
|Firefox|3.409 / 17.957|0 / 0.734|1.280 / 9.868|1.808 / 2.771|1.241 / 2.153|0.005 / 0.006|6.244 / 6.685|0.290 / 0.865|
|Chromium|2.561 / 4.433|0 / 0.029|0.950 / 1.598|1.340 / 1.985|0.743 / 1.078|0.003 / 0.005|3.542 / 16.932|0.514 / 0.337|

The outside-handler interval subtracts handler elapsed time from the
duration between releasing the paused request and observing headers.
It includes driver and scheduling delays. In the slowest Firefox
request the handler took 29.032 ms, the write took 17.919 ms and SQL
took 6.595 ms. The longest writer queue wait across both browsers was
2.012 ms. The three samples cannot isolate the effect of the queue or
establish a performance improvement. Repeat on an independent idle host.

Same-action overlap in ms follows. Firefox save also overlapped Chromium
download by 5.092 ms in round 2 and 2.256 ms in round 3.

|Round|Load|Switch|Save|Download|Clear|Undo|Redo|
|---|---:|---:|---:|---:|---:|---:|---:|
|1|1214.096|678.930|12.652|84.688|270.867|192.615|176.997|
|2|1127.362|673.276|28.991|96.345|284.903|193.021|194.113|
|3|1180.681|691.324|22.389|96.191|279.167|193.804|194.997|

#### Browser and driver save intervals

Read `scenarios.save.{serial,parallel}[*].delivery` in `comparison.json`.
`wakeMs` measures the delay from releasing the gate to calling
`route.continue()`. Its promise can resolve while the network request is
in flight. Report `continueMs` separately to avoid counting it twice.

`requestMs` is the browser interval from request start to response headers
for the intercepted PUT. The two browsers place the pause differently
relative to the request time origin. Only compare elapsed times. Check
the Playwright interval against the most recent Resource Timing entry
for the same document URL, allowing 2 ms for rounding. Subtract the
handler duration from the server trace matched by request ID to obtain
`outsideHandlerMs`. It still includes browser and HTTP processing.

After download, the page brackets four driver clock readings with its
own monotonic clock. Intersect the four possible clock offsets. Allow
1 ms between rounded page readings and require that the observed network
interval fits between calling continue and the driver seeing the response.
`dispatchMs` bounds the wait before the browser starts sending.
`notificationMs` bounds the wait after it receives the headers. Each pair
contains the lower and upper limits in ms. Their errors are coupled, so
do not add the upper limits or infer an exact one-way latency.

Windows release batch `calc-ui-2d5eac7695e14512b351240b0e24c0af` on
2026-12-29 passed 24 tests. No compiler, linker or Cargo process appeared
in 57 two-second samples. The following are medians over three repetitions
in ms, serial / parallel. The bounds are medians of the respective endpoints.

|Browser|Load|Switch|Save|Download|Clear|Undo|Redo|
|---|---|---|---|---|---|---|---|
|Firefox 162.0.1|1537.04 / 1723.46|999.79 / 1016.50|11.87 / 14.08|92.08 / 86.62|471.08 / 486.87|254.54 / 259.59|253.25 / 269.53|
|Chromium 161.0.8219.4|1086.16 / 1176.68|681.00 / 673.96|10.03 / 16.60|186.69 / 210.90|247.27 / 274.83|188.09 / 198.30|173.27 / 196.18|

|Browser|Dispatch bounds|Request to headers|Handler|Object write|Request minus handler|Notification bounds|
|---|---|---|---|---|---|---|
|Firefox|1.42–4.42 / 2.83–5.72|5.557 / 6.796|4.922 / 6.450|1.664 / 3.273|0.635 / 0.404|1.20–4.20 / 0.68–3.57|
|Chromium|0.56–3.44 / 1.52–4.31|4.120 / 5.464|3.399 / 4.545|1.194 / 1.748|0.721 / 0.919|1.17–3.97 / 2.16–4.96|

In Chromium parallel round 3, dispatch took 5.54–8.34 ms, the request
took 5.133 ms including a 4.253 ms handler and notification took
1.78–4.58 ms. This isolates more delay before sending than after headers
in that round. The bounds overlap in the first two rounds. The previous
16.932 ms median outside the handler before headers did not recur. The
same interval was 7.518 ms in this batch. The median of request duration minus
handler time was 0.919 ms.
The timings cannot attribute the delay to a particular driver or OS thread.

|Overlap by round|Load|Switch|Save|Download|Clear|Undo|Redo|
|---|---:|---:|---:|---:|---:|---:|---:|
|1|1134.33|673.97|16.40|101.90|288.44|205.18|213.94|
|2|1224.28|673.96|12.05|86.62|274.15|185.43|196.18|
|3|1176.68|668.27|11.97|82.00|274.83|198.30|192.29|

An additional local run overlapped LibreOffice checks. All 57 process
samples included LibreOffice. Each of the seven actions overlapped across
browsers in all three rounds. Parallel Firefox document writes took a
median of 1.236 ms. In Chromium the median outside the handler before
headers was 7.174 ms. In round one, notification took 6.256–9.130 ms and
dispatch took 0.781–3.654 ms. The ranges overlapped in rounds two and
three. This run checks the timing records under load. An independent
idle machine is still needed for release measurements.

A later local Windows release run used batch
`calc-ui-90315810e4844723b1b0ae22e3df3d98` on the i7-14700KF.
All 24 first attempts passed. Each entry below gives serial and parallel
medians in milliseconds over three samples per mode.

| Action | Chromium 161.0.8219.4 | Firefox 162.0.1 |
|---|---:|---:|
| Load | 519.83 / 670.84 | 846.16 / 908.84 |
| Switch | 340.61 / 340.95 | 433.92 / 476.99 |
| Save | 6.44 / 7.64 | 6.73 / 12.00 |
| Download | 133.19 / 120.94 | 40.23 / 39.68 |
| Clear filter | 140.95 / 143.46 | 232.91 / 262.51 |
| Undo | 123.56 / 97.40 | 160.96 / 147.45 |
| Redo | 88.54 / 97.38 | 103.24 / 101.72 |

The three save pairs overlapped by 8.669, 7.636 and 6.771 ms.
In the second Firefox pair the 12.002 ms save included 5.409–7.409 ms
before sending, 2.739 ms from request start to headers and 1.247–3.247 ms
for notification. The server recorded 2.509 ms inside the handler with
0.816 ms for object storage. The dispatch and notification ranges
overlap in the first pair. The data cannot identify which thread waited.
The median parallel Chromium interval outside the handler was 0.573 ms.

Seven first-run reports matched the release binary, WASM and JavaScript
digests. The two dedicated startup runs passed 13 Chromium and 15 Firefox
tests, including 24 failure controls. The Firefox cold start and filter
both reported `loader:baseline+ion`. The timing samples used separate
untraced launches. These measurements still need replication on another
machine.

#### Driver polling during a save

The Playwright worker samples the cumulative idle time from
`performance.eventLoopUtilization()` around route continuation, the
continuation acknowledgement and the response callback. Each sample
includes clock readings immediately before and after the call. Use
`driver.pid` with `timeOrigin` and the action times to correlate a worker
with external traces. Parallel partners must have different process IDs.

`pollMs` measures the change in the idle counter up to the response.
`dispatchPollMs` and `notificationPollMs` bound how much polling overlapped
each phase. For each successive pair of readings, the most time the driver
could have polled inside a phase is the smaller of its idle increment and
the possible overlap. The minimum subtracts all time outside the guaranteed
overlap from that increment, stopping at zero. An acknowledgement arriving
after the response cannot contribute to the calculation.

`outsideRequestPollMs` bounds total polling before the request and after
the headers. Its lower bound subtracts the full network interval and the
widths of both endpoint samples. This can be positive even when the two
separate lower bounds are zero. The replay checks both continuous polling
and a late acknowledgement with polling only after headers. Poll time can
include a delayed wakeup. These readings cannot measure CPU work or show
whether a particular OS thread was runnable.

On Windows during the Office suite, batch
`calc-ui-e2a55b538d4d4101bf1bec82b1ce245b` passed all 24 measurements.
The three save pairs overlapped for 8.675, 9.505 and 7.823 ms. Serial and
parallel medians below are in milliseconds.

|Browser|Load|Switch|Save|Download|Clear|Undo|Redo|
|---|---|---|---|---|---|---|---|
|Firefox 162.0.1|1174.25 / 1147.29|681.04 / 715.67|8.97 / 8.68|46.44 / 48.96|270.31 / 310.90|177.38 / 167.24|117.96 / 134.83|
|Chromium 161.0.8219.4|705.07 / 826.89|391.37 / 478.31|7.71 / 9.47|135.16 / 147.17|168.64 / 175.83|117.29 / 107.41|100.82 / 110.03|

|Parallel round|Firefox polling outside request (ms)|Chromium polling outside request (ms)|
|---|---|---|
|1|0.893–3.826|0.995–4.009|
|2|1.377–4.580|0.906–4.437|
|3|1.132–3.863|0.865–3.582|

No individual dispatch or notification phase had a positive lower bound
for polling. The two Firefox startup probes outside this timing batch
recorded both compiler tiers. The six first-run reports had no missing
startup evidence or uncontrolled incidents. This is a same-host result.

After rebuilding the Writer frontend, the same host ran
`calc-ui-9312deaf6f3c45988c06ca3459bfead9` during the Office tests. The
three save pairs overlapped for 9.255, 10.512 and 8.760 ms. Serial and
parallel median saves took 7.16 / 13.78 ms on Firefox and 6.76 / 9.26 ms
on Chromium. The first two parallel Firefox samples had the largest
save times and no increase in driver idle time across all three readings.

|Round|Save (ms)|Before request (ms)|Request (ms)|Server (ms)|Object write (ms)|After headers (ms)|
|---|---|---|---|---|---|---|
|1|13.778|5.220–7.780|3.771|3.358|1.073|1.905–4.465|
|2|14.071|4.862–7.664|4.713|4.245|1.484|1.345–4.147|

In both rounds the minimum wait before sending exceeded the entire
request. The driver acknowledged continuation after 5.349 and 5.554 ms.
The unchanged idle counter cannot distinguish a busy thread from time
off CPU. Correlate the worker PID, time origin and sample windows with
scheduling events when the delay recurs. The third Firefox sample took
8.760 ms and included at least 1.440 ms of polling outside the request.

#### Driver thread activity during a save

The release benchmark samples the calling thread at the same three
points as the idle counter. On Windows it uses Koffi to call
`GetCurrentThreadId` and `QueryThreadCycleTime`. The Windows benchmark also enables dispatch profiling on the calling
thread for the duration of the test. It reads the context switch count
from [PERFORMANCE_DATA](https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-performance_data)
at each sample, without requesting hardware counters. The fixture disables
profiling during teardown, including on failure. The native bindings
are initialized before load timing starts. Other platforms use Node's
`process.threadCpuUsage()` in microseconds. Check the `thread.unit` in
each delivery record. `toAck` is null if acknowledgement follows headers.
`toHeaders` always ends at the response callback. Use the PID and thread
ID within the recorded wall-clock interval for scheduler traces. CPU
cycles vary with frequency and cannot directly establish elapsed CPU time.

On Windows, `thread.switches.toHeaders` and `thread.switches.toAck` use
the same intervals as the cycle counts. A zero count rules out a context
switch between those reads. A positive count includes voluntary waits
and gives no duration. Compare the poll interval and the server trace
before investigating the scheduler. Other platforms report null.
Replay rejects missing, out-of-range and decreasing Windows counts and
checks a synthetic late acknowledgement separately.

The same Windows read captures `WaitReasonBitMap`. Each bit represents
a reason observed since the preceding read according to
[Microsoft's thread profiling reference](https://learn.microsoft.com/en-us/windows/win32/api/winnt/ns-winnt-performance_data).
The driver stores all 64 bits in `waitMask`. Replay maps common reason
numbers using the [CSwitch event table](https://learn.microsoft.com/en-us/windows/win32/etw/cswitch)
and retains other bit numbers. `thread.switches.waits` lists the intervals
in callback order. The route sample clears earlier activity. If headers
arrive before the acknowledgement, only the route-to-headers interval
is reported. Replay checks the later sample for consistency anyway.

The mask is a set. For example, `WrPreempted` establishes that preemption
occurred during the interval. It cannot give the number or duration of
preemptions. A sample with more distinct reasons than switches is
inconsistent. Replay checks the high bit, missing and oversized masks,
zero switches with an asserted reason, and exclusion of events before
the route and after headers.

In Windows batch `calc-ui-c835b72a8e5f4eefbcd42259df6e1c9f` all 24
measurements passed. Median serial / parallel saves took 8.39 / 10.09 ms
on Firefox and 7.24 / 11.93 ms on Chromium. The longest save was the
second parallel Chromium round. Its worker recorded no increase in idle
time through headers. The server handled the request in 4.694 ms.

|Parallel Chromium round|Save (ms)|ACK (ms)|Cycles to ACK|Additional cycles to headers|
|---|---:|---:|---:|---:|
|1|11.931|2.141|7,106,706|6,193,075|
|2|15.593|4.334|14,136,164|31,830,468|
|3|10.099|1.914|6,104,549|6,190,341|

The largest increase came after acknowledgement. The ACK window can
overlap the request. It does not isolate callback work after the browser
receives headers. No Firefox sample reproduced the previous delay in
this batch.

A second batch with the new regional numbering build,
`calc-ui-9f918dccea2f4887979fedb5287391e2`, completed during compilation
and Office verification. All six parallel saves recorded 6.055–9.212 ms
of polling. The longest one took 15.323 ms on Chromium. Its driver
accumulated 18,883,426 cycles up to acknowledgement and 5,722,416
afterwards through headers. This differed from the preceding run, where
the largest cycle increase followed acknowledgement. Both runs passed
the 35 Windows replay controls.

#### Dispatch counts under concurrent load

Windows batch `calc-ui-a69fcf6fe60344c38b4d0a22a6f04503` ran during
the Office browser suite. All 24 measurements and 38 timing controls
passed. Median serial / parallel saves took 9.398 / 17.301 ms on Firefox
and 9.369 / 16.861 ms on Chromium. In the third parallel round Firefox
reproduced a longer dispatch interval than the request itself.

Request `c188b7fa-1a39-41b9-b11c-769815c091de` took 31.040 ms from
release to completion. Dispatch took 15.770–19.328 ms, the request
5.537 ms and notification 4.062–7.619 ms. The server handled the request
in 5.065 ms including 1.549 ms of document writing and a 2 µs writer
wait. The driver finished reading the acknowledgement counters at least
10.23 ms before the earliest request start.

|Driver PID 13248, thread 34428|Sample interval (ms)|Cumulative cycles|Cumulative switches|Cumulative poll (ms)|
|---|---|---:|---:|---:|
|Route released|6459.4453–6459.6446|2,927,185,086|1,313|5,520.8426|
|Acknowledgement|6465.1167–6465.1792|2,944,750,871|1,318|5,520.8426|
|Response callback|6488.5710–6488.6426|2,984,485,811|1,334|5,531.6259|

The clock origin was `1798502686232.665` ms since the Unix epoch.
The 16 switches after acknowledgement also cover the request and
notification. At least 4.975 ms of polling fell outside the request,
but the readings cannot allocate that time between dispatch and
notification. A scheduler trace is still needed to measure how long
the driver was runnable without executing.

In a separate run on the same Windows host after Office checks ended,
batch `calc-ui-3ae4c860e9a4467cbb1f1817d98a7ff3` passed all 24 measurements
and the same 38 timing controls. Firefox median saves took 6.836 ms
serially and 7.138 ms in parallel. Chromium took 6.693 and 7.210 ms.
The slowest parallel Firefox save took 7.511 ms, including a 3.266 ms
request. The driver switched twice up to acknowledgement and three more
times through headers. These two small batches do not establish causality
or replace a run on an independent machine.

#### Wait reasons in Windows save intervals

The same release build ran with the Office suite in
`calc-ui-d6698e20e81744ddae60ff56ec460709` and separately afterwards in
`calc-ui-58a86c95f99d475e87e7a32a2c3db7f3`. Both runs passed all 24
measurements, the 21 action overlaps and 41 timing controls each.

|Browser|Serial median with Office / separate (ms)|Parallel median with Office / separate (ms)|
|---|---:|---:|
|Firefox 162.0.1|13.300 / 7.179|12.735 / 6.885|
|Chromium 161.0.8219.4|12.018 / 6.909|12.746 / 7.644|

Two Firefox intervals between acknowledgement and headers recorded
`WrPreempted` during Office verification. The third serial save took
12.460 ms with 32 switches during that interval. The second parallel
save took 14.282 ms with 27 switches. Neither driver recorded polling
time between route release and headers. Both masks also included bit
37, retained by number. None of the 12 separate saves showed preemption.

The first parallel Firefox save during Office verification had a
3.467–5.607 ms dispatch interval and a 3.323 ms request. Its first
interval recorded `WrQueue` and `WrQuantumEnd`, its second only `WrQueue`.
There was no preemption bit in that sample. The earlier 31.040 ms
incident predates these masks and still needs a scheduler trace.

#### Aligning a Calc save with Windows scheduler events

Action durations use the worker's monotonic clock. Each worker brackets
UTC reads before and after its measurements. Windows uses
[GetSystemTimePreciseAsFileTime](https://learn.microsoft.com/en-us/windows/win32/api/sysinfoapi/nf-sysinfoapi-getsystemtimepreciseasfiletime)
and converts [FILETIME](https://learn.microsoft.com/en-us/windows/win32/api/minwinbase/ns-minwinbase-filetime)
to integer Unix microseconds. Other platforms sample whole milliseconds.
The comparison keeps the envelope of both offset ranges including
quantization. Only the interval from the latest possible start to the
earliest possible end counts. This assumes the offset stays within the
observed envelope. Discard runs with a system clock step.

On Windows the benchmark also writes `scheduling.jsonl`. Replay with
`python -B scripts/inspect_calc_scheduling.py <batch>/comparison.json --local-logs`
while the sibling server directories exist. Both save reports must match
their SHA-256 digests. Each request ID must be unique and have one
completion in the corresponding serial or parallel server log, with the
same handler duration, between the native send sample plus that duration and
the native response sample. These timestamps include logging and transport.

Run `python -B scripts/inspect_calc_scheduling.py <batch>/comparison.json`
on a verified Windows batch. Each line gives the driver PID, TID, request
ID and two windows in milliseconds relative to `originMs`. Dispatch starts
at the end of the route sample and ends within the following two timestamps.
Notification starts within the first two timestamps and ends at the response
sample. These ranges already include uncertainty from the browser clock.

For the same run, export an authorized trace to XML with
[tracerpt](https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/tracerpt).
Include [thread start or rundown](https://learn.microsoft.com/en-us/windows/win32/etw/thread-v2-typegroup1),
[context switches](https://learn.microsoft.com/en-us/windows/win32/etw/cswitch)
and [ready events](https://learn.microsoft.com/en-us/windows/win32/etw/readythread).
Use a trace without lost events. Check that the XML contains named EventData
fields and UTC timestamps. Add `--request <id> --xml <trace.xml> --clock-error-ms <bound>`.
The last argument bounds the residual trace-to-UTC error, including XML
timestamp precision and truncation to microseconds. Obtain this bound
independently for the recording. Without it, retain the timing windows only.
The script measures the worker's additional UTC offset at route release,
acknowledgement and response, excluding a late acknowledgement. It shifts
events by the midpoint of that range and adds half its width to the error.
The output separates `traceErrorMs`, `utcOffsetMs` and total `clockErrorMs`.

Each stage reports lower and upper milliseconds spent running, ready to
run, waiting or in another state. The lower bound uses the common interval
and the upper bound uses the union of possible intervals. Do not sum upper
bounds. Scheduled time can include interruptions. The tool checks ownership,
event order and switch counts. Missing switch or wake events can invalidate a
sample. Record the raw trace alongside the comparison and check the producer
for event loss even if the counts agree.

`python -B scripts/test_calc_scheduling.py` exercises synthetic event streams.
Two local release batches on Windows used Wasm SHA-256
`42b853de6d70b7cd9e0a5f27505e55a2071f71943d87dc5861937b2909d17e97`.
All 24 saves matched their server logs. Observed offsets from the worker
origins ranged from +0.126 to +1.302 ms. The widest per-save range was
4.7 µs. All seven matching actions overlapped in each paired round,
including unsynchronized downloads. Both batches rejected 64 invalid
reports, including identical nominal intervals with insufficient clock
precision to establish overlap.

|Local batch|CPU busy before each run|Longest save|Paired save overlap by round (ms)|
|---|---|---:|---|
|First|13.73–24.59%|10.480 ms|8.800, 7.588, 8.136|
|Started alongside PDF and Writer tests|40.76–76.50%|15.931 ms|10.916, 11.359, 13.191|

After extending Writer's spelling rules, the same host ran all 24 tests
again with Wasm SHA-256
`7352cd2232cac5527f62641c40884531faea480d790bc49cfc1566cafc62f50d`.
Pre-run CPU samples ranged from 7.41% to 11.02%. The longest save took
8.844 ms. Save overlaps were 8.057, 6.755 and 7.324 ms. All 12 requests
matched the server logs, and replay rejected 64 damaged timing bundles.

These are host snapshots. None of the batches includes a kernel trace.
On the local Windows machine a private real-time system logger requesting
thread, context-switch and dispatcher events (0x812) failed at StartTraceW
with access denied (5). No scheduler events were collected.
Actual ETW export and alignment on an independent machine remain unverified.

#### Local file writes during a Calc save

On Windows, release batch `calc-ui-4d1ca98c567f4a46bfad06a706b51699`
ran alongside the Office checks. The four reports covered 24 tests and
all 21 paired actions overlapped. Replay rejected 50 changed timing
bundles in addition to the source digest control. All twelve PUTs
completed one local write. Each request's three recorded writer waits
accounted for its full writer queue time.

|Browser|Serial / parallel save median (ms)|Serial / parallel object stage median (ms)|
|---|---:|---:|
|Firefox|9.326 / 12.899|0.953 / 2.313|
|Chromium|11.805 / 13.335|1.222 / 1.342|

|Parallel Firefox round|Wait at reservation (µs)|Wait at finish (µs)|Wait at metadata commit (µs)|File call (µs)|
|---|---:|---:|---:|---:|
|1|0|157|1,601|271|
|2|949|86|0|258|
|3|0|895|0|397|

The largest wait in round one was outside the object stage. In round two
reservation took 1,246 µs including 949 µs of writer queue time. In round
three completion took 1,315 µs including 895 µs of queue time. The
blocking worker queue took 7–14 µs across those three saves.

The slowest save was the third serial Firefox round at 21.890 ms. Its
request took 4.837 ms including 4.151 ms in the handler and only 2 µs
in the writer queue. The 9.194–12.653 ms notification interval exceeded
the 3.441–6.900 ms dispatch interval. At least 3.676 ms of notification
overlapped polling. The worker observed preemption between acknowledgement
and headers. The mask cannot attribute the whole delay to preemption.
The earlier 31.040 ms save was slow on dispatch. Investigate the two
intervals separately on a host with scheduler tracing enabled.

### Regression controls

The following failed runs explain these checks. Keep them with the first
reports when assessing reliability.

* In `calc-ui-df4d006c44d1417995b958d019690fe7` all 24 tests passed, but
  one PUT ended 0.879 ms before its partner started. Replay caught the
  gap. This prompted the change to the last 20 ms of the release wait.
* In `calc-ui-ea680b57eb684778bf031269bac76b3b` two of three pairs in
  each workload used the same browser. Limiting each project to one
  worker prevents those pairs.
* In `calc-ui-501b34ee1d90486f86c739ebfe87fbf5` all three mixed pairs
  overlapped on switches and PUTs. None of the Firefox redo intervals
  overlapped another measured action. This led to separate waits and
  same-action checks for each step.
* Firefox previously failed on the second serial filter sample after an
  HTTP 200 WASM response. The original error did not identify the stage.

Replay must reject a changed Calc source digest, duplicate or missing
writes, invalid local phase and writer queue timings, and a changed
thread ID on Windows. Check missing, reversed
and mixed-unit counters as well as exclusion of a late ACK. These cover route order, both network clocks, duration, clock
calibration, process identity and poll counts. Reject a response sample
that extends past completion and any pair of idle increments that would
use the same acknowledgement time twice. The remaining cases
cover PUT identity and server phases, compiler tracing, browser pairing,
test title, missing and reversed actions, idle gaps, reported overlap and
each required intersection. Startup replay checks fourteen altered records per
browser, six Firefox profiles, nineteen compiler traces, nine worker records
and five incidents with inconclusive worker outcomes.

#### Local release check after Firefox startup isolation

Batch `calc-ui-24ca8a08db4a4f0a883d50af42446470` used release WASM
`6428181864c74581d87fb4a045e4b1565d4bfca25ef58cad0882177d2a7f3b98`.
The four timing inputs, two startup suites and Writer note suite all
matched the same build and sources. All 24 timed first attempts passed.
Host samples showed 14.65–21.14% busy CPU, at least 49,452 MiB free,
zero observed compiler CPU time and no unmatched processes. All seven
actions overlapped between browsers in each of three parallel rounds.

|Action|Chromium serial / parallel median (ms)|Firefox serial / parallel median (ms)|
|---|---:|---:|
|Load|627.920 / 729.096|818.393 / 964.766|
|Switch|346.003 / 348.823|473.356 / 498.739|
|Save|6.789 / 7.519|6.749 / 7.586|
|Download|90.689 / 106.257|40.416 / 41.602|
|Clear filter|138.096 / 161.955|238.556 / 278.397|
|Undo|110.475 / 99.738|139.160 / 148.105|
|Redo|90.648 / 96.288|99.759 / 110.468|

This is a same-host comparison. The batch did not reproduce either
slow Firefox save. Independent hardware and a kernel trace during a slow
save remain necessary for attribution.

#### Calc formula save after a confirmed sheet addition

On Windows 10.0.26300, batch `38fe2ba3e73b4727901aa6a31866dd55`
passed 24 cases. Both servers logged six setup and six measured metadata
commits each. All 12 measured saves matched the request summaries. All
21 same-action pairs overlapped, with at least 7.98 ms in common.
Values are medians in ms over three rounds, serial / parallel.

|Action|Chromium 161.0.8219.4|Firefox 162.0.1|
|---|---:|---:|
|Load|626.72 / 886.10|1665.02 / 1286.21|
|Switch|367.83 / 477.91|501.05 / 836.42|
|Save|8.36 / 9.85|7.13 / 9.77|
|Download|135.99 / 164.72|41.96 / 54.48|
|Clear filter|226.74 / 245.40|397.75 / 471.04|
|Undo|139.84 / 174.59|229.15 / 271.51|
|Redo|163.35 / 184.85|238.49 / 302.71|

Compiler processes accumulated CPU time before three of the four runs.
Use this local batch to check the measurement procedure. An independent
idle host is still needed for performance acceptance.

#### Compiler activity during Calc workloads

Windows batch `6877f280c9dd47cc8d239284dd9c6b9f` used one release build
with request summaries. All four runs passed six tests each. The 12 PUTs
matched the server logs. The smallest of 21 same-action intersections was
11.97 ms. The two startup controls and 24 induced failures passed on the
same build. Offline replay rejected 84 altered timing bundles, including
eight changes to exit samples.

|Workload|Workers|Host busy % lead / run|Matched compiler CPU ms lead / run|Unmatched lead / run|
|---|---:|---:|---:|---:|
|Save|1|17.70 / 28.63|2141 / 122375|0 / 0|
|Save|2|26.33 / 33.58|1969 / 27266|0 / 1|
|Filter|1|18.07 / 32.49|1078 / 33891|0 / 2|
|Filter|2|12.99 / 39.35|2125 / 24156|1 / 3|

Compiler CPU time sums across cores and processes and can exceed elapsed
wall time. All four runs had compiler activity. Exclude this batch from
idle-host comparisons. Endpoint samples cannot attribute a specific slow
action to the competing work.

### Diagnosing intermittent Firefox startup failures

Run `./scripts/test-e2e.ps1 -Release -SkipBuild -Project firefox-smoke -Grep 'Calc records cold startup' -RepeatEach 36 -Workers 2`.
The `calc-startup` attachment in each Playwright result records the three
asset responses, completion events, resource timing sizes, browser errors
and elapsed time through the first calculated total. Each attachment includes
the navigation number, the navigation type reported by the browser, the last phase reached and the test timeout.
`remainingAtStartMs` is an upper bound measured from the first test hook.
It excludes any time already spent in fixtures. Keep the trace for exact
action durations. [Calc navigation](../../e2e/tests/calc-navigation.ts) waits
for a visible grid or a startup alert on initial loads and reloads. The Calc
and Office fidelity suites share this check and the same failure diagnostics.
In a Firefox sparse-sheet insert test the 5 second A2 assertion expired
before the grid appeared. The first subsequent trace snapshot at 6.04 seconds
showed Origin in A2. Both WASM and document requests returned HTTP 200.
Keep first paint separate from the cell assertion and from compiler failures. The launch failure control opens a working sheet before failing
on reload. Replay checks for navigation 2 and a browser-reported type of
`reload`, even if the failure message is correct.
Use `-Grep 'Calc identifies WASM startup'` to check module syntax errors,
a connection failure before headers, HTTP failure, invalid WASM with HTTP
200, a failed application launch, two streaming failures after HTTP 200
and two compiler refusal scenarios with complete responses.

The original trace on Windows recorded the WASM request at 9691.742 ms
and a generic console error at 9709.225 ms. The reported request duration
was 117.291 ms and the body size matched the 15,940,802-byte header.
This suggests an error while the response was in progress. The trace
does not preserve the exception type or show what the WASM decoder read.

A later Windows release run with Firefox 146.0.1, two workers, workspace
compilation and Office workflows reproduced the error page on filter
repeat 16. The first navigation had 119,028 ms left. The trace and startup
record agreed on `Error: no WebAssembly compiler available`. The page
clock showed response headers at 221 ms, initialization and failure at
222 ms, and response completion at 288 ms. All 20,458,971 bytes arrived.
This identifies a compiler refusal in that run. It does not explain why
Firefox had no compiler or establish the cause of the older failure.

Another serial filter run failed after the same refusal on streaming and
buffered initialization. Both failures were followed by a Firefox protocol
error during context disposal. These observations do not establish which
browser component caused either failure. Reading the same response into
memory added latency without fixing the second incident, so the bootstrap
does not retry. It identifies this failure as `compiler-unavailable` and
shows a WebAssembly-specific alert.

After a compiler refusal the bootstrap tries an eight-byte empty module.
The recorder repeats that probe after bounded network observation on the
same page. Neither probe requests the application again. One control
injects only the streaming failure. The other also refuses the first empty
module. The first must yield `both-compiled` and the second `recovered`.
On Chromium and Firefox the injected recoveries took 168.1 and 85.0 ms
between probe results. The native Firefox control below yielded
`both-refused` over 228 ms. These intervals include observation time.

The index stores both outcomes and `compiler.intervalMs`, calculated from
the page's `compiler probe` mark and `compilerProbeMs`. A later refusal
after an initial success is `late-refusal`. An unrecognized result is
`other-error`. The trace summary includes `immediateProbe`, `compilerProbe`
and, when both timestamps are usable, `probeIntervalMs`. Two later
successes cannot establish the browser's state at the original failure.

Firefox 146.0.1 emits [this specific error](https://github.com/mozilla-firefox/firefox/blob/FIREFOX_146_0_1_RELEASE/js/src/wasm/WasmCompile.cpp#L348-L355)
during [compiler selection](https://github.com/mozilla-firefox/firefox/blob/FIREFOX_146_0_1_RELEASE/js/src/wasm/WasmCompile.cpp#L234-L279).
At that point either neither compiler is available or the selected
optimizing compiler conflicts with debugging. This check precedes module
decoding. Allocation failure has a separate error path. Capture the
[compiler preferences](https://github.com/mozilla-firefox/firefox/blob/FIREFOX_146_0_1_RELEASE/js/xpconnect/src/XPCJSContext.cpp#L846-L856),
[safe mode](https://github.com/mozilla-firefox/firefox/blob/FIREFOX_146_0_1_RELEASE/js/xpconnect/src/XPCJSContext.cpp#L1026-L1034) and
[debugger and feature state](https://github.com/mozilla-firefox/firefox/blob/FIREFOX_146_0_1_RELEASE/js/src/wasm/WasmFeatures.cpp#L151-L209)
if the refusal recurs. The isolated preference controls passed on Firefox
146.0.1 and 162.0.1 on Windows.

|Disabled preference(s) under `javascript.options.`|Required observation|
|---|---|
|`wasm`|No WebAssembly global, `api-unavailable` alert, no glue or WASM request|
|`wasm_baselinejit` and `wasm_optimizingjit`|Native compiler refusal with HTTP 200, one complete transfer, both probes report the same refusal|

The [test configuration](../../e2e/playwright.config.ts) removes
`MOZ_SAFE_MODE_RESTART` in the runner and sets `MOZ_DISABLE_SAFE_MODE_KEY=1`.
This keeps desktop restart requests and Shift at launch out of disposable
profiles. [Firefox](https://github.com/mozilla-firefox/firefox/blob/FIREFOX_146_0_1_RELEASE/toolkit/xre/SafeMode.h#L39-L76)
checks the restart variable separately from the modifier and argument.
[Playwright 1.66.1](https://github.com/microsoft/playwright/blob/v1.66.1/packages/playwright-core/src/server/firefox/firefox.ts#L61-L72)
defaults the modifier guard but allows the caller to override it.
[1.58.2](https://github.com/microsoft/playwright/blob/v1.58.2/packages/playwright-core/src/server/firefox/firefox.ts#L60-L69)
lacked that guard. Both drivers inherit the restart request.

Each Firefox attachment now has a `firefoxProfile` observation collected
after timing. The worker follows its own browser launches with the
[Node child process channel](https://nodejs.org/api/diagnostics_channel.html#built-in-channels).
It reads only the disposable Playwright profile. The report includes the
build from `compatibility.ini`, the cache invalidation flag, an explicit
safe-mode launch flag, three persisted compiler preferences and the trace override. A null
preference means no override was found. A missing or ambiguous profile
cannot certify a successful comparison. A false argument flag does not
rule out safe mode. [Cache invalidation](https://github.com/mozilla-firefox/firefox/blob/FIREFOX_146_0_1_RELEASE/toolkit/xre/nsAppRunner.cpp#L4978-L4982)
also has other causes. Actual failures still retain the
page evidence if profile capture fails.

To include native call records in the first-run index, run

```powershell
./scripts/test-e2e.ps1 -Release -SkipBuild -Project firefox-smoke -FirefoxCompilerTrace -Grep 'Calc records cold startup|Calc identifies WASM startup|Calc separates manual hiding from filter history' -ReportCopy ./traced/first-run.json
node scripts/inspect-calc-startup.mjs ./traced/first-run.json
```

The CI Firefox smoke job enables [API warnings](https://github.com/mozilla-firefox/firefox/blob/FIREFOX_146_0_1_RELEASE/js/src/wasm/WasmLog.cpp)
in the disposable test profile. Timing comparisons reject traced runs.
Each navigation keeps an ordered `compilerEvents` list for the loader,
the immediate probe in bootstrap.js, the later same-page probe, the
dedicated worker and the conditional page recheck. The worker source
must match the exact same-origin probe URL.
A start records a native call. The [tier message](https://github.com/mozilla-firefox/firefox/blob/FIREFOX_146_0_1_RELEASE/js/src/wasm/WasmCompile.cpp)
identifies the compilers available at selection time. It does not
identify the tier that eventually executed the module. A refusal can
leave only start events. The application error and both probe outcomes
remain necessary to classify it.

On Windows, the filtered workbook's first load in both the cold and
filter tests reported baseline alone on Firefox 146.0.1 and baseline
plus Ion on 162.0.1. Disabling both compilers produced only
`loader:start`, `immediate:start`, `later:start` and `worker:start`, in
that order, on both builds. The simulated transient refusal bypassed
both initial native calls and recorded the later probe and worker.
The reload control uses location.reload() because the older driver
reported navigate for page.reload(). Both builds reported reload with
the page API and no compiler events leaked from the first navigation.

After a compiler refusal the test creates one dedicated worker on the
failed page. Playwright serves its code from memory at a same-origin URL.
The worker compiles the same eight bytes in its own global. Its result
and the time the page received it are logged after both page probes.
The recorded startup duration excludes these probes. A missing time
budget, timeout or worker error gives no evidence of compiler selection.

When both page probes refuse and the worker compiles, its reply triggers
one more synchronous page probe in the same task. The worker receipt and
`pageAfter.ms` use the page clock. Equal timestamps are possible. No new
application launch or download occurs. A successful recheck shows that
the page recovered by the time it was retested. It cannot tell when that
happened or prove that running the worker caused recovery.

|Control|Immediate page|Later page|Worker|Page on reply|Outcome|
|---|---|---|---|---|---|
|Mocked streaming failure|Compiled|Compiled|Compiled|Skipped|`both-compiled`|
|One transient constructor refusal|Refused|Compiled|Compiled|Skipped|`recovered`|
|Two transient constructor refusals|Refused|Refused|Compiled|Compiled|`recovered-after-worker`|
|Persistent page-only mock|Refused|Refused|Compiled|Refused|`page-refused`|
|Both Firefox compilers disabled|Refused|Refused|Refused|Skipped|`both-refused`|

Only an explicit worker refusal supports `both-refused`. After two page
refusals, a worker timeout, unavailable worker, missing time budget, worker
error or unexpected compiler error is `worker-inconclusive`. Replay checks
all five as unclassified incidents and preserves the failed navigation.
It also rejects missing, misplaced, reversed and swapped rechecks.

On Windows, Firefox 146.0.1 and 162.0.1 each passed 15 selected tests.
Chromium passed 13. Both Firefox builds reported a native worker call
after every simulated refusal. The worker reported `worker:baseline` on
146 and `worker:baseline+ion` on 162. After two transient page refusals
the native recheck followed the worker selection. With the persistent
page mock, the worker was the only native caller. Each first run had
two ready workflows, zero missing records and zero actual incidents.
Replay rejects missing or repeated worker starts and extra selections.
The traced Firefox runs are excluded from timing comparisons.

A further two-worker Windows run on Firefox 162.0.1 repeated the cold
and filter tests twelve times each while Syntra printed the edited DOCX
files. All 24 navigations recorded `loader:start` then
`loader:baseline+ion`. The first-run index had 24 ready records and
zero missing records, retries or incidents. The same 12 cold and 12 filter
runs during nested-table printing and LibreOffice conversion also recorded
both events on every first attempt with no retries or incidents. These
traced runs are excluded from timing comparisons. The earlier refusals
remain unexplained.

On Windows the two native controls produced exactly the specified overrides
on Firefox 146.0.1 and 162.0.1. A separate concurrent comparison with six
cold loads and six filter loads per build showed no overrides or refusals.
#### Firefox Troubleshoot Mode control

Run the paired probe with an existing release module and disposable browsers.
Set `$olderE2e` to the other Playwright installation’s e2e directory.

```powershell
$target = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).target_directory
node scripts/probe-firefox-support.mjs "$target/syntra-web-release" "$olderE2e" e2e
```

A plain `-safe-mode` launch previously timed out. Firefox opens a
[modal dialog](https://github.com/mozilla-firefox/firefox/blob/FIREFOX_146_0_1_RELEASE/browser/components/BrowserGlue.sys.mjs#L367-L379)
at startup in this mode. The probe uses
[Marionette's testing support](https://github.com/mozilla-firefox/firefox/blob/FIREFOX_146_0_1_RELEASE/remote/components/Marionette.sys.mjs#L108-L130)
on an ephemeral port. It starts each browser in normal mode, with
the explicit argument and with only the restart environment variable. The probe keeps the modifier guard enabled in all three.
It requires exactly one
[native dialog observation](https://github.com/mozilla-firefox/firefox/blob/FIREFOX_146_0_1_RELEASE/remote/components/Marionette.sys.mjs#L181-L195)
from each requested safe launch and zero in the paired control. The
observation is tied to the worker's own browser process. Only counts,
compiler selections, outcomes, versions and hashes are logged. A normal
control with zero observations cannot certify the runtime mode of any
other process. No benchmark or CI browser enables this service for the probe.

Playwright serves the release HTML, CSS, bootstrap, JavaScript modules
and WASM locally, and blocks all other network requests. The application
runs first. The probe requires the ordered startup marks through
`started` or the exact initialization failure and immediate probe result.
Only then does it load the control script on the same page. Both the
page and a new worker test the release bytes with `compileStreaming`
and a minimal module with the synchronous constructor, asynchronous
compile and streaming instantiation. The test checks native call counts
and tier agreement across the loader, page and worker. This checks
application initialization, not an authenticated workbook or load times.

On Windows, release SHA-256
`f87ad63547121bbae5b1c64969e1038f631796ecac8a1cc70b06555fce8e17b9`
gave the following results. Each condition used two fresh processes,
one with API warnings enabled and one without. All eight follow-up
outcomes per process agreed with the initial application launch.
Each traced process reported a loader start and four more native calls
in each probe context. Only Firefox 146 in safe mode also reported an
immediate bootstrap probe. Its loader, bootstrap, page and worker calls
all lacked compiler selections. The argument and restart controls agreed
on every field except the requested mode. Reversing browser order produced
identical records for all twelve pairs of processes.

|Firefox / Playwright|Safe mode requested|Compiler selection in loader, page and worker|Application startup|
|---|---|---|---|
|146.0.1 / 1.58.2|No|Baseline only|Started|
|146.0.1 / 1.58.2|Argument or restart|Starts only, no selection reported|No WebAssembly compiler available|
|162.0.1 / 1.66.1|No|Baseline and Ion|Started|
|162.0.1 / 1.66.1|Argument or restart|Ion only|Started|

A separate control ran the Calc cold test on Firefox 146.0.1 before
environment isolation, without Marionette or a safe-mode argument. With
the restart variable set to 1 and the modifier guard enabled, the
application received HTTP 200 and reported compiler refusal 9 ms after
headers, 68 ms before the transfer ended. The page probes 84 ms apart
and the worker also refused. Four native starts had no tier records.
The profile showed cache invalidation and no WASM or compiler preference
override. The trace showed the failing `Browser.removeBrowserContext`
call starting 207.456 ms after the error. Without compiler tracing, the
same failure recurred and the interval was 211.333 ms. The isolated
configuration passed the same untraced test with both variables still
set in the parent. This reproduced both symptoms and tested the fix.
The historical failures lack environment and runtime mode observations,
so their original trigger is unknown.

To challenge the isolation, run the paired command below in two fresh
shells with `MOZ_SAFE_MODE_RESTART=1` and an empty `MOZ_DISABLE_SAFE_MODE_KEY`
in each parent. Use two workers and `-RepeatEach 36` without tracing.
On Windows the two runs overlapped for 198.238 s. All 144 first attempts
passed with the release hash above. Both builds recorded no cache
invalidation and no compiler overrides. Local builds and other checks
ran concurrently, so these results only measure startup reliability.

During the mixed-column regression, Firefox 162.0.1 ran 16 cold loads
and 16 filter tests with compiler tracing during workspace builds and
Office printing. All 32 recorded `loader:start` and `loader:baseline+ion`.
Another 12 pairs with default settings ran during the workspace tests.
All 56 passed on their first attempt using the existing release build.
These runs share the same host and do not establish independent timings.

After extending ordinal spelling, the Windows release module with SHA-256
`67dd89a590a192185a632500ff61dab0f287fdb012d59c2815023b11fb066180`
ran alongside Writer and PDF tests. Firefox 162.0.1 passed 39 injected
startup controls and three cold/filter pairs with tracing. All six
successful loads showed `loader:start` and `loader:baseline+ion`.
Eight more pairs without tracing passed on the first attempt.
Both startup indexes reported zero missing observations and zero
unexpected incidents. These are local startup checks only.

Reproduce the compiler selection experiment on Windows with
`node scripts/probe-firefox-compilers.mjs <new-directory> <older-e2e> e2e`.
The runner uses each Playwright installation's own Firefox binary, directly
and with the driver connected. Each run has a fresh profile, identical page
and dedicated worker code and either untouched compiler preferences or one
of four explicit combinations. Both contexts compile the same eight bytes
using the synchronous constructor, asynchronous compile and streaming
instantiation. `results.json` records each outcome and SHA-256 digests for
the executable, engine, browser resources, preferences and probe sources.

On Windows the two bundled browsers gave 120 observations in 20 processes.
The page and worker agreed on all three APIs in both launch modes. The
engine SHA-256 prefixes were `c8916632ff21` and `fb7a372dedca`.

|Compiler preferences|Firefox 146.0.1 / Playwright 1.58.2|Firefox 162.0.1 / Playwright 1.66.1|
|---|---|---|
|Untouched, both enabled or baseline alone|Compiled|Compiled|
|Optimizing alone|Compiler unavailable|Compiled|
|Both disabled|Compiler unavailable|Compiler unavailable|

Direct launch of this binary does not isolate the engine from Juggler.
In 1.58.2 the [window actor is registered](https://github.com/microsoft/playwright/blob/v1.58.2/browser_patches/firefox/juggler/components/Juggler.js#L21-L44)
before the [connection flag check](https://github.com/microsoft/playwright/blob/v1.58.2/browser_patches/firefox/juggler/components/Juggler.js#L75-L81).
The [older runtime](https://github.com/microsoft/playwright/blob/v1.58.2/browser_patches/firefox/juggler/content/Runtime.js#L56-L64) adds a
[debuggee](https://github.com/microsoft/playwright/blob/v1.58.2/browser_patches/firefox/juggler/content/Runtime.js#L308-L316). Firefox 146 defaults to
[observing WebAssembly](https://github.com/mozilla-firefox/firefox/blob/FIREFOX_146_0_1_RELEASE/js/src/debugger/Debugger.cpp#L529-L536)
and the [observation flag](https://github.com/mozilla-firefox/firefox/blob/FIREFOX_146_0_1_RELEASE/js/src/debugger/Debugger.cpp#L3529-L3535)
[excludes Ion](https://github.com/mozilla-firefox/firefox/blob/FIREFOX_146_0_1_RELEASE/js/src/wasm/WasmFeatures.cpp#L197-L209).
The [new page runtime](https://github.com/microsoft/playwright/blob/v1.66.1/browser_patches/firefox/juggler/content/Runtime.js#L56-L63) and
[worker](https://github.com/microsoft/playwright/blob/v1.66.1/browser_patches/firefox/juggler/content/WorkerMain.js#L22-L30) enable `allowUnobservedWasm`.
This explains why loss of the baseline compiler can leave the older
automation build without a fallback. The two engine versions also differ.
The experiment cannot establish loss of baseline in either historical
incident, or predict behavior in a stock Firefox installation.

For failed first attempts, run `python -B scripts/inspect-firefox-traces.py <artifact-directory>`
on the unpacked `playwright-report` or pass one or more original
`first-run.json` paths. CI saves `firefox-traces.jsonl` in
`playwright-first-run`. It matches the console event in the Firefox trace
to the runner's Close context API call, excluding duplicate fixture and
teardown errors. Only a single pair with consistent clocks yields an
interval. The trace SHA-256, worker, startup error and same-page probe
are included when available. A missing probe gives no evidence about
compiler availability after the refusal.

In the two Windows incidents the close call started 150.714 ms after
the streaming refusal and 178.332 ms after the buffered refusal. Both
had a protocol error while closing. A third failed filter test had
the same close error without a recorded compiler refusal. These historical
reports predate the same-page probe. The observed order rules out those
specific close calls initiating the earlier failures.

For a paired run, use the same release server and web build with separate
Playwright installations, each with its matching Firefox. Pass
`-PlaywrightDirectory <path-to-e2e>` for the second installation. Keep the
same configuration and tests there and place the same `filtered.xlsx` at
`../crates/export/tests/fixtures/` relative to that directory. Start both
runs on one machine with the same worker count and repeat count. Select
`-Project firefox-smoke -Grep 'Calc records cold startup|Calc separates manual hiding from filter history'`
and save `-ReportCopy old.json` and `-ReportCopy stable.json` under the
same directory, using absolute paths. The directory name is the batch
identifier. Different identifiers fail the comparison even when all four
build hashes match. Compare reports with
`node scripts/inspect-calc-startup.mjs --compare-firefox old.json stable.json`.
The check requires overlapping runs, separate instances, matching build
hashes and equal numbers of first attempts per workload. Both tests
upload the repository's `filtered.xlsx` and record the time to the first
verified sheet. Filter times below exclude subsequent edits.

|Firefox / Playwright|Workers per version|Attempts per workload|Cold median / p95 (ms)|Before filter median / p95 (ms)|
|---|---:|---:|---:|---:|
|146.0.1 / 1.58.2|1|24|2192 / 3597|2689 / 5281|
|162.0.1 / 1.66.1|1|24|942 / 1479|1667 / 2401|
|146.0.1 / 1.58.2|2|36|2367 / 2877|2293 / 3123|
|162.0.1 / 1.66.1|2|36|1540 / 2252|1525 / 1823|

On Windows the one-worker runs overlapped for 206 seconds and the
two-worker runs for 216 seconds. All 240 navigations passed without
retries and transferred 20,458,971 WASM bytes each. The drivers differ
and background load varies over time. This paired run did not reproduce
the compiler refusal or establish why it occurred.

The build with localized note numbering transferred 20,750,807 WASM bytes.
With one worker per version, the paired runs overlapped for 181.63 seconds
during Office verification. All 72 first attempts passed. An additional 20
filter runs on Firefox 162 also passed. This is a same-host reproduction
attempt. Independent CI timings remain outstanding.

|Firefox / Playwright|Attempts per workload|Cold median / p95 (ms)|Before filter median / p95 (ms)|
|---|---:|---:|---:|
|146.0.1 / 1.58.2|18|1608 / 2413|1953 / 2457|
|162.0.1 / 1.66.1|18|1229 / 1478|1974 / 3120|

A separate Firefox 162.0.1 run used two workers with default compiler
settings during DOCX printing and workspace compilation. All 12 cold starts
and 12 filter navigations transferred 22,376,134 WASM bytes and passed on
the first attempt. Cold median and p95 were 1,730 and 2,365 ms. Before
filtering they were 1,916 and 2,641 ms. This run used the existing release
assets on the same Windows host. It did not trace compiler availability.

During a later workspace build, the same two-worker workloads with
compiler tracing passed all 24 first attempts on the same WASM size.
Each recorded `loader:start` followed by `loader:baseline+ion`.
Cold median and p95 were 2,457 and 3,128 ms. Before filtering they
were 2,779 and 4,816 ms. The concurrent build load varied between
runs, so these measurements cannot isolate the cost of tracing.

Two builds with the ICU 78 integer tables ran during SDK checks and
LibreOffice conversions. With two workers per version and default compiler
settings, all 96 first attempts passed. The second build includes the note
start range fix. Both runs used the same Windows host.

|WASM bytes|Overlap (s)|Firefox / Playwright|Attempts per workload|Cold median / p95 (ms)|Before filter median / p95 (ms)|
|---:|---:|---|---:|---:|---:|
|22,487,426|72.59|146.0.1 / 1.58.2|12|2191 / 2958|2259 / 2929|
|22,487,426|72.59|162.0.1 / 1.66.1|12|1505 / 2847|1544 / 2468|
|22,486,607|69.18|146.0.1 / 1.58.2|12|2059 / 3999|2379 / 2845|
|22,486,607|69.18|162.0.1 / 1.66.1|12|1606 / 1979|1488 / 1744|

The following pairs ran with two workers per version. All 336 first
attempts passed across the three batches. Each pair used identical test
sources, workbook and release assets. The runs during Impress playback
also overlapped with compilation. All results are from one host.

|Workload|WASM bytes|Overlap (s)|Attempts per workload and version|Firefox|Cold median / p95 (ms)|Before filter median / p95 (ms)|
|---|---:|---:|---:|---|---:|---:|
|Office verification|20,745,635|151.57|24|146.0.1|2394 / 3119|2370 / 3717|
|Office verification|20,745,635|151.57|24|162.0.1|1642 / 3070|1691 / 2231|
|Impress playback|20,745,635|304.35|36|146.0.1|2311 / 3317|2256 / 3806|
|Impress playback|20,745,635|304.35|36|162.0.1|2344 / 2801|2290 / 3690|
|Office verification|22,012,057|228.06|24|146.0.1|2533 / 3506|2600 / 3836|
|Office verification|22,012,057|228.06|24|162.0.1|2752 / 3811|2653 / 3943|

Run `node scripts/inspect-calc-startup.mjs <first-run.json> [...]` to
check the original page clock, HTTP status, pending requests and worker
budget against each startup attachment and annotation. The CI artifact
`playwright-first-run` includes one line per report in `calc-startup.jsonl`
with the input SHA-256 and attempt details. Paths are relative to the artifact
root. To check a downloaded CI batch, run these commands there with the
repository root in `REPO`.

```bash
node "$REPO/scripts/compare-calc-ui.mjs" calc-ui-* 3 --verify
node "$REPO/scripts/inspect-calc-startup.mjs" --verify calc-startup.jsonl calc-ui-*/comparison.json e2e-instance-*/playwright/first-run.json
python3 -B "$REPO/scripts/test_calc_evidence.py" calc-ui-* e2e-instance-*/playwright/first-run.json
```

The first check recomputes timings and requires the same browser version
across both workloads. The second recomputes every recorded diagnostic,
requires all four timing inputs to match archived first runs by SHA-256,
and checks for a release cold start, ten shared startup controls
and two additional Firefox controls. It checks each browser version against
the filter timings. The third checks that both browsers' original controls
pass in isolation, then requires rejection of changed probe results,
invalid timestamps, a swapped failure scenario and a changed source digest.
Successful cold and filter navigations must also
match the input workbook digest and their own server, OS and Node metadata. Count controlled failures
(`control`) separately from observed incidents. A missing attachment
for a control, a cold start or the first navigation of the filter test
is a collection error. Other navigations can succeed without an attachment. The inspector returns a nonzero status
for incomplete evidence, observed startup incidents and failing reports.
`test-e2e.ps1 -ReportCopy` resolves relative paths from the caller's
directory, creates missing parent directories and keeps failed reports
while propagating the test exit status.

For a recorded failure, the Playwright test annotation `calc-startup`
matches the attachment's `failure` object. It includes the navigation,
phase, exception, WASM status, whether the response was pending at exit
and its final completion or network error. `afterHeadersMs` and
`afterEndMs` subtract the resource's response start and end from the
failure mark. A negative end offset means the error preceded the end of
the transfer. A zero offset cannot establish event order. Both offsets
are null when no HTTP response was observed, even if Firefox returned
a timing entry. Missing timestamps are also null. A response end event
alone cannot prove that the body was fully delivered.

For new failures compare `stages[].ms` with each transfer's `startTime`,
`responseStart` and `responseEnd`. These use the page's performance clock.
The stage before `failed` identifies the operation and the final mark
records the exception type. On failure, `pendingOnExit` lists assets whose
response headers had arrived without a completion event when navigation
stopped. The recorder waits up to two seconds for those transfers, leaving
500 ms of the estimated test budget for diagnostics. `tailMs` measures
that extra collection time and is excluded from `elapsedMs`. A missing
timing entry can still mean the response was in flight. Check `requests`
for network errors. Keep worker elapsed times separate from page marks.

The two loopback controls declare an 11-byte module and send eight valid
header bytes before initialization. The interrupted stream produced
`NS_ERROR_NET_PARTIAL_TRANSFER` and `AbortError` in Firefox 146.0.1,
`ERR_CONTENT_LENGTH_MISMATCH` and `TypeError` in Chrome 159.0.8154.113.
In the second control, a deliberately injected `LinkError` precedes
successful completion of the full response. Both browsers reported the
pending request, the earlier failure and the completed transfer.
These controls distinguish signatures. Neither establishes the cause of
the historical error page.

To exercise the serial filter workload alongside fresh starts, run

```powershell
./scripts/test-e2e.ps1 -Release -SkipBuild -Project firefox-smoke -Grep 'Calc separates manual hiding from filter history|Calc records cold startup' -RepeatEach 12 -Workers 1
```

Windows release runs with Firefox 146.0.1 all rendered C10 as 133 on
the first attempt with the expected transfer size. Times are milliseconds
to the verified sheet. Use an independent idle host for the serial and
parallel timing comparison.

|Concurrent workload or control|Cold starts|WASM bytes|Median|p95|Maximum|
|---|---:|---:|---:|---:|---:|
|Initial release|36|16,085,258|1,868|—|—|
|LibreOffice and rustc|36|16,773,489|1,825|2,606|3,063|
|12 serial filter runs with Impress and browser tests|12|18,370,064|1,963|—|2,318|
|4 serial filter runs and 16 injected failures|4|18,370,064|—|—|1,856|
|72 filter runs with stage markers|36|18,370,128|1,578|—|—|
|Two workers during workspace compilation and Office browser tests|36|18,572,041|2,510|8,645|9,238|
|Workspace build and tests, with 10 overlapping filter tests|36|18,790,973|1,829|2,558|3,272|
|Serial filter and startup tests during Rust builds|12|20,404,246|1,896|3,768|3,768|
|Serial filter and startup tests during Rust builds, 2026-12-27|12|20,459,062|2,041|2,244|2,244|
|Cold starts on two Firefox workers|36|20,465,968|1,968|2,741|2,777|
|Two workers with 36 filter tests, workspace compilation and Office tests, instrumented run|36|20,458,971|2,418|3,439|4,149|

The last row counts successful cold starts only. One of the concurrent
36 filter tests failed as described above.

With Playwright 1.66.1 and Firefox 162.0.1, all 48 cold starts and 48
filter tests passed without retries. The release WASM was 20,458,971
bytes in both batches. Each test used the same workload and first-total
check as before. The concurrent workloads differed, so these timings
cannot isolate the effect of the browser version.

|Concurrent workload|Cold starts|Filter tests|Median (ms)|p95 (ms)|Maximum (ms)|
|---|---:|---:|---:|---:|---:|
|Two workers with Office tests, Calc benchmarks and Office comparison|36|36|1,337|3,659|4,670|
|One worker with Office tests|12|12|563|625|625|

A subsequent Firefox 162.0.1 run used two workers during compilation and
Office comparison. All 24 cold starts and 24 filter tests passed on the
first attempt. Each startup recorded a complete 20,478,506-byte WASM
transfer. Median, nearest-rank p95 and maximum times to the first verified
sheet were 1,879, 3,934 and 6,959 ms for cold starts and 2,043, 4,408 and
8,639 ms before filter edits. No compiler refusal triggered the probes.

In the three earlier 36-run batches with stage markers, every WASM initialization started before the
response ended. This ordering also occurs on successful streaming loads.
In the 18,790,973-byte batch, two Firefox workers ran the cold starts. A separate
pair ran the filter history test 10 times during the same interval. All
36 startup attachments showed the complete response, no errors and an
empty pendingOnExit list. The two 12-run batches during Rust builds each ran on one worker,
alternating 12 startup and 12 filter tests. Each startup recorded the full
transfer, no errors and no pending requests. With 12 samples the nearest
rank p95 equals the maximum. Local replay of earlier first-run
reports rejected an edited time budget, a duplicate index entry, a missing
report, an absent timing input, missing cold starts and missing controls.

In a separate run under load, a pivot test exhausted its
120 s timeout on the second navigation. The first spreadsheet had rendered
and saved. The final navigation lasted only 2.54 s, with completed asset
requests and no captured application error. This does not reproduce the
earlier error page. The earlier failure remains unexplained.

## Whiteboard layer merge

Run `cargo test --locked --release -p syntra-doc-engine --test whiteboard_memory -- --ignored --nocapture --test-threads=1`
in a fresh process. The fixture has 256 layers on an 8192 × 4096 canvas, with
4,194,304 path points. Every eighth layer is translucent. The test checks that
64 layers remain and all path buffer addresses, lengths and IDs retain their order.
On Windows the process high-water marks before and after merging were 73,195,520
and 73,306,112 bytes. This measures the native model only. A null result means
the platform supplied no measurement.

## HTTP latency, overload, memory and document isolation

Build the binary through the workspace's normal configuration, then run:

```powershell
./scripts/benchmark.ps1 -Workers 2 -RequestsPerWorker 100 -HotExports 30
./scripts/benchmark.ps1 -Workers 8 -RequestsPerWorker 100 -HotExports 30 -HotTitleBytes 2097152
```

The wrapper discovers Cargo's configured target through metadata and does not
build. It delegates to `scripts/benchmark-http.py`, which copies the selected
release binary into a unique output-adjacent instance, isolates application
configuration/database/storage, binds loopback, disables proxies only on its
test HTTP client, and stops only its owned server. Cargo/TEMP settings and
machine proxy settings are inherited unchanged.

Each worker owns an independent Writer. The measured mix is 90% GET and 10% CAS
PUT, preceded by five unmeasured GETs per document. No failed operation is
automatically retried: failed CAS writes trigger an explicitly unmeasured state
refresh so one transport error does not manufacture subsequent stale writes.
The result contains successful latency p50/p95/p99, attempted and successful
throughput, and every failed workload/resync request (including 429/503 or I/O
errors). If an HTTP failure has a valid `X-Request-Id`, the result records it
for correlation with the server's overload log. The tool exits unsuccessfully
when errors occurred.

The second scenario compares independent cold-document GETs before and during
a fixed count of hot-document JSON exports. Cold sampling stops when the hot
exports finish, so the loaded distribution excludes a long idle tail. Actual
sample counts are recorded; interpret percentiles with that sample count.

Server RSS is sampled using GetProcessMemoryInfo, `/proc`, or `ps` every 50 ms.
The sampled peak is not an allocator measurement or a guaranteed OS high-water
mark. Record background builds, power settings and host load alongside results.
Binary SHA256/mtime, platform, CPU count, raw RSS samples and all load parameters
are included in each JSON result. Keep before/after artifacts and instance logs.
The checked-in `baselines/windows-before-maintenance-2026-11-10.json` is a
descriptive result from the earlier release binary, with its exact SHA256. It
does not validate subsequent changes, and its host background load was not
controlled. The raw artifact path identifies the complete original sample set.

## Same-document collaboration

```powershell
cargo test --locked --release -p syntra-server --test messaging_regressions same_document_fanout -- --ignored --nocapture --test-threads=1
```

One REST writer saves a 128 KiB ASCII payload followed by a four-digit sequence
number to a single Writer document. Eight authenticated loopback WebSockets
share the same account. Seven read each update concurrently. The eighth drains
every five commits. After five warmups the test measures 30 saves. The payload
hash excludes the counter and generated document IDs.

The JSON p95 covers each CAS request through receipt by all seven fast sockets.
Slow drain timing starts after the fast readers finish. Maximum observed lag
counts committed versions ahead of a received slow frame. Version skips count
coalesced intermediate revisions. Neither metric measures internal channel
overflow. All readers must reach the latest durable version and content at each
burst boundary. The test reports partial counts and fails on the first measured
transport or validation error. Peak RSS includes server, clients and test setup
in the same process. Run each scenario separately on an otherwise idle host.

### Document update delivery records

Run `cargo test --locked --workspace --features syntra-frontend/ssr --test commit_events`
against an isolated database. REST, WOPI, collaboration and restore must each
publish their version and one pending delivery per active subscriber in the
same transaction. An independent connection checks the records immediately
after each response, including a conflict and a replay. A SQLite trigger
then rejects a delivery insert in a separate test. The previous document
must survive unchanged, and retrying with the same expected version must work.

For contention coverage, run the test binaries concurrently after building.
Exercise the server library with filters `database::tests::` and
`database::query_worker_regressions::` and `--test-threads=8`, alongside
the `commit_events` test executable. Keep the per-process logs and start/end
times. Check for actual overlap and compare every recorded version. Delivery
uses a local fixture URL rejected before any network request. This checks
durability of the event record. HTTP delivery remains asynchronous and
the receiver may see retries.

## Formula work and sparse XLSX export

```powershell
cargo test --locked --release -p syntra-server --test capacity_benchmarks -- --ignored --nocapture --test-threads=1
```

The ignored test measures 30 samples for each of 100/1000/5000 independent
four-cell formula diamonds, validates each result, and emits calculation-work
counters. The sparse export cases both contain 1001 populated cells, with last
coordinates `(999,9)` and `(1048575,16383)`. Export timing excludes reimport;
every generated workbook is reimported to verify the edge value. Each JSON line
states debug/release profile. Debug measurements must not be described as release
capacity results. Avoid concurrent build/benchmark runs for comparative evidence.

## Real S3-compatible service

`crates/server/tests/real_s3_acceptance.rs` is ignored by default and requires
an independently running service and a disposable bucket. It checks a correct
SigV4 credential, rejection of an incorrect secret, binary byte equality, HEAD,
UTF-8/space/plus/percent/fragment/query characters in keys, missing-object reads,
deletion and idempotent deletion. It creates only a fresh UUID prefix.

Pass `SYNTRA_S3_ENDPOINT`, `SYNTRA_S3_BUCKET`, `SYNTRA_S3_ACCESS_KEY`,
`SYNTRA_S3_SECRET_KEY` and `SYNTRA_S3_REGION` to the test process. Do not place
credentials in tracked source, shell history, screenshots or reports. For a
loopback fixture on a machine whose system proxy intercepts localhost, set
`NO_PROXY=127.0.0.1,localhost` only in that child test process's environment.
The application S3 client retains the caller's normal proxy behavior.

```text
cargo test --locked -p syntra-server --test real_s3_acceptance -- --ignored --nocapture --test-threads=1
cargo test --locked -p syntra-server --test maintenance_regressions live_s3_maintenance -- --ignored --nocapture --test-threads=1
```

`scripts/garage-fixture.py` can launch an official Garage Linux binary with an
isolated loopback service and generated disposable credentials. Supply a new
directory under the workspace metadata target; a POSIX `--data-directory` is
optional for WSL DrvFS hosts that reject chmod. If using a project-owned ext4
image, verify its absolute path and bound its size before mounting, then stop
the owned Garage process and unmount its exact mountpoint after acceptance.
No Docker builder or existing disk image is required or modified.

Before compiling application tests, an independent client can verify that the
real fixture enforces signatures and supports encoded keys and paginated LIST:

```text
python scripts/s3-preflight.py --credentials <private-fixture-directory>/credentials.json --output <artifact-directory>/s3-preflight.json
```

This is service preflight evidence; it does not replace Rust application-path
acceptance or establish Amazon S3 production compatibility.

## Native platform matrix

Run these on the actual target OS, from this same source revision and its pinned
submodules. Cross-compilation alone does not prove filesystem/network behavior.

| Host | Executable acceptance | Current environment availability |
| --- | --- | --- |
| Windows | workspace tests/Clippy, WASM build, package smoke, raw upload rejection and junction tests | Local native toolchain available |
| Linux | workspace tests/Clippy, WASM build, package smoke, raw upload rejection and symlink tests | Native Ubuntu WSL2 validation workspace available |
| macOS | workspace tests/Clippy, WASM build, package smoke and symlink tests | CI and release use `macos-15-intel` to validate the Intel ZIP; actual runs require the matching revision on a macOS runner |

The test server, mock AI provider and controlled S3 fixtures use direct
loopback clients. The workspace and Office test runners inherit the caller’s
proxy settings. To check the fixtures on Windows with a system proxy,
run the API, upload, messaging and persistence integration suites together.

```powershell
cargo test --locked --workspace --features syntra-frontend/ssr --test api_tests --test upload_transport_regressions --test messaging_regressions --test persistence_regressions
```

On hosts with PowerShell, run `./scripts/check.ps1 -BuildWeb`, then
`./scripts/package.ps1` and `./scripts/test-package.ps1` with the generated archive
as shown by the package script's output and the smoke script's parameters. For
Linux without PowerShell, the core native gate is:

```sh
cargo metadata --no-deps --format-version 1
cargo test --locked --workspace --features syntra-frontend/ssr
cargo clippy --locked --workspace --all-targets --no-deps --features syntra-frontend/ssr -- -D warnings
cargo check --locked -p syntra-frontend --lib --target wasm32-unknown-unknown
```

### Release package evidence

For a container image already built with an eligible Docker builder, run
`./scripts/test-package.ps1 -Image syntra -BrowserTests`. It starts the
production image on a loopback port with an isolated volume and checks assets,
browser saving, persistence after SIGKILL, and WebSocket replay.

Before boot, the smoke test copies `/app/static` from the stopped container
or reads the ZIP extraction. It moves the Chinese OCR model aside in that
private copy, requires the manifest check to name the missing model, restores
it and checks every path and digest. Compare `result.json` with the archived
`SHA256SUMS` and `browser-{package,pdf}/first-run.json`. The report records
the asset count and the SHA-256 of each evidence file. With `-BrowserTests`,
one editor test and two PDF tests must pass without skips or retries.
The Windows ZIP and image runs have separate reports. Only the image run
identifies the tested Docker image by its `image_id`.

Respect the caller's Cargo and temporary-directory configuration. Do not invoke
retired cache aliases, mutate global proxy settings, push a branch, trigger paid
resources or label a prepared matrix as executed platform acceptance.

## Calc history and remote merge

Run `./scripts/benchmark-calc-history.ps1 -Samples 3` from the repository.
Add `-Release` to measure an optimized build. Each depth runs in its own
process on 10,000 populated cells. The same 100 pending values and one remote
change are present at merge time. Only 0, 20 or 100 edits have history.
The test checks that undo restores each recorded value without reverting the
remote cell. The JSON report in Cargo's target directory records elapsed
microseconds, encoded history bytes and peak process RSS including setup.
The second phase runs the same depth of row inserts, sheet moves and row
deletes on a separate two-sheet workbook with a chart and a cross-sheet
formula. Before this loop, `first_move_us` includes the first layout write,
`moves99_us` times the next 99 moves, and `sparse10_us` times ten insert/undo
pairs on the small sheet. The large sheet's native records stay shared until
the first edit to that sheet. Compare timings only with similarly warmed runs.
The loop verifies the anchor, formula, surviving values and retained depth.
Compare `commands_us`, `replay_us` and `structural_bytes` between repeated runs
on the same host and build profile. Peak RSS covers both phases.

The `isolated` array uses a separate process for each scenario on 10,000
cells, 65 charts and 64 tiny PNG images. `first_move` runs one sheet move,
`moves` runs 100 moves including the first, and `sparse` runs ten insert/undo
pairs on the small sheet. Each process checks that the large sheet's native
map still shares its original cell entry. The setup and final peaks are
process high-water marks. Their difference cannot measure all allocations.

Three more isolated processes exercise synthetic image payloads without
decoding them. `media_delete` retains an 8 MiB payload in history,
`media_evict` acknowledges the deletion to advance the merge base, then
performs 100 edits and checks the weak
reference expires, and `media_reject` checks a 20 MiB payload plus metadata
exceeds the history budget without changing the revision or sheet count.

`validations` compares a full rewrite scan with a lookup by target sheet
on the same 10,002 custom formulas. It checks identical replacement text
and rule order for both affected rules. The timings exclude hydration,
index construction and applying the edits to history.

`layout` times the first row insertion with 10,000 named ranges and
1,000 pivots. One range and one pivot reference the edited sheet. The rest
and 2,000 merged regions belong to another tab. It checks both pivot endpoints
and the named range through undo and redo, then moves the tab. Sampled
unaffected records, sheet fields and merged ranges must still share their
allocations. History size includes the insertion and move and must stay below
4 KiB. The setup peak includes hydration and indexing.

## Mixed export recovery

Run the HTTP checks first. The burst test starts four isolated application
instances in the same process and submits three conversions per instance.
Each instance uses the default five connections, with room in the admission
limit for lease cleanup while HTTP clients and two queue workers are active.
All twelve jobs must complete before the
ten-second lease scan. The pressure test fills the database after JWT
authentication and checks for HTTP 503 and a matching JSON error on submission.

```powershell
cargo test --locked -p syntra-server --test maintenance_regressions independent_conversion_queues
cargo test --locked -p syntra-server --test database_backpressure_http authenticated_get_post_put
cargo test --locked -p syntra-server --lib backlog_recovers_after_lease_outage -- --ignored --nocapture
cargo test --locked -p syntra-server --lib mixed_export_recovery -- --ignored --nocapture
```

The backlog test exercises 10,000 jobs, checking claim order, expired lease
recovery and failure counts. The mixed export test blocks SQLite writes for
121 seconds after writing an unpublished
DOCX. Two worker processes then share one database and local store. Each
tenant has one small and one large document per format (DOCX, XLSX, PPTX).
The test checks renewal, stale publication rejection, reclaim counts,
orphan cleanup with an advanced scan clock and all twelve decoded outputs.
Times start at unlock and include process startup. They exclude cleanup
and decoding.

On Windows in a debug build, one run took 528 ms (22.73 jobs/s).
Claim waits in milliseconds were 65, 168, 205, 258, 294, 330 for one
tenant and 51, 126, 191, 274, 307, 348 for the other. These observations
describe a recovery test under local load, not release capacity targets.
