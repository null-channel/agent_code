# Profiling the daemon

From the repository root, run an isolated load test with eight mock sessions
on four Tokio workers. Each session streams ten long turns. This uses the
in-memory store and needs no credentials or running server.

```sh
cargo test -p ac-server --features profiling --test sessions profile_sessions -- --ignored --nocapture
```

For an optimized run, prefix that command with
`CARGO_PROFILE_TEST_OPT_LEVEL=3 CARGO_PROFILE_TEST_DEBUG_ASSERTIONS=false`.
Run the test alone because the counters cover the whole process.

## Watch a live server

Start the foreground daemon on a free socket with its usual configuration.
Attach clients, reproduce the slowdown, then stop it with Ctrl-C. To keep
your usual server running, use a separate data directory and socket for the
profiled process and point clients at that socket.

```sh
CARGO_PROFILE_DEV_OPT_LEVEL=3 CARGO_PROFILE_DEV_DEBUG_ASSERTIONS=false \
  cargo run --locked -p ac-cli --features ac-server/profiling -- serve
```

The daemon prints cumulative snapshots to stderr every ten seconds and at
graceful shutdown. The profiler records fixed site names and known protocol
method names only. Unrecognized names share the OTHER_RPC row. Ordinary
server logs also go to stderr.

The feature is off by default. The server build script enables probes only
when the feature is selected **and** Cargo uses the development profile
family (including tests). Release and bench builds compile out the timers,
wrappers, counters and reporter even with all features enabled.

## Reading a snapshot

All times are milliseconds. Work rows are ordered by total elapsed time,
lock rows by total time waiting. Concurrent work overlaps and some rows
include others. Avoid summing rows or treating totals as elapsed run time.

- `wall` includes async waits. `in_poll` measures time inside future polls,
  including synchronous blocking and preemption. A large `max_poll` can
  explain a stalled worker. Dashes mark wall-only measurements.
- RPC rows span dispatch through response queuing. `ACTOR_REPLY` includes
  time waiting in the mailbox and processing the command. Compare with
  `ACTOR_COMMAND` and `DRIVER_EVENT` to see what the actor spent time on.
- `STORE_QUEUE` measures scheduling delay before the blocking pool starts a
  server database job. `STORE_CALL` includes the store's worker queue and
  execution. `COMMIT` also includes updating the actor and publishing events.
- `CHECKPOINT_BEFORE` measures the workspace checkpoint before the driver
  starts. `CHECKPOINT_AFTER` and `CHECKPOINT_CHANGES` measure the final
  checkpoint and change counts before completion is published. All three
  fall outside the usage duration. Use a Git workspace to measure real
  checkpoint costs. The mock workload uses a lightweight workspace service.
- `contended` counts acquisitions that failed the initial try-lock. `wait`
  measures the subsequent wait through acquisition, including rescheduling.
  `held` measures through unlock, including awaits. Rows combine all instances
  of a lock at the named sites. For example, OUTBOUND covers all connections.
  TURN_DIGESTS protects reads and updates to stored configuration digests.
- Snapshots can race with updates. Waits register on acquisition and hold times
  on release. Timing and try-lock probes can change scheduling in profiling
  builds. Compare several runs under the same load.

For CPU call stacks on Linux with perf access, sample the optimized development
binary while reproducing the issue. Substitute the daemon's PID for 12345.

```sh
perf record -F 99 --call-graph dwarf -p 12345 -- sleep 30
perf report
```

CPU samples can identify expensive code inside a long poll. Sleeping tasks
rarely appear in CPU samples, so use the wait columns to find contention.
