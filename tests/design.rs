use image::{Rgba, RgbaImage};
use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use uuid::Uuid;

fn invoke(home: &Path, args: &[&str], input: Value, ok: bool) -> Value {
    let mut process = Command::new(env!("CARGO_BIN_EXE_gflow-rs"))
        .args(args)
        .env("HOME", home)
        .current_dir(home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(process.stdin.take().unwrap(), "{input}").unwrap();
    let result = process.wait_with_output().unwrap();
    let response: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(result.status.success(), ok, "{response}");
    assert!(!home.join(".local/share/gflow-rs/queue").exists());
    response
}

#[test]
fn cli_to_mcp_roundtrip_keeps_png_order_and_alpha_without_overwriting() {
    let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
    fs::create_dir(&dir).unwrap();
    let names = ["sky.png", "logo & type.png"];
    for (name, alpha) in names.iter().zip([255, 95]) {
        RgbaImage::from_pixel(8, 6, Rgba([35, 91, 220, alpha]))
            .save(dir.join(name))
            .unwrap();
    }
    let input = json!({"out":"poster.svg","layers":names});
    let svg = invoke(&dir, &["design", "svg"], input.clone(), true);
    assert_eq!(svg["submitted"], false);
    assert_eq!(svg["count"], 2);
    let doc = fs::read_to_string(dir.join("poster.svg")).unwrap();
    assert!(!doc.contains("logo & type"));
    assert_eq!(doc.matches("data:image/png;base64,").count(), 2);
    let mcp = invoke(
        &dir,
        &["mcp"],
        json!({
            "id":1,"jsonrpc":"2.0","method":"tools/call",
            "params":{"name":"design","arguments":{"action":"layers","source":"poster.svg","out":"assets"}}
        }),
        true,
    );
    let data: Value =
        serde_json::from_str(mcp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(data["count"], 2, "{data}");
    assert_eq!(data["submitted"], false);
    for (i, name) in names.iter().enumerate() {
        let path = dir.join(format!("assets/layer-{:02}.png", i + 1));
        assert_eq!(fs::read(path).unwrap(), fs::read(dir.join(name)).unwrap());
    }
    invoke(&dir, &["design", "svg"], input, false);
    invoke(
        &dir,
        &["design", "layers"],
        json!({"source":"poster.svg","out":"assets"}),
        false,
    );
    assert_eq!(fs::read_to_string(dir.join("poster.svg")).unwrap(), doc);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn invalid_or_external_layers_never_publish_a_partial_result() {
    let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
    fs::create_dir(&dir).unwrap();
    RgbaImage::new(1, 1).save(dir.join("base.png")).unwrap();
    RgbaImage::new(2, 1).save(dir.join("wrong.png")).unwrap();
    invoke(
        &dir,
        &["design", "svg"],
        json!({"layers":["base.png","wrong.png"],"out":"bad.svg"}),
        false,
    );
    assert!(!dir.join("bad.svg").exists());
    invoke(
        &dir,
        &["design", "svg"],
        json!({"layers":["base.png"],"out":"ok.svg"}),
        true,
    );
    let svg = fs::read_to_string(dir.join("ok.svg")).unwrap();
    let linked = svg
        .replace(
            "<svg ",
            r#"<svg xmlns:xlink="http://www.w3.org/1999/xlink" "#,
        )
        .replace("<image ", r#"<image id="../outside.png" "#)
        .replace(" href=", " xlink:href=")
        .replace(";base64,", ";base64,\n  ");
    fs::write(dir.join("linked.svg"), linked).unwrap();
    invoke(
        &dir,
        &["design", "layers"],
        json!({"source":"linked.svg","out":"embedded"}),
        true,
    );
    assert_eq!(
        fs::read(dir.join("embedded/layer-01.png")).unwrap(),
        fs::read(dir.join("base.png")).unwrap()
    );
    assert!(!dir.join("outside.png").exists());
    for doc in [
        svg.replace("</svg>", r#"<image href="file:///etc/hosts"/></svg>"#),
        svg.replace(
            "</svg>",
            r#"<image href="data:image/png;base64,AAAA"/></svg>"#,
        ),
        svg.replace("</svg>", ""),
        format!("<!DOCTYPE svg>{svg}"),
    ] {
        fs::write(dir.join("bad.svg"), doc).unwrap();
        invoke(
            &dir,
            &["design", "layers"],
            json!({"source":"bad.svg","out":"assets"}),
            false,
        );
        assert!(!dir.join("assets").exists());
    }
    fs::remove_dir_all(dir).unwrap();
}
