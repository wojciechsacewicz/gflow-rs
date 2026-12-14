![gflow-rs](docs/gflow-rs.svg)

**A damn fast Google Flow CLI for agents. Written in Rust.**

Give your agent a prompt. Get images from Nano Banana 3 or videos from Omni 1.2 Flash, saved straight to disk. Uses your Flow subscription. No API key needed.

```sh
gflow-rs login
gflow-rs image "A tiny lighthouse on a stack of books at dusk"
```

The CLI reuses your last project, assigns a job ID and returns the saved file paths. Use `gflow-rs status` to find the latest reserved generation. [More commands](docs/guide.md) · [Benchmark details](docs/benchmarks/README.md)

**New in [0.6.0](CHANGELOG.md)** · Poll with `gflow-rs status --progress ID`, recover interrupted downloads and verify the actual output before passing it on. The CLI works standalone.

## Setup

[Download for macOS, Windows or Linux](https://github.com/wojciechsacewicz/gflow-rs/releases/latest). One native executable runs locally.

Send this repo to your agent and ask it to [set it up](docs/setup.md) :)

Already have the CLI? Add the [agent skill](.agents/skills/gflow-rs/SKILL.md).

```sh
npx skills add wojciechsacewicz/gflow-rs --skill gflow-rs
```

---

Based on [Flavio Oliva’s gflow-cli](https://github.com/ffroliva/gflow-cli) · [MIT](LICENSE) · Unofficial, unaffiliated with Google.
