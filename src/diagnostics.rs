use super::*;

const UNUSUAL: &str = "PUBLIC_ERROR_UNUSUAL_ACTIVITY";
const ERROR_INFO: &str = "type.googleapis.com/google.rpc.ErrorInfo";

pub fn operation(rpc: &str) -> Option<&'static str> {
    match rpc {
        "ogiZ0b" | "Z9cAtf" => Some("image_submit"),
        "iFxMud" => Some("image_status"),
        "maseQ" => Some("image_upload"),
        "fZytfe" | "jIps6" | "YhhmEf" | "eb1hJf" | "MZZa6b" | "nprQif" => Some("video_submit"),
        "jwpduf" | "as29s" => Some("video_status"),
        _ => None,
    }
}

pub fn matches_mode(op: &str, video: bool) -> bool {
    op.starts_with(if video { "video" } else { "image" })
}

fn matches_job(frame: &Value, video: bool) -> bool {
    frame[1]
        .as_str()
        .and_then(operation)
        .is_some_and(|op| matches_mode(op, video))
}

pub fn is_submit(frame: &Value) -> bool {
    frame[1]
        .as_str()
        .and_then(operation)
        .is_some_and(|op| op.ends_with("_submit"))
}

fn unusual(v: &Value) -> bool {
    match v {
        Value::Array(values) => values.iter().any(unusual),
        Value::Object(map) => map.values().any(unusual),
        _ => v == UNUSUAL,
    }
}

pub fn inspect(
    text: &str,
    http: u16,
    request_rpc: Option<&str>,
    video: bool,
    prior: bool,
    diag: &mut Value,
) -> Result<Vec<Value>> {
    let mut frames = Vec::new();
    let mut malformed = false;
    for line in text.lines().map(str::trim).filter(|s| s.starts_with('[')) {
        if let Ok(rows) = serde_json::from_str::<Vec<Value>>(line) {
            frames.extend(rows.into_iter().filter(|row| row[0] == "wrb.fr"));
        } else {
            malformed = true;
        }
    }

    let mut failure = None;
    for f in &frames {
        let rpc = f[1].as_str().unwrap_or_default();
        let kind = operation(rpc);
        let matching = matches_job(f, video);
        let details = &f[5][2];
        let security = unusual(f)
            || f[2].as_str().is_some_and(|body| {
                body.contains(UNUSUAL)
                    && serde_json::from_str::<Value>(body).map_or(true, |value| unusual(&value))
            });
        let reason_code = details
            .as_array()
            .into_iter()
            .flatten()
            .filter(|e| e[0] == ERROR_INFO)
            .find_map(|e| match e[1][0].as_str()? {
                UNUSUAL => Some(UNUSUAL),
                "PUBLIC_ERROR_MODEL_ACCESS_DENIED" => Some("model_access_denied"),
                "PUBLIC_ERROR_PER_MODEL_DAILY_QUOTA_REACHED"
                | "PUBLIC_ERROR_PER_MODEL_DAILY_QUOTA_REACHED_UPGRADEABLE" => {
                    Some("model_daily_quota")
                }
                _ => None,
            });
        if !security
            && !(matching
                && f[2].is_null()
                && (details.is_array() || f[5][0].as_u64().is_some_and(|s| s > 0)))
        {
            continue;
        }
        let refused = matching
            && is_submit(f)
            && request_rpc == Some(rpc)
            && http == 200
            && f.get(2).is_some_and(Value::is_null)
            && matches!(
                (reason_code, f[5][0].as_u64()),
                (Some(UNUSUAL), Some(7))
                    | (
                        Some("model_access_denied" | "model_daily_quota"),
                        Some(7 | 8)
                    )
            )
            && frames.len() == 1
            && !prior
            && !malformed;
        let reason = reason_code.unwrap_or(match f[5][0].as_u64() {
            Some(7) => "permission_denied",
            Some(8) => "quota_exceeded",
            Some(16) => "login_required",
            Some(14) => "unavailable",
            _ => "rpc_error",
        });
        let info = json!({"rpc":kind.map(|_|rpc),"operation":kind.unwrap_or("unknown"),
            "http_status":http,"rpc_status":f[5][0].as_u64().filter(|x|*x<=16),
            "refused":refused,"reason":if security{UNUSUAL}else{reason}});
        if security {
            *diag = info;
            bail!("Flow security warning ({UNUSUAL}), check Flow before trying again");
        }
        if request_rpc == Some(rpc) || failure.is_none() {
            failure = Some(info);
        }
    }
    if http == 403 || ((frames.is_empty() || malformed) && text.contains(UNUSUAL)) {
        *diag = json!({"operation":"unknown","http_status":http,"refused":false,"reason":if http==403{"http_forbidden"}else{"unparsed_security_warning"}});
        bail!("security challenge, check Flow before trying again")
    }

    if http != 200 {
        *diag =
            json!({"operation":"unknown","http_status":http,"refused":false,"reason":"http_error"});
        bail!("unexpected Flow HTTP status {http}")
    }
    frames.retain(|f| matches_job(f, video));
    if let Some(info) = failure {
        *diag = info;
        frames.retain(|f| f[2].is_string());
        ensure!(
            !frames.is_empty(),
            "Flow operation failed, check job status"
        );
    }
    let mut broken_payload = false;
    frames.retain(|f| {
        let ok = f[2]
            .as_str()
            .is_none_or(|s| serde_json::from_str::<serde::de::IgnoredAny>(s).is_ok());
        broken_payload |= !ok;
        ok
    });
    if broken_payload && frames.is_empty() {
        bail!("malformed Flow response")
    }
    malformed |= broken_payload;
    if malformed && !frames.is_empty() && diag.is_null() {
        *diag = json!({"reason":"malformed_response","refused":false});
    }
    Ok(frames)
}

