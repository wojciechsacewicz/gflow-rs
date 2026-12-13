use super::*;
use crate::browser::{Mode, serve_test_page};

#[test]
#[ignore = "real Chrome DOM, requires loopback-only network namespace"]
fn picker_disambiguates_media_and_refuses_duplicate_titles() -> Result<()> {
    let id = Uuid::new_v4();
    let media = Uuid::new_v4();
    let html = include_str!("picker.html").replace("ASSET_ID", &media.to_string());
    let (mut b, origin) = serve_test_page(html, id, Mode::Headless)?;
    let script = include_str!("picker.js").replace("https://flow.google.com", &origin);
    let call =
        |b: &mut Browser, op: &str, j: &Value| b.eval(&format!("({script})({}, {j})", json!(op)));
    let mut previous = json!([]);
    for (frame, target, expected) in [
        (true, json!({"media":media}), "right"),
        (
            false,
            json!({"character":"Study"}),
            "ambiguous asset name or thumbnail",
        ),
        (false, json!({"media":media}), "media"),
        (false, json!({"character":"Harper"}), "entity"),
    ] {
        if expected != "entity" {
            b.eval("resetPage();true")?;
            previous = json!([])
        }
        let req = json!({"project":id,"frame":frame,"target":target,"previous":previous});
        let ready = call(&mut b, "open", &req)?;
        assert!(ready["error"].is_null(), "{ready}");
        if !frame {
            type_query(&mut b, "@")?;
        }
        let choice = call(&mut b, "search", &ready)?;
        assert!(choice["error"].is_null(), "{choice}");
        if frame {
            b.call("Input.insertText", json!({"text":choice["query"]}))?;
        } else {
            let query = choice["query"].as_str().unwrap();
            type_query(&mut b, query)?;
            assert_eq!(b.eval("window.typed")?, query);
        }
        let result = call(&mut b, "commit", &choice)?;
        if let Some(reason) = result["error"].as_str() {
            assert_eq!(reason, expected);
            assert_eq!(b.eval("window.committed")?, 0);
        } else {
            assert_eq!(
                result.as_array().unwrap().last().unwrap()[if frame { "thumb" } else { "kind" }],
                expected,
                "{result}"
            );
            let multiple = expected == "entity";
            assert_eq!(b.eval("window.committed")?, if multiple { 2 } else { 1 });
            assert_eq!(
                b.eval("window.chosen")?,
                if multiple { "wrong" } else { "right" }
            );
            previous = result;
        }
    }
    Ok(())
}

#[test]
#[ignore = "real Chrome file chooser, requires loopback-only network namespace"]
fn upload_menu_opens_the_file_chooser_and_respects_consent() -> Result<()> {
    let project = Uuid::new_v4();
    let html = r#"
        <button class="settings-trigger-button">Options</button>
        <button onclick="menu.hidden=false"><mat-icon>add</mat-icon></button>
        <div id="menu" class="cdk-overlay-pane" hidden>
          <button role="menuitem" onclick="file.click()"><mat-icon>upload</mat-icon></button>
        </div>
        <input type="file" id="file" hidden>
        <flow-upload-consent-dialog id="consent">Confirm</flow-upload-consent-dialog>
    "#;
    let (mut b, _) = serve_test_page(html.into(), project, Mode::Headless)?;
    let blocked = upload::chooser(&mut b, project).unwrap_err();
    assert!(
        blocked.to_string().contains("confirmation required"),
        "{blocked}"
    );
    assert_eq!(b.eval("menu.hidden")?, true);
    b.eval("consent.remove();true")?;
    let node = upload::chooser(&mut b, project)?;
    let details = b.call("DOM.describeNode", json!({"backendNodeId":node}))?;
    assert_eq!(details["node"]["nodeName"], "INPUT");
    Ok(())
}
