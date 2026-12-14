# gflow-rs vs gflow-cli

[0.6.0 measurements](0.6.0.md) cover local recovery, queue reservations and browser polling. The comparison below is historical.

## Agent startup

The comparison uses [gflow-cli 0.117.0 at 1745f2b1](https://github.com/ffroliva/gflow-cli/tree/1745f2b19bfd33951ad37b2c9d72818dd14f5033) and a release build of gflow-rs 0.5.0. Both ran on the same host. Timings cover local startup and discovery only. No browser, network access or generation is involved.

| Fresh process, milliseconds | gflow-cli median | p95 | gflow-rs median | p95 |
| --- | ---: | ---: | ---: | ---: |
| Read local capabilities | 969.63 | 1,436.72 | 1.40 | 2.31 |
| Start MCP and receive `initialize` | 1,841.58 | 2,544.28 | 1.03 | 2.63 |
| Start MCP and receive `tools/list` | 1,847.19 | 2,560.90 | 1.44 | 3.37 |

The two MCP rows start at the same instant. Don't add them together. The clients do different amounts of work. The upstream capability document contained 5,189 bytes and the MCP server returned 37 tools. Ours had 929 bytes and 20 tools. These measurements include runtime startup, imports and serialization. They don't isolate the programming language or measure calls on an existing MCP connection.

The ratio of median times to the initialize reply was 1,790.5×. The complete tools/list ratio was 1,283.2×. The README rounds the tools/list multiplier down to the nearest hundred.

### Repeat the startup comparison

Build with `cargo build --locked --release --bin gflow-rs --example compare`. Inside a Linux network namespace with only loopback, run the following as a regular user with gflow on PATH.

```sh
timeout 210 target/release/examples/compare "$(command -v gflow)" "target/release/gflow-rs" > results.jsonl
```

The [driver](../../examples/compare.rs) creates disposable home directories and alternates the order of the two programs. Each program gets an excluded warm-up and 20 measured runs. OS caches remain intact. Each run starts one CLI process and a separate stdio server. It validates the capabilities JSON, negotiates MCP 2025-06-18 and reads the tool list. The [paired samples](cli-050.jsonl) contain microseconds, response sizes and counts. Use `cargo run --locked --example timings` to recalculate the tables. The median averages the middle two samples. The nearest-rank p95 is the 19th of 20 sorted values.
