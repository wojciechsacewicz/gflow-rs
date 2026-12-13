use anyhow::{Result, ensure};
use serde::Deserialize;

#[derive(Deserialize)]
struct Startup {
    pair: usize,
    tool: String,
    cli_us: u64,
    init_us: u64,
    tools_us: u64,
}

fn main() -> Result<()> {
    let data = include_str!("../docs/benchmarks/cli-050.jsonl");
    println!("gflow-cli 0.117.0 vs gflow-rs 0.5.0");
    let startup = data
        .lines()
        .map(serde_json::from_str::<Startup>)
        .collect::<Result<Vec<_>, _>>()?;
    ensure!(startup.len() == 40, "expected 20 startup pairs");
    let mut baseline = [0.0; 3];
    for name in ["gflow-cli", "gflow-rs"] {
        let series: Vec<_> = startup.iter().filter(|s| s.tool == name).collect();
        ensure!(
            series.iter().map(|s| s.pair).eq(1..=20),
            "incomplete startup series: {name}"
        );
        println!("{name} startup     median       p95");
        for (index, label) in ["capabilities", "initialize", "tools/list"]
            .iter()
            .enumerate()
        {
            let mut us: Vec<_> = series
                .iter()
                .map(|s| [s.cli_us, s.init_us, s.tools_us][index])
                .collect();
            us.sort_unstable();
            let median = (us[9] + us[10]) as f64 / 2000.0;
            let ratio = if name == "gflow-cli" {
                baseline[index] = median;
                String::new()
            } else {
                format!("  {:>6.1}×", baseline[index] / median)
            };
            println!(
                "{label:<15} {median:>7.2} ms {:>7.2} ms{ratio}",
                us[18] as f64 / 1000.0
            );
        }
    }

    Ok(())
}