#[derive(Debug)]
pub struct JobReport(pub Value);

impl std::fmt::Display for JobReport {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(self.0["detail"].as_str().unwrap_or("Flow job stopped"))
    }
}
impl std::error::Error for JobReport {}

pub fn worker_lost(input: &Value) -> JobReport {
    let mut report = json!({"code":"worker_response_lost","detail":"worker response lost, check status before proceeding","retry":false});
    if let Some(id) = input["id"].as_str() {
        report["id"] = json!(id);
        report["command"] = json!(format!("gflow-rs status {id}"));
    }
    JobReport(report)
}

pub fn stopped(mut report: Value, mut diag: Value, error: &anyhow::Error) -> JobReport {
    if report["state"] == "preparing" {
        report["state"] = json!("stopped_before_submit");
    } else if diag["phase"] == "publish"
        || diag["phase"] == "download" && diag["evidence"] == "identified"
    {
        report["state"] = json!("delivery_failed");
        report["submitted"] = json!(true);
        report["next"] = json!("recover");
        if let Some(failure) = error.downcast_ref::<JobReport>() {
            for field in ["files", "delivered", "missing_ids"] {
                report[field] = failure.0[field].clone();
            }
        }
        if let Some(files) = diag.as_object_mut().and_then(|d| d.remove("saved_files"))
            && let Some(saved) = files.as_array()
        {
            report["delivered"] = json!(saved.len());
            report["missing_ids"] = json!(
                diag["media_ids"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|id| !saved.iter().any(|file| file["media_id"] == **id))
                    .collect::<Vec<_>>()
            );
            report["files"] = files;
        }
    } else if diag["response"]["refused"] == true {
        report["state"] = json!("refused");
    }
    let detail = format!("{error:#}");
    if security_stop(&detail) {
        report["code"] = json!("flow_security_warning");
        report["next"] = json!("inspect_flow");
    } else if let Some(
        reason @ ("model_access_denied"
        | "model_daily_quota"
        | "permission_denied"
        | "quota_exceeded"),
    ) = diag["response"]["reason"].as_str()
    {
        report["reason"] = json!(reason);
    }
    report["retry"] = json!(false);
    report["diagnostics"] = diag;
    report["detail"] = json!(detail);
    JobReport(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    const DENIED: &str = r#"[["wrb.fr","ogiZ0b",null,null,null,[7,null,[["type.googleapis.com/google.rpc.ErrorInfo",["PUBLIC_ERROR_UNUSUAL_ACTIVITY"]]]],"generic"]]"#;

    #[test]
    fn only_a_matching_submit_can_be_identified_as_refused() {
        for (rpc, http, tracked, prior, expected) in [
            ("ogiZ0b", 200, true, false, true),
            ("Z9cAtf", 200, true, false, true),
            ("iFxMud", 200, true, false, false),
            ("YhhmEf", 200, true, false, false),
            ("ogiZ0b", 200, true, true, false),
            ("ogiZ0b", 200, false, false, false),
            ("ogiZ0b", 500, true, false, false),
        ] {
            let text = DENIED.replace("ogiZ0b", rpc);
            let mut diag = Value::Null;
            let error =
                inspect(&text, http, tracked.then_some(rpc), false, prior, &mut diag).unwrap_err();
            assert!(security_stop(&error.to_string()));
            assert_eq!(diag["refused"], expected, "{diag}");
            assert_eq!(diag["rpc"], rpc);
            assert_eq!(diag["http_status"], http);
            assert_eq!(diag["rpc_status"], 7);
        }
    }

    #[test]
    fn mixed_replies_stop_without_leaking_data_or_claiming_refusal() {
        let ok = r#"[["wrb.fr","Z9cAtf","[\"PRIVATE_PROMPT PUBLIC_ERROR_UNUSUAL_ACTIVITY\"]"]]"#;
        let mut diag = Value::Null;
        assert!(inspect(ok, 200, Some("Z9cAtf"), false, false, &mut diag).is_ok());
        let error = inspect(
            &format!("{ok}\n{DENIED}"),
            200,
            Some("ogiZ0b"),
            false,
            false,
            &mut diag,
        )
        .unwrap_err();
        assert!(security_stop(&error.to_string()));
        assert_eq!(diag["refused"], false);
        assert!(!diag.to_string().contains("PRIVATE_PROMPT"));
        let other = DENIED.replace("ogiZ0b", "private_unknown_call");
        assert!(inspect(&other, 200, None, false, false, &mut diag).is_err());
        assert_eq!(diag["refused"], false);
        assert!(!diag.to_string().contains("private_unknown_call"));
        assert!(
            inspect(
                "PUBLIC_ERROR_UNUSUAL_ACTIVITY",
                200,
                None,
                false,
                false,
                &mut diag
            )
            .is_err()
        );
        assert_eq!(diag["refused"], false);
    }

    #[test]
    fn ambiguous_warning_keeps_status_uncertain_through_worker_and_cli() {
        for (rpc, expected) in [
            ("ogiZ0b", "refused"),
            ("iFxMud", "submission_uncertain"),
            ("jwpduf", "submission_uncertain"),
        ] {
            let mut diagnostics = json!({});
            let err = inspect(
                &DENIED.replace("ogiZ0b", rpc),
                200,
                Some(rpc),
                false,
                false,
                &mut diagnostics["response"],
            )
            .unwrap_err();
            let report = stopped(json!({"state":"submission_uncertain"}), diagnostics, &err);
            assert_eq!(report.0["code"], "flow_security_warning");
            let worker = response(Err(report.into()));
            let output = response(Err(JobReport(worker.clone()).into()));
            assert_eq!(output, worker);
            assert_eq!(output["code"], "flow_security_warning");
            assert_eq!(output["state"], expected);
            assert_eq!(output["retry"], false);
        }
    }

    #[test]
    fn delivery_errors_keep_the_recovery_action_across_worker_and_cli() {
        for phase in ["download", "publish"] {
            let report = stopped(
                json!({"state":"submission_uncertain"}),
                json!({"phase":phase,"evidence":"identified"}),
                &anyhow::anyhow!("write failed"),
            );
            let worker = response(Err(report.into()));
            let output = response(Err(JobReport(worker).into()));
            assert_eq!(output["code"], "delivery_failed");
            assert_eq!(output["next"], "recover");
            assert_eq!(output["retry"], false);
        }
    }

    #[test]
    fn warning_in_status_payload_or_another_frame_cannot_confirm_a_refusal() {
        let mut diag = Value::Null;
        let payload = r#"[["wrb.fr","iFxMud","[\"PUBLIC_ERROR_UNUSUAL_ACTIVITY\"]"]]"#;
        let err = inspect(payload, 200, Some("iFxMud"), false, false, &mut diag).unwrap_err();
        assert!(security_stop(&err.to_string()));
        assert_eq!(diag["refused"], false);
        for (code, reason) in [
            ("PUBLIC_ERROR_MODEL_ACCESS_DENIED", "model_access_denied"),
            (
                "PUBLIC_ERROR_PER_MODEL_DAILY_QUOTA_REACHED_UPGRADEABLE",
                "model_daily_quota",
            ),
        ] {
            let error = inspect(
                &DENIED.replace(UNUSUAL, code),
                200,
                Some("ogiZ0b"),
                false,
                false,
                &mut diag,
            )
            .unwrap_err();
            assert!(!security_stop(&error.to_string()));
            assert_eq!(diag["reason"], reason);
            assert_eq!(diag["refused"], true);
        }
        let status = r#"[["wrb.fr","iFxMud","[1]"]]"#;
        let mut malformed = Value::Null;
        let frames = inspect(
            &format!("{status}\n[broken"),
            200,
            None,
            false,
            true,
            &mut malformed,
        )
        .unwrap();
        assert_eq!(frames.len(), 1);
        assert_eq!(malformed["reason"], "malformed_response");
        let failure = r#"[["wrb.fr","iFxMud",null,null,null,[8,null,[]]]]"#;
        let frames = inspect(
            &format!("{status}\n{failure}"),
            200,
            Some("iFxMud"),
            false,
            true,
            &mut diag,
        )
        .unwrap();
        assert_eq!(frames.len(), 1);
        assert_eq!(diag["reason"], "quota_exceeded");
        for text in [format!("{status}\n{DENIED}"), format!("{DENIED}\n{status}")] {
            let err = inspect(&text, 200, Some("ogiZ0b"), false, false, &mut diag).unwrap_err();
            assert!(security_stop(&err.to_string()));
            assert_eq!(diag["refused"], false);
        }
    }
}
