use super::*;
use serde::Serialize;

#[derive(Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Phase {
    #[default]
    Ready,
    Dispatching,
    Submitting,
    SubmissionUncertain,
    DeliveryFailed,
    CancelRequested,
    Paused,
    Cancelled,
    Blocked,
    Complete,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Row {
    pub id: Uuid,
    pub mode: String,
    pub max_credits: u32,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Queue {
    pub id: Uuid,
    pub fingerprint: String,
    pub jobs: Vec<Row>,
    pub max_credits: u32,
    pub reserved_credits: u32,
    #[serde(skip)]
    pub completed: usize,
    #[serde(skip)]
    pub state: Phase,
}

impl Queue {
    pub fn report(&self) -> Value {
        let active = matches!(
            self.state,
            Phase::Dispatching
                | Phase::Submitting
                | Phase::SubmissionUncertain
                | Phase::DeliveryFailed
                | Phase::CancelRequested
                | Phase::Blocked
        );
        let mut jobs = Vec::new();
        for (i, row) in self.jobs.iter().enumerate() {
            let state = if i < self.completed {
                "complete"
            } else if active && i == self.completed {
                match self.state {
                    Phase::DeliveryFailed => "delivery_failed",
                    Phase::Blocked => "blocked",
                    Phase::SubmissionUncertain => "submission_uncertain",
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
        json!({"id":self.id, "state":self.state, "completed":self.completed,
               "jobs":jobs, "total":jobs.len(), "max_credits":self.max_credits,
               "reserved_credits":self.reserved_credits, "retry":false})
    }

    pub fn stop(&self, detail: &str) -> anyhow::Error {
        let mut value = self.report();
        value["detail"] = json!(detail);
        diagnostics::JobReport(value).into()
    }

    pub fn cancel(&mut self) {
        use Phase::*;
        self.state = match self.state {
            Ready | Paused | Dispatching | Blocked | DeliveryFailed => Cancelled,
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
                Submitting | CancelRequested | SubmissionUncertain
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
        let state = report
            .filter(|v| v["id"] == row.id.to_string())
            .and_then(|v| v["state"].as_str());
        if state == Some("delivery_failed")
            && matches!(
                self.state,
                Phase::Submitting | Phase::SubmissionUncertain | Phase::CancelRequested
            )
        {
            self.state = Phase::DeliveryFailed;
            return Ok(false);
        }
        let complete = state == Some("complete");
        self.settle(complete)?;
        Ok(complete)
    }

    pub fn resume(&mut self) -> Result<()> {
        match self.state {
            Phase::Dispatching => self.state = Phase::Blocked,
            Phase::Submitting | Phase::SubmissionUncertain | Phase::CancelRequested => {
                let row = self
                    .jobs
                    .get(self.completed)
                    .context("invalid batch checkpoint")?;
                check_claim(row.id, Some(self.id))?;
                let id = row.id.to_string();
                let report = crate::run(&["status", &id], Value::Null);
                self.settle_report(report.as_ref().ok())?;
            }
            Phase::Paused => self.state = Phase::Ready,
            Phase::Ready
            | Phase::Complete
            | Phase::Cancelled
            | Phase::Blocked
            | Phase::DeliveryFailed => {}
        }
        Ok(())
    }

    pub fn claim(&mut self, paused: bool) -> Result<Option<usize>> {
        match self.state {
            Phase::Complete | Phase::Cancelled => Ok(None),
            Phase::Ready if paused => {
                self.state = Phase::Paused;
                Ok(None)
            }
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
        queue.claim(false)?;
        queue.before_submit(id)?;
        assert!(!queue.settle_report(Some(&json!({"state":"delivery_failed","id":id})))?);
        queue.resume()?;
        assert_eq!(queue.report()["jobs"][0]["state"], "delivery_failed");
        assert!(queue.claim(false).is_err());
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
            assert_eq!(queue.claim(false)?, Some(0));
            assert!(queue.settle(true).is_err());
            queue.before_submit(queue.jobs[0].id)?;
            queue.settle(true)?;
            assert_eq!(queue.claim(false)?, Some(1));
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
            assert_eq!(queue.claim(false)?, None);
            assert_eq!(queue.completed, if committed { 2 } else { 1 });
            assert_eq!(queue.report()["jobs"][2]["state"], "cancelled");
        }
        Ok(())
    }
}
