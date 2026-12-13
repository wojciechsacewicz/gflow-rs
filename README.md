![gflow-rs](docs/gflow-rs.svg)

**A damn fast Google Flow CLI for agents. Written in Rust.**

Give your agent a prompt. Get images from Nano Banana 3 or videos from Omni 1.2 Flash, saved straight to disk. Uses your Flow subscription. No API key needed.

## How fast?

**Over 1,200× faster than [gflow-cli](https://github.com/ffroliva/gflow-cli)** from launch to the full MCP tool list.

| From a fresh start | gflow-cli | gflow-rs |
| --- | ---: | ---: |
| Read capabilities | 969.63 ms | **1.40 ms** |
| Start MCP | 1,841.58 ms | **1.03 ms** |
| Start MCP and list tools | 1,847.19 ms | **1.44 ms** |

[Benchmark details](docs/benchmarks/README.md) · [Compare features](docs/comparison.md)

## Setup

[Download for macOS, Windows or Linux](https://github.com/wojciechsacewicz/gflow-rs/releases/latest). The CLI and MCP server share one binary.

Send this repo to your agent and ask it to [set it up](docs/setup.md) :)

Already have the CLI? Add the [agent skill](.agents/skills/gflow-rs/SKILL.md).

```sh
npx skills add wojciechsacewicz/gflow-rs --skill gflow-rs
```

---

Based on [Flavio Oliva’s gflow-cli](https://github.com/ffroliva/gflow-cli) · [MIT](LICENSE) · Unofficial, unaffiliated with Google.
