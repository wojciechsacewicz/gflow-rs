use super::*;
use serde::Serialize;

#[derive(Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Phase {
    #[default]
    #[serde(alias = "paused")]
    Ready,
    Dispatching,
    Submitting,
    SubmissionUncertain,
    DeliveryFailed,
    Partial,
    CancelRequested,
    Cancelled,
    Blocked,
    Refused,
    Complete,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Row {
    pub id: Uuid,
    pub mode: String,
    #[serde(default)]
    pub count: Option<u8>,
    #[serde(default)]
    pub project: Option<Uuid>,
    pub max_credits: u32,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Queue {
    pub id: Uuid,
    pub fingerprint: String,
    #[serde(default)]
    pub digests: Option<Vec<Vec<String>>>,
    #[serde(default)]
    pub project: Option<Uuid>,
    pub jobs: Vec<Row>,
    pub max_credits: u32,
    pub reserved_credits: u32,
    #[serde(skip)]
    pub completed: usize,
    #[serde(skip)]
    pub state: Phase,
    #[serde(skip)]
    pub accepted: Vec<Uuid>,
}

impl Queue {
    pub fn available(&self) -> Result<()> {
        for (i, row) in self.jobs.iter().enumerate().skip(self.completed) {
            available(row.id, Some(self.id)).with_context(|| format!("batch row {}.id", i + 1))?;
        }
        Ok(())
    }

    pub fn report(&self) -> Value {
        self.report_for(None)
    }
    pub fn report_for(&self, filter: Option<Uuid>) -> Value {
        let active = matches!(
            self.state,
            Phase::Dispatching
                | Phase::Submitting
                | Phase::SubmissionUncertain
                | Phase::Partial
                | Phase::DeliveryFailed
                | Phase::CancelRequested
                | Phase::Blocked
                | Phase::Refused
        );
        let stopped = if self.state == Phase::Cancelled {
            self.jobs.get(self.completed).and_then(|row| {
                check_claim(row.id, Some(self.id)).ok()?;
                let r = receipt(row.id).ok()??;
                match r["state"].as_str()? {
                    "partial" => Some("partial"),
                    "delivery_failed" => Some("delivery_failed"),
                    "refused" => Some("refused"),
                    "complete" => Some("complete"),
                    _ => None,
                }
            })
        } else {
            None
        };
        let accepted: HashSet<_> = self.accepted.iter().copied().collect();
        let mut jobs = Vec::new();
        for (i, row) in self.jobs.iter().enumerate() {
            if filter.is_some_and(|id| id != row.id) {
                continue;
            }
            let state = if accepted.contains(&row.id) {
                "partial_accepted"
            } else if i < self.completed {
                "complete"
            } else if let Some(state) = stopped
                && i == self.completed
            {
                state
            } else if active && i == self.completed {
                match self.state {
                    Phase::Partial => "partial",
                    Phase::DeliveryFailed => "delivery_failed",
                    Phase::Blocked => "blocked",
                    Phase::Refused => "refused",
                    Phase::SubmissionUncertain => "submission_uncertain",
                    Phase::CancelRequested if !super::active(row.id).unwrap_or(false) => {
                        "submission_uncertain"
                    }
                    Phase::Dispatching => "dispatching",
                    _ => "submitting",
                }
            } else if matches!(self.state, Phase::Cancelled | Phase::CancelRequested) {
                "cancelled"
            } else {
                "queued"
            };
            jobs.push(
                json!({"id":row.id,"mode":row.mode,"max_credits":row.max_credits,"state":state}),
            );
        }
        json!({"id":self.id,"current_job":self.jobs.get(self.completed).map(|row|row.id),"default_project":self.project.filter(|v|!v.is_nil()), "state":self.state, "completed":self.completed,
               "jobs":jobs, "total":self.jobs.len(), "max_credits":self.max_credits,
               "reserved_credits":self.reserved_credits, "retry":false})
    }

    pub fn stop(&self, detail: &str) -> anyhow::Error {
        let mut value = self.report();
        if self.state == Phase::DeliveryFailed {
            value["next"] = json!("recover");
        }
        if self.state == Phase::Partial {
            value["next"] = json!("accept_partial_or_cancel");
        }
        value["detail"] = json!(detail);
        diagnostics::JobReport(value).into()
    }

    pub fn cancel(&mut self) {
        use Phase::*;
        self.state = match self.state {
            Ready | Dispatching | Blocked | Refused | Partial | DeliveryFailed => Cancelled,
            Submitting | SubmissionUncertain => CancelRequested,
            other => other,
        };
    }

    pub fn before_submit(&mut self, id: Uuid) -> Result<()> {
        ensure!(
            self.state == Phase::Dispatching
                && self
                    .jobs
                    .get(self.completed)
                    .is_some_and(|job| job.id == id),
            "batch cancelled or no longer active"
        );
        self.state = Phase::Submitting;
        Ok(())
    }

    pub fn settle(&mut self, complete: bool) -> Result<()> {
        use Phase::*;
        if !complete {
            self.state = match self.state {
                Cancelled | CancelRequested => self.state,
                Dispatching => Blocked,
                Submitting | SubmissionUncertain => SubmissionUncertain,
                _ => bail!("no current batch row"),
            };
            return Ok(());
        }
        ensure!(
            matches!(
                self.state,
                Submitting | CancelRequested | SubmissionUncertain | DeliveryFailed | Partial
            ),
            "batch row never reached submission"
        );
        self.completed += 1;
        self.state = if self.completed == self.jobs.len() {
            Phase::Complete
        } else if self.state == Phase::CancelRequested {
            Phase::Cancelled
        } else {
            Phase::Ready
        };
        Ok(())
    }

    pub fn settle_report(&mut self, report: Option<&Value>) -> Result<bool> {
        let row = self
            .jobs
            .get(self.completed)
            .context("invalid batch checkpoint")?;
        if report.is_some_and(|v| {
            v["status_write_failed"] == true
                && v["id"] == row.id.to_string()
                && matches!(
                    v["state"].as_str(),
                    Some("complete" | "partial" | "delivery_failed")
                )
        }) {
            self.state = if self.state == Phase::CancelRequested {
                Phase::Cancelled
            } else {
                Phase::DeliveryFailed
            };
            return Ok(false);
        }
        let state = report
            .filter(|v| v["id"] == row.id.to_string())
            .and_then(|v| {
                if v["catalog_damaged"] == true {
                    Some("delivery_failed")
                } else {
                    v["state"].as_str()
                }
            });
        if matches!(state, Some("delivery_failed" | "partial" | "refused"))
            && matches!(
                self.state,
                Phase::Submitting | Phase::SubmissionUncertain | Phase::CancelRequested
            )
        {
            self.state = match (self.state, state) {
                (Phase::CancelRequested, _) => Phase::Cancelled,
                (_, Some("partial")) => Phase::Partial,
                (_, Some("refused")) => Phase::Refused,
                _ => Phase::DeliveryFailed,
            };
            return Ok(false);
        }
        let complete = state == Some("complete");
        self.settle(complete)?;
        Ok(complete)
    }

    pub fn verify_delivery(&self, report: &Value) -> Result<()> {
        let row = self.jobs.get(self.completed).context("no current row")?;
        catalog::verify_delivery(
            row.id,
            report,
            &row.mode,
            row.project.or(self.project),
            row.count,
        ).map_err(|error|anyhow::Error::from(diagnostics::JobReport(json!({"id":row.id,"batch_id":self.id,"code":"delivery_verification_failed","detail":format!("could not verify delivery: {error:#}"),"next":"recover","command":"gflow-rs recover","stdin":{"id":row.id},"retry":false}))))
    }

    pub fn resume(&mut self) -> Result<()> {
        match self.state {
            Phase::Ready if Store::owner(self.jobs[self.completed].id)? == Some(self.id) => {
                self.state = Phase::Blocked
            }
            Phase::Dispatching => self.state = Phase::Blocked,
            Phase::Submitting | Phase::SubmissionUncertain | Phase::CancelRequested => {
                let row = self
                    .jobs
                    .get(self.completed)
                    .context("invalid batch checkpoint")?;
                check_claim(row.id, Some(self.id))?;
                let report = receipt(row.id)?;
                if self.state == Phase::CancelRequested
                    && report.as_ref().is_some_and(|r| {
                        r["id"] == row.id.to_string()
                            && r["state"] == "preparing"
                            && r["submitted"] == false
                    })
                    && !active(row.id)?
                {
                    self.state = Phase::Cancelled;
                    return Ok(());
                }
                if let Some(value) = report.as_ref().filter(|v| v["state"] == "complete") {
                    self.verify_delivery(value)?;
                }
                self.settle_report(report.as_ref())?;
            }
            Phase::DeliveryFailed | Phase::Partial => {
                let id = self.jobs[self.completed].id;
                if let Some(report) = receipt(id)?
                    && (report["recovered"] == true
                        || self.state == Phase::Partial && report["state"] == "delivery_failed")
                {
                    check_claim(id, Some(self.id))?;
                    if report["state"] == "complete" {
                        self.verify_delivery(&report)?;
                        self.settle(true)?;
                    } else if report["state"] == "partial" {
                        self.state = Phase::Partial;
                    } else if report["state"] == "delivery_failed" {
                        self.state = Phase::DeliveryFailed;
                    }
                }
            }
            Phase::Ready | Phase::Complete | Phase::Cancelled | Phase::Blocked | Phase::Refused => {
            }
        }
        Ok(())
    }

    pub fn claim(&mut self) -> Result<Option<usize>> {
        match self.state {
            Phase::Complete | Phase::Cancelled => Ok(None),
            Phase::Ready if self.completed < self.jobs.len() => {
                self.state = Phase::Dispatching;
                Ok(Some(self.completed))
            }
            _ => bail!("batch cannot dispatch from its current state"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_delivery_stops_the_queue_without_resubmitting() -> Result<()> {
        let id = Uuid::new_v4();
        let mut queue = Manifest::parse(json!({
            "jobs":[{"id":id,"project":Uuid::new_v4(),"mode":"image","prompt":"still life"}],
            "id":Uuid::new_v4(),"max_credits":0
        }))?
        .queue;
        queue.claim()?;
        queue.before_submit(id)?;
        assert!(!queue.settle_report(Some(
            &json!({"state":"complete","status_write_failed":true,"id":id})
        ))?);
        assert_eq!(queue.completed, 0);
        assert_eq!(queue.report()["state"], "delivery_failed");
        queue.state = Phase::Submitting;
        assert!(!queue.settle_report(Some(&json!({"state":"delivery_failed","id":id})))?);
        queue.resume()?;
        assert_eq!(queue.report()["jobs"][0]["state"], "delivery_failed");
        assert!(queue.claim().is_err());
        for state in ["delivery_failed", "partial", "refused"] {
            queue.state = Phase::Submitting;
            queue.cancel();
            queue.settle_report(Some(&json!({"state":state,"id":id})))?;
            queue.resume()?;
            assert_eq!(queue.claim()?, None);
            assert!(queue.report()["state"] == "cancelled");
        }
        Ok(())
    }

    #[test]
    fn cancellation_is_serialized_with_the_pre_click_checkpoint() -> Result<()> {
        for (committed, interrupted) in [(false, false), (true, false), (true, true)] {
            let jobs: Vec<_> = (0..3)
                .map(|_| {
                    json!({
                        "id":Uuid::new_v4(),"project":Uuid::new_v4(),
                        "mode":"image","prompt":"still life"
                    })
                })
                .collect();
            let mut queue = Manifest::parse(json!({
                "jobs":jobs,"id":Uuid::new_v4(),"max_credits":0
            }))?
            .queue;
            assert_eq!(queue.claim()?, Some(0));
            assert!(queue.settle(true).is_err());
            queue.before_submit(queue.jobs[0].id)?;
            queue.settle(true)?;
            assert_eq!(queue.claim()?, Some(1));
            if committed {
                queue.before_submit(queue.jobs[1].id)?;
                if interrupted {
                    queue.settle(false)?;
                }
            }
            queue.cancel();
            if committed {
                assert_eq!(queue.report()["state"], "cancel_requested");
                queue.settle(true)?;
            } else {
                assert!(queue.before_submit(queue.jobs[1].id).is_err());
            }
            assert_eq!(queue.claim()?, None);
            assert_eq!(queue.completed, if committed { 2 } else { 1 });
            assert_eq!(queue.report()["jobs"][2]["state"], "cancelled");
        }
        Ok(())
    }
}
