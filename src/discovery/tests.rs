use super::*;

#[test]
fn failed_creation_receipt_preserves_confirmed_project() {
    let (project, id) = (Uuid::new_v4(), Uuid::new_v4());
    let absent = std::env::temp_dir().join(id.to_string());
    let err = Creation::Created { project }
        .record(&absent, id)
        .unwrap_err();
    let report = response(Err(err));
    assert_eq!(report["project"], json!(project));
    assert_eq!(report["code"], "status_write_failed");
    assert_eq!(report["retry"], false);
}

#[test]
fn balance_reads_only_measured_shapes() {
    for (encoded, expected) in [
        (json!([54, 0, 8, 1, null, 54, [1]]), Some(54)),
        (json!([0]), Some(0)),
        (json!([null, null, 2, 2, null, null, [1, 2]]), Some(0)),
        (json!([null, null, 2, 2, null, 4, [1, 2]]), None),
        (json!([null]), None),
        (json!([false]), None),
        (json!([-1]), None),
        (json!({"0":600}), None),
    ] {
        assert_eq!(balance(&encoded).ok(), expected);
    }
}

#[test]
fn balance_reply_must_match_one_frame() -> Result<()> {
    let frame = r#"[["wrb.fr","nzlxg","[50,0,8,1,null,50,[1]]"]]"#;
    let unrelated = r#"[["wrb.fr","jHPbke","[10]"]]"#;
    let mixed = format!(")]}}'\n354\n{unrelated}\n{frame}");
    assert_eq!(balance(&payload(&mixed, "nzlxg")?.unwrap())?, 50);
    assert!(payload(&format!("{frame}\n{frame}"), "nzlxg").is_err());
    assert!(payload(unrelated, "nzlxg")?.is_none());
    assert!(payload(r#"[["wrb.fr","nzlxg",null]]"#, "nzlxg").is_err());
    Ok(())
}

#[test]
#[ignore = "requires Chrome and an isolated network namespace"]
fn browser_reads_enabled_settings_and_rejects_an_overlay() -> Result<()> {
    let id = Uuid::new_v4();
    let html = r#"<link rel="icon" href="data:,">
        <button class="settings-trigger-button">Options</button>
        <div class="cdk-overlay-pane">
          <button>Studio<mat-icon>arrow_drop_down</mat-icon></button>
          <div role="radiogroup"><button role="radio">1K</button><button role="radio" disabled>4K</button><button role="radio">3K</button></div>
          <div role="radiogroup"><button role="radio">x1</button><button role="radio" aria-disabled="true">x2</button></div>
          <div role="radiogroup"><button role="radio">A</button><button role="radio">B</button></div>
          <flow-credit-cost-label class="settings-credit-cost">0</flow-credit-cost-label>
          <button class="aspect-ratio-menu-trigger" onclick="document.querySelector('section').hidden=false">1:1</button>
        </div>
        <section class="cdk-overlay-pane" hidden><button role="menuitemradio">1:1</button><button role="menuitemradio">Wide 21:9</button><button disabled role="menuitemradio">4:5</button></section>"#;
    let (mut b, origin) = browser::serve_test_page(html.into(), id, browser::Mode::Headless)?;
    let script = include_str!("page.js").replace("https://flow.google.com", &origin);
    let call = format!(
        "({script})('options',{})",
        json!({"project":id,"mode":"image","model":"Studio"})
    );
    let settings = b.eval(&call)?;
    assert_eq!(settings["aspects"], json!(["1:1", "21:9"]), "{settings}");
    assert_eq!(settings["resolution"], json!(["1K", "3K"]));
    assert_eq!(settings["count"], json!([1]));
    assert_eq!(settings["thinking"], json!(["low", "high"]));
    b.eval(
        r#"document.body.insertAdjacentHTML('beforeend','<div role="dialog">Blocking</div>');true"#,
    )?;
    assert_eq!(b.eval(&call)?["error"], "confirmation required");

    Ok(())
}

#[test]
#[ignore = "requires Chrome and an isolated network namespace"]
fn redesigned_home_switches_to_projects_tab() -> Result<()> {
    let id = Uuid::new_v4();
    let html = r#"<flow-home-page>
        <button role="tab" aria-selected="false" onclick="this.setAttribute('aria-selected','true');grid.hidden=false"><mat-icon>grid_view</mat-icon></button>
        <flow-projects-grid id="grid" hidden><button><mat-icon>add</mat-icon>New project</button></flow-projects-grid>
    </flow-home-page>"#;
    let (mut b, origin) = browser::serve_test_page(html.into(), id, browser::Mode::Headless)?;
    b.eval("history.replaceState(null,'','/'); true")?;
    let script = include_str!("page.js").replace("https://flow.google.com", &origin);
    let ready = b.eval(&format!("({script})('home', null)"))?;
    assert_eq!(ready["ready"], true, "{ready}");
    Ok(())
}

#[test]
fn dom_diag_formats_only_compact_structural_lists() {
    let formatted = browser::format_dom_diag(&json!({
        "tags": ["flow-home-page", "flow-projects-grid"],
        "icons": ["add", "grid_view"],
        "roles": ["tab"]
    }));
    assert_eq!(
        formatted,
        "tags: [flow-home-page, flow-projects-grid]; icons: [add, grid_view]; roles: [tab]"
    );
    let blocked = browser::format_dom_diag(&json!({
        "tags": ["flow-prompt-box"],
        "block": ["occluded", "button", "div", "glue-cookie-notification-bar"]
    }));
    assert_eq!(
        blocked,
        "tags: [flow-prompt-box]; block: [occluded, button, div, glue-cookie-notification-bar]"
    );
    assert_eq!(browser::format_dom_diag(&Value::Null), "");
}

#[test]
#[ignore = "requires Chrome and an isolated network namespace"]
fn semantic_ladder_handles_renamed_flow_tags_and_fails_closed_on_ambiguity() -> Result<()> {
    let id = Uuid::new_v4();
    let html = r#"<flow-v2-workspace>
        <button role="tab" aria-selected="false" onclick="this.setAttribute('aria-selected','true');cards.hidden=false"><span class="google-symbols">grid_view</span></button>
        <flow-v2-cards id="cards" hidden><button><span class="google-symbols">add</span>New project</button></flow-v2-cards>
    </flow-v2-workspace>"#;
    let (mut b, origin) = browser::serve_test_page(html.into(), id, browser::Mode::Headless)?;
    b.eval("history.replaceState(null,'','/'); true")?;
    let script = include_str!("page.js").replace("https://flow.google.com", &origin);
    let ready = b.eval(&format!("({script})('home', null)"))?;
    assert_eq!(ready["ready"], true, "{ready}");

    b.eval("cards.insertAdjacentHTML('beforeend','<button><span class=\"google-symbols\">add</span>PRIVATE_TITLE</button>'); true")?;
    let ambiguous = b.eval(&format!("({script})('home', null)"))?;
    assert_eq!(
        ambiguous["error"], "ambiguous creation control",
        "{ambiguous}"
    );
    assert_eq!(
        ambiguous["dom"]["tags"],
        json!(["flow-v2-cards", "flow-v2-workspace"])
    );
    assert!(!ambiguous.to_string().contains("PRIVATE_TITLE"));
    Ok(())
}

#[test]
#[ignore = "requires Chrome and an isolated network namespace"]
fn home_walkthrough_is_skipped_while_consent_still_blocks() -> Result<()> {
    let id = Uuid::new_v4();
    let project = Uuid::new_v4();
    let html = format!(
        r#"<style>
          .walkthrough-overlay{{position:fixed;inset:0;z-index:20}}
          .walkthrough-click-shield{{position:fixed;inset:0;z-index:20}}
          .walkthrough-dialog{{position:fixed;top:30px;left:30px;z-index:21;background:#fff;padding:12px}}
        </style>
        <div class="walkthrough-overlay" id="wt">
          <div class="walkthrough-click-shield" aria-hidden="true"></div>
          <flow-home-walkthrough-card>
            <div role="dialog" aria-modal="true" class="walkthrough-dialog">
              <div class="walkthrough-actions">
                <button class="walkthrough-action-button">Next</button>
                <button class="walkthrough-action-button" onclick="window.skipped=true;wt.remove()">Skip</button>
              </div>
            </div>
          </flow-home-walkthrough-card>
        </div>
        <flow-home-page>
          <flow-base-prompt-box><button aria-label="Upload"><mat-icon>add</mat-icon></button></flow-base-prompt-box>
          <button role="tab" aria-selected="true"><mat-icon>grid_view</mat-icon></button>
          <flow-projects-grid>
            <button><mat-icon>add</mat-icon>New project</button>
            <a href="/project/{project}">Project</a>
          </flow-projects-grid>
        </flow-home-page>"#
    );
    let (mut b, origin) = browser::serve_test_page(html, id, browser::Mode::Headless)?;
    b.eval("history.replaceState(null,'','/'); true")?;
    let listed = b.action("projects", &Value::Null)?;
    assert_eq!(listed["projects"], json!([project]));
    assert_eq!(b.eval("Boolean(window.skipped)")?, true);

    b.eval(
        r#"document.body.insertAdjacentHTML('beforeend','<flow-home-walkthrough-card id="wt2"><div role="dialog" class="walkthrough-dialog"><div class="walkthrough-actions"><button class="walkthrough-action-button" onclick="wt2.remove()">Done</button></div></div></flow-home-walkthrough-card>');true"#,
    )?;
    let script = include_str!("page.js").replace("https://flow.google.com", &origin);
    let ready = b.eval(&format!("({script})('home', null)"))?;
    assert_eq!(ready["ready"], true, "{ready}");

    b.eval(
        r#"document.body.insertAdjacentHTML('beforeend','<app-onboarding-dialog role="dialog">Privacy consent</app-onboarding-dialog>');true"#,
    )?;
    let blocked = b.eval(&format!("({script})('home', null)"))?;
    assert_eq!(blocked["error"], "confirmation required", "{blocked}");
    Ok(())
}
