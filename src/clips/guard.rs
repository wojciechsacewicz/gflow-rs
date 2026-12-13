use super::{Operation, Request};
use crate::{Uuid, Value, diagnostics};
use std::sync::{Arc, OnceLock};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Aspect {
    Portrait,
    Landscape,
}

impl Aspect {
    pub fn ratio(self) -> &'static str {
        match self {
            Self::Portrait => "9:16",
            Self::Landscape => "16:9",
        }
    }
}

pub(super) type Release = Arc<OnceLock<Aspect>>;

#[derive(Clone)]
pub(super) struct Guard {
    project: Uuid,
    media: Uuid,
    operation: Operation,
    expected: Option<Uuid>,
    released: Release,
}

impl Guard {
    pub fn locked(request: &Request, operation: Operation) -> Self {
        Self {
            project: request.project,
            media: request.media_id,
            operation,
            expected: None,
            released: Release::default(),
        }
    }

    pub fn authorize(&mut self, workflow: Uuid) -> Release {
        self.expected = Some(workflow);
        self.released.clone()
    }

    pub fn allows(&self, request: &Value) -> bool {
        self.review(request).is_some()
    }

    fn review(&self, request: &Value) -> Option<()> {
        if request["method"] != "POST" {
            return None;
        }
        let url = request["url"].as_str()?;
        let body = request["postData"].as_str()?;
        let mut data = form_urlencoded::parse(body.as_bytes()).filter(|(k, _)| k == "f.req");
        let frames: Value = serde_json::from_str(&data.next()?.1).ok()?;
        if data.next().is_some() || frames.as_array()?.len() != 1 {
            return None;
        }
        let frames = frames[0].as_array()?;
        if frames.is_empty() {
            return None;
        }
        let mut approved = None;
        for frame in frames {
            let rpc = frame[0].as_str()?;
            if rpc == self.operation.rpc() {
                if approved.is_some() {
                    return None;
                }
                let inner: Value = serde_json::from_str(frame[1].as_str()?).ok()?;
                approved = Some(self.inspect_entry(&inner)?);
            } else if rpc == "rqZuUc" {
                let scene: Value = serde_json::from_str(frame[1].as_str()?).ok()?;
                if !matches!(self.operation, Operation::Extend(_))
                    || self.expected.is_none()
                    || scene[0] != format!("projects/{}", self.project)
                    || scene[1].as_array()?.len() != 1
                    || scene[1][0] != self.media.to_string()
                {
                    return None;
                }
            } else if diagnostics::operation(rpc).is_some_and(|op| op.ends_with("_submit"))
                || matches!(rpc, "p0UkFb" | "SPrCad" | "b7qELb")
            {
                return None;
            }
        }
        let query = url.split_once('?').map_or("", |(_, q)| q);
        for (_, ids) in form_urlencoded::parse(query.as_bytes()).filter(|(k, _)| k == "rpcids") {
            if ids
                .split(',')
                .any(|rpc| !frames.iter().any(|frame| frame[0] == rpc))
            {
                return None;
            }
        }
        if let Some(aspect) = approved {
            self.released.set(aspect).ok()?;
        }
        Some(())
    }

    fn inspect_entry(&self, inner: &Value) -> Option<Aspect> {
        if inner[0].as_array()?.len() != 1 {
            return None;
        }
        let entry = &inner[0][0];
        if entry[0][1] != self.expected?.to_string()
            || (!entry[8].is_null() && !entry[8].as_array()?.is_empty())
            || (!inner[1][5].is_null() && inner[1][5] != self.project.to_string())
        {
            return None;
        }
        let model = entry[2].as_str()?;
        let key = match self.operation {
            Operation::Edit => "macaron_cookie_edit".to_owned(),
            Operation::Extend(duration) => format!("macaron_cookie_extend_{duration}s"),
        };
        if model != key && !model.strip_prefix(&key)?.starts_with('_') {
            return None;
        }
        match entry[3].as_u64()? {
            1 => Some(Aspect::Portrait),
            2 => Some(Aspect::Landscape),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;
    #[test]
    fn only_a_single_matching_target_can_be_released() {
        let request = Request {
            project: Uuid::new_v4(),
            media_id: Uuid::new_v4(),
            prompt: "pan".into(),
            duration: Some(4),
            max_credits: 5,
            id: Some(Uuid::new_v4()),
        };
        let workflow = Uuid::new_v4();
        for (action, key, wrong) in [
            (
                Operation::Extend(4),
                "macaron_cookie_extend_4s",
                "macaron_cookie_edit",
            ),
            (
                Operation::Edit,
                "macaron_cookie_edit",
                "macaron_cookie_extend_4s",
            ),
        ] {
            let mut gate = Guard::locked(&request, action);
            let message = |id: Uuid, model: &str, repeat: bool| {
                let frame = json!([
                    action.rpc(),
                    json!([[[[null, id], null, model, 2]]]).to_string(),
                    null,
                    "generic"
                ]);
                let frames = if repeat {
                    json!([[frame, frame]])
                } else {
                    json!([[frame]])
                };
                let body = form_urlencoded::Serializer::new(String::new())
                    .append_pair("f.req", &frames.to_string())
                    .finish();
                json!({"method":"POST","url":format!("https://flow.google.com/_/Flow/data/batchexecute?rpcids={}",action.rpc()),"postData":body})
            };
            let valid = message(workflow, key, false);
            assert!(!gate.allows(&valid));
            let release = gate.authorize(workflow);
            for msg in [
                message(request.media_id, key, false),
                message(workflow, key, true),
                message(workflow, "macaron_cookie_extend_5s", false),
                message(workflow, wrong, false),
            ] {
                assert!(!gate.allows(&msg));
            }
            assert_eq!(release.get(), None);
            assert!(gate.allows(&valid));
            assert_eq!(release.get(), Some(&Aspect::Landscape));
            assert!(!gate.allows(&valid));
        }
    }
}
