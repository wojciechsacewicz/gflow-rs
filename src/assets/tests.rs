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
        if target["character"].is_string() {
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
            if multiple {
                let verify = json!({"project":id,"previous":result});
                assert_eq!(call(&mut b, "verify", &verify)?, true);
                b.eval("document.querySelector('.chip-container img').src='/asb/wrong';true")?;
                assert_eq!(
                    call(&mut b, "verify", &verify)?["error"],
                    "bound assets changed"
                );
            }
            previous = result;
        }
    }
    b.eval(
        r#"document.querySelector('flow-image-tile').remove();resetPage();
        const origOpen=openPicker;
        openPicker=frame=>{origOpen(frame);
          const row=document.querySelector('#right');
          row.querySelector('.asset-title').textContent='fresh.jpg';
          row.querySelector('img').src='blob:https://example.invalid/pending';
          setTimeout(()=>{row.querySelector('img').src='/asb/right'},120);
        };true"#,
    )?;
    let req = json!({"project":id,"frame":false,"target":{"media":Uuid::new_v4(),"caption":"fresh.jpg"},"previous":[]});
    let ready = call(&mut b, "open", &req)?;
    assert!(ready["token"].is_null(), "{ready}");
    let choice = call(&mut b, "search", &ready)?;
    type_query(&mut b, "fresh.jpg")?;
    let committed = call(&mut b, "commit", &choice)?;
    assert_eq!(committed[0]["thumb"], "right", "{committed}");
    Ok(())
}

#[test]
#[ignore = "real Chrome file chooser, requires loopback-only network namespace"]
fn upload_menu_opens_the_file_chooser_and_respects_consent() -> Result<()> {
    let project = Uuid::new_v4();
    let html = r#"
        <button class="settings-trigger-button">Options</button>
        <flow-prompt-box><button class="add-menu-trigger">+</button><div contenteditable="true">draft</div>
          <button disabled><mat-icon>arrow_forward</mat-icon></button></flow-prompt-box>
        <flow-image-tile><img data-media-id="other" width="12" height="12"><flow-tile-hover-footer><span class="footer-title">other.png</span></flow-tile-hover-footer></flow-image-tile>
        <flow-image-tile><img data-media-id="wanted" width="12" height="12"><flow-tile-hover-footer><span class="footer-title">unique.png</span></flow-tile-hover-footer></flow-image-tile>
        <button><mat-icon>add</mat-icon>Create collection</button>
        <button><mat-icon>add</mat-icon>Create tool</button>
        <button class="mat-mdc-menu-trigger" onclick="menu.hidden=false;let s=0.5;const step=()=>{s=Math.min(1,s+0.1);up.style.transform='scale('+s+')';if(s<1)setTimeout(step,25);else window.menuSettled=true};step()"><mat-icon>add</mat-icon></button>
        <div id="menu" class="cdk-overlay-pane" hidden>
          <button id="up" role="menuitem" onclick="if(window.menuSettled)file.click()"><mat-icon>upload</mat-icon></button>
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
    let check = b.action("doctor", &json!({"project":project}))?;
    assert_eq!(check["controls"]["upload"], true);
    assert_eq!(check["ready"], true);
    let matched = b.action("uploaded", &json!({"project":project,"name":"unique.png"}))?;
    assert_eq!(matched["ids"], json!(["wanted"]));
    assert_eq!(
        b.eval("document.querySelector('[contenteditable]').innerText")?,
        "draft"
    );
    assert_eq!(check["submitted"], false);
    assert_eq!(b.eval("menu.hidden")?, true);
    let node = upload::chooser(&mut b, project)?;
    let details = b.call("DOM.describeNode", json!({"backendNodeId":node}))?;
    assert_eq!(details["node"]["nodeName"], "INPUT");
    Ok(())
}
