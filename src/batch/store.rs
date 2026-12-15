use super::*;

pub(super) struct Store(PathBuf);

impl Store {
    pub fn open(id: Uuid, create: bool) -> Result<Self> {
        let root = home()?;
        ensure!(crate::platform::private(&root)?, "private home required");
        let dir = root.join("batches").join(id.to_string());
        if create {
            Self::update_index(|| {
                crate::platform::directory().recursive(true).create(&dir)?;
                Ok(())
            })?;
        }
        ensure!(dir.is_dir(), "batch not found");
        Ok(Self(dir))
    }

    fn lock(&self, name: &str) -> Result<fs::File> {
        Ok(crate::platform::file()
            .create(true)
            .write(true)
            .truncate(false)
            .open(self.0.join(name))?)
    }

    pub fn runner(&self) -> Result<fs::File> {
        let handle = self.lock("runner")?;
        handle.try_lock().context("batch already running")?;
        Ok(handle)
    }

    pub fn active(&self) -> Result<bool> {
        match self.lock("runner")?.try_lock() {
            Ok(()) => Ok(false),
            Err(fs::TryLockError::WouldBlock) => Ok(true),
            Err(e) => Err(e.into()),
        }
    }

    pub fn index_lock() -> Result<fs::File> {
        let file = platform::file()
            .create(true)
            .truncate(false)
            .write(true)
            .open(home()?.join("batch-index.lock"))?;
        file.lock()?;
        Ok(file)
    }

    fn stamp(root: &std::path::Path) -> Result<[u8; 16]> {
        Ok(root
            .metadata()?
            .modified()?
            .duration_since(std::time::UNIX_EPOCH)?
            .as_nanos()
            .to_le_bytes())
    }

    fn indexed(root: &std::path::Path) -> Result<bool> {
        if !root.is_dir() {
            return Ok(false);
        }
        let stamp = Self::stamp(root)?;
        Ok(fs::read(root.join("indexed-v3")).is_ok_and(|bytes| bytes == stamp))
    }

    fn mark(root: &std::path::Path) -> Result<()> {
        let mut file = platform::file()
            .write(true)
            .truncate(true)
            .create(true)
            .open(root.join("indexed-v3"))?;
        file.write_all(&Self::stamp(root)?)?;
        file.sync_all()?;
        platform::sync_dir(root)?;
        Ok(())
    }

    fn update_index(update: impl FnOnce() -> Result<()>) -> Result<()> {
        let _index = Self::index_lock()?;
        let root = home()?.join("batches");
        let known = !root.exists() || Self::indexed(&root)?;
        update()?;
        if known {
            Self::mark(&root)?;
        }
        Ok(())
    }

    pub fn migrate() -> Result<()> {
        let root = home()?.join("batches");
        if !root.is_dir() {
            return Ok(());
        }
        let _index = Self::index_lock()?;
        if Self::indexed(&root)? {
            return Ok(());
        }
        let mut rows = std::collections::BTreeMap::<Uuid, Vec<Uuid>>::new();
        let mut cancelled_rows = std::collections::BTreeMap::new();
        let mut damaged = None;
        let mut indexed = HashSet::new();
        for entry in fs::read_dir(&root)? {
            let entry = entry?;
            if let Some(row) = entry
                .file_name()
                .to_str()
                .and_then(|s| s.strip_suffix(".queued"))
                .and_then(|s| Uuid::parse_str(s).ok())
            {
                indexed.insert(row);
                continue;
            }
            let Ok(id) = Uuid::parse_str(&entry.file_name().to_string_lossy()) else {
                continue;
            };
            if !entry.file_type()?.is_dir() || !entry.path().join("queue.json").try_exists()? {
                continue;
            }
            let store = Self(entry.path());
            let queue = match store.metadata() {
                Ok(q) if q.id == id => q,
                _ => {
                    damaged = Some(id);
                    continue;
                }
            };
            let cancelled = matches!(
                store.checkpoint(),
                Ok((_, Phase::Cancelled | Phase::CancelRequested, _))
            );
            for row in queue.jobs {
                if cancelled && Self::owner(row.id)? != Some(id) {
                    cancelled_rows.insert(row.id, id);
                    continue;
                }
                rows.entry(row.id).or_default().push(id);
            }
        }
        for (row, mut owners) in rows {
            indexed.remove(&row);
            if let Some(claim) = Self::owner(row)? {
                owners.push(claim);
            }
            owners.sort_unstable();
            owners.dedup();
            let bytes = owners
                .iter()
                .flat_map(|id| *id.as_bytes())
                .collect::<Vec<_>>();
            let path = Self::claim_path(row)?.with_extension("queued");
            if fs::read(&path).ok().as_ref() != Some(&bytes) {
                let temp = root.join("migration.pending");
                let mut file = platform::file()
                    .create(true)
                    .write(true)
                    .truncate(true)
                    .open(&temp)?;
                file.write_all(&bytes)?;
                file.sync_all()?;
                drop(file);
                fs::rename(temp, path)?;
            }
        }
        if let Some(id) = damaged {
            bail!(
                "cannot reserve IDs until damaged batch {id} is repaired. Restore batches/{id}/queue.json from backup. Status and cancellation remain available"
            )
        }
        for row in indexed {
            if Self::owner(row)?.is_none() {
                let path = Self::claim_path(row)?.with_extension("queued");
                if let Some(owner) = cancelled_rows.get(&row)
                    && fs::read(&path)? == owner.as_bytes()
                {
                    fs::rename(&path, path.with_extension("cancelled"))?;
                } else {
                    fs::remove_file(path)?;
                }
            }
        }
        Self::mark(&root)
    }

    fn index_rows(&self, queue: &Queue) -> Result<()> {
        let root = self.0.parent().unwrap();
        for group in queue.jobs.chunks(512) {
            let temp = self.0.join(format!("{}.pending", Uuid::new_v4()));
            let mut file = platform::file().create_new(true).write(true).open(&temp)?;
            let indexed = (|| -> Result<()> {
                file.write_all(queue.id.as_bytes())?;
                file.sync_all()?;
                drop(file);
                for row in group {
                    let path = root.join(format!("{}.queued", row.id));
                    fs::hard_link(&temp, path).context("could not reserve batch row")?;
                }
                Ok(())
            })();
            let _ = fs::remove_file(temp);
            indexed?;
        }
        platform::sync_dir(root)?;
        Ok(())
    }

    fn restore_manifest(&self, q: &mut Queue) -> Result<()> {
        let mut previous = self.metadata()?;
        ensure!(
            previous.id == q.id
                && previous.fingerprint == q.fingerprint
                && previous.max_credits == q.max_credits
                && previous.reserved_credits == q.reserved_credits,
            "batch manifest changed"
        );

        ensure!(
            previous.jobs.len() == q.jobs.len(),
            "batch row count changed"
        );
        for (saved, row) in previous.jobs.iter_mut().zip(&q.jobs) {
            ensure!(
                saved.id == row.id
                    && saved.mode == row.mode
                    && saved.max_credits == row.max_credits
                    && saved
                        .count
                        .is_none_or(|_| saved.count == row.count && saved.project == row.project),
                "batch row changed"
            );
            saved.count = row.count;
            saved.project = row.project;
        }
        *q = previous;
        Ok(())
    }

    pub fn load_plan(q: &mut Queue) -> Result<()> {
        if home()?
            .join("batches")
            .join(q.id.to_string())
            .join("queue.json")
            .try_exists()?
        {
            let store = Self::open(q.id, false)?;
            store.restore_manifest(q)?;
            store.load(q)?;
            if !store.active()? {
                q.resume()?;
            }
            ensure!(
                matches!(q.state, Phase::Ready | Phase::Complete),
                "batch not ready, inspect batch status"
            );
        }
        Ok(())
    }

    pub(super) fn claim_path(job_id: Uuid) -> Result<PathBuf> {
        Ok(home()?.join("batches").join(format!("{job_id}.claim")))
    }

    pub fn reserve(batch_id: Uuid, job_id: Uuid) -> Result<()> {
        Self::update_index(|| {
            ensure!(
                Self::queued_owner(job_id)? == Some(batch_id),
                "missing or mismatched batch reservation"
            );
            let path = Self::claim_path(job_id)?;
            let tmp = path.with_extension(format!("{}.pending", Uuid::new_v4()));
            let mut file = crate::platform::file()
                .create_new(true)
                .write(true)
                .open(&tmp)?;
            let result = (|| -> Result<()> {
                file.write_all(batch_id.as_bytes())?;
                file.sync_all()?;
                drop(file);
                fs::hard_link(&tmp, &path).context("batch row already claimed")?;
                Ok(())
            })();
            let _ = fs::remove_file(tmp);
            result?;
            crate::platform::sync_dir(path.parent().unwrap())?;
            Ok(())
        })
    }

    pub fn queued_owner(job_id: Uuid) -> Result<Option<Uuid>> {
        let path = Self::claim_path(job_id)?.with_extension("queued");
        match fs::read(path) {
            Ok(raw) => {
                if raw.len() > 16 && raw.len().is_multiple_of(16) {
                    let ids = raw
                        .as_chunks::<16>()
                        .0
                        .iter()
                        .copied()
                        .map(Uuid::from_bytes)
                        .collect::<Vec<_>>();
                    bail!("job {job_id} reserved by conflicting batches {ids:?}")
                }
                let owner = Uuid::from_slice(&raw)?;
                let saved = home()?
                    .join("batches")
                    .join(owner.to_string())
                    .join("queue.json");
                Ok(saved.try_exists()?.then_some(owner))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn owner(job_id: Uuid) -> Result<Option<Uuid>> {
        match fs::read(Self::claim_path(job_id)?) {
            Ok(raw) => Ok(Some(Uuid::from_slice(&raw)?)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    pub fn change_project(&self, expected: Uuid, project: Uuid) -> Result<()> {
        let lock = self.lock("state.lock")?;
        lock.lock()?;
        self.ensure_dispatching()?;
        let mut q = self.metadata()?;
        ensure!(
            q.project == Some(expected) && expected.is_nil() != project.is_nil(),
            "batch project already resolved"
        );
        q.project = Some(project);
        self.save("queue.json", &q)
    }

    pub fn before_submit(&self, job_id: Uuid) -> Result<()> {
        let mut q = self.metadata()?;
        self.change(&mut q, false, |queue| {
            ensure!(self.active()?, "batch runner no longer active");
            queue.before_submit(job_id)
        })
    }

    fn save(&self, name: &str, data: &impl serde::Serialize) -> Result<()> {
        let tmp = self.0.join("pending");
        let mut file = crate::platform::file()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&tmp)?;
        file.write_all(&serde_json::to_vec(data)?)?;
        file.sync_all()?;
        fs::rename(tmp, self.0.join(name))?;
        crate::platform::sync_dir(&self.0)?;
        Ok(())
    }

    pub fn metadata(&self) -> Result<Queue> {
        Ok(serde_json::from_slice(
            &fs::read(self.0.join("queue.json")).context("batch not found")?,
        )?)
    }

    fn checkpoint(&self) -> Result<(usize, Phase, Vec<Uuid>)> {
        #[derive(Deserialize)]
        struct Checkpoint(usize, Phase, #[serde(default)] Vec<Uuid>);
        let Checkpoint(index, state, accepted) =
            serde_json::from_slice(&fs::read(self.0.join("checkpoint.json"))?)?;
        Ok((index, state, accepted))
    }

    pub fn ensure_dispatching(&self) -> Result<()> {
        ensure!(
            self.checkpoint()?.1 == Phase::Dispatching && self.active()?,
            "batch cancelled or no longer active"
        );
        Ok(())
    }

    fn load(&self, q: &mut Queue) -> Result<()> {
        (q.completed, q.state, q.accepted) = self.checkpoint()?;
        ensure!(
            q.completed <= q.jobs.len()
                && ((q.state == Phase::Complete) == (q.completed == q.jobs.len())),
            "invalid batch checkpoint"
        );
        if !q.accepted.is_empty() {
            let mut completed: HashSet<_> = q.jobs[..q.completed].iter().map(|r| r.id).collect();
            ensure!(
                q.accepted.iter().all(|id| completed.remove(id)),
                "invalid partial acceptance checkpoint"
            );
        }
        Ok(())
    }

    pub fn change<T>(
        &self,
        q: &mut Queue,
        init: bool,
        update: impl FnOnce(&mut Queue) -> Result<T>,
    ) -> Result<T> {
        let lock = self.lock("state.lock")?;
        lock.lock()?;
        let first = init && !self.0.join("queue.json").try_exists()?;
        if !first {
            if init {
                self.restore_manifest(q)?;
            }
            self.load(q)?;
        }
        let upgrade = init && !first && q.digests.is_none();
        let previous = q.state;
        let result = update(q)?;
        if init && !first && q.state == Phase::Ready {
            q.available()?;
        }
        let checkpoint = (q.completed, q.state, &q.accepted);
        if matches!(q.state, Phase::Cancelled | Phase::CancelRequested)
            && !matches!(previous, Phase::Cancelled | Phase::CancelRequested)
        {
            let _index = Self::index_lock()?;
            let marker = self.0.parent().unwrap().join("indexed-v3");
            platform::file()
                .create(true)
                .write(true)
                .truncate(true)
                .open(marker)?
                .sync_all()?;
            self.save("checkpoint.json", &checkpoint)?;
        } else {
            self.save("checkpoint.json", &checkpoint)?;
        }
        if upgrade && q.digests.is_some() {
            self.save("queue.json", q)?;
        }
        if first {
            Self::update_index(|| {
                q.available()?;
                let root = self.0.parent().unwrap();
                platform::file()
                    .create(true)
                    .write(true)
                    .truncate(true)
                    .open(root.join("indexed-v3"))?
                    .sync_all()?;
                self.index_rows(q)?;
                self.save("queue.json", q)
            })?;
        }
        Ok(result)
    }

    pub fn accept_partial(&self) -> Result<Value> {
        let _runner = self.runner()?;
        let mut q = self.metadata()?;
        self.change(&mut q, false, |q| {
            q.resume()?;
            ensure!(q.state == Phase::Partial, "no partial row to accept");
            let id = q.jobs[q.completed].id;
            check_claim(id, Some(q.id))?;
            let report = receipt(id)?.context("missing partial receipt")?;
            ensure!(report["state"] == "partial", "no partial receipt");
            q.verify_delivery(&report)?;
            q.accepted.push(id);
            q.settle(true)?;
            Ok(q.report())
        })
    }

    pub fn cancel(&self) -> Result<Value> {
        let mut q = self.metadata()?;
        self.change(&mut q, false, |q| {
            q.cancel();
            Ok(())
        })?;
        if q.state == Phase::CancelRequested {
            let outcome = self.change(&mut q, false, |q| {
                if q.state == Phase::CancelRequested
                    && !self.active()?
                    && !active(q.jobs[q.completed].id)?
                {
                    q.resume()?
                }
                Ok(())
            });
            if outcome.is_err() {
                let mut report = q.report();
                report["warning"] = json!("cancellation recorded, could not verify current row");
                return Ok(report);
            }
        }
        Ok(q.report())
    }

    pub fn recovered(&self, id: Uuid) -> Result<()> {
        let mut q = self.metadata()?;
        self.change(&mut q, false, |q| {
            if matches!(
                q.state,
                Phase::DeliveryFailed
                    | Phase::Partial
                    | Phase::Submitting
                    | Phase::SubmissionUncertain
                    | Phase::CancelRequested
            ) && q.jobs[q.completed].id == id
                && !self.active()?
                && !active(id)?
            {
                q.resume()?;
            }
            Ok(())
        })
    }

    pub fn record_failure(&self, id: Uuid, report: &Value) -> Result<()> {
        if report["status_write_failed"] == true && report["creation_id"].is_string() {
            return self.save("failure.json",&json!({"id":id,"project":report["project"],"creation_id":report["creation_id"],"code":"status_write_failed","status_write_failed":true,"submitted":false,"detail":"project created, receipt write failed","next":"use_existing_project","retry":false}));
        }
        let (reason, next) = match report["code"].as_str() {
            Some("login_required") => ("login required", "gflow-rs login"),
            Some("credit_guard") => (
                "credit limit or quote rejected",
                "check video budget and quote",
            ),
            Some("flow_security_warning") => ("Flow security warning", "inspect Flow"),
            Some("invalid_request") => ("invalid request", "check batch plan and project"),

            Some("project_unavailable") => ("project unavailable", "gflow-rs projects"),
            _ if report["detail"]
                .as_str()
                .is_some_and(|v| v.contains("Chrome not found")) =>
            {
                (
                    "Chrome not found",
                    "set GFLOW_RS_CHROME to the browser executable",
                )
            }
            _ => ("pre-submit check failed", "gflow-rs doctor"),
        };
        self.save(
            "failure.json",
            &json!({"id":id,"code":report["code"],"detail":reason,"next":next,"submitted":false}),
        )
    }

    pub fn status_for(&self, filter: Option<Uuid>, progress: bool) -> Result<Value> {
        let mut queue = self.metadata()?;
        self.load(&mut queue)?;
        let running = self.active()?;
        if !progress
            && !running
            && let Err(error) = queue.resume()
        {
            let mut report = queue.report_for(filter);
            report["runner_active"] = json!(false);
            report["code"] = json!("row_verification_failed");
            report["warning"] = json!(format!("{error:#}"));
            if let Some(row) = queue.jobs.get(queue.completed) {
                report["job_id"] = json!(row.id);
                report["next"] = json!("recover");
                report["command"] = json!("gflow-rs recover");
                report["stdin"] = json!({"id":row.id});
            }
            return Ok(report);
        }
        let mut report = queue.report_for(filter);
        if queue.state == Phase::Blocked && self.0.join("failure.json").try_exists()? {
            report["failure"] = serde_json::from_slice(&fs::read(self.0.join("failure.json"))?)?;
            if report["failure"]["status_write_failed"] == true {
                report["code"] = json!("status_write_failed");
                report["project"] = report["failure"]["project"].clone();
                report["next"] = report["failure"]["next"].clone();
            }
            if report["failure"]["code"] == "flow_security_warning" {
                report["code"] = json!("flow_security_warning");
            }
        }
        if queue.state == Phase::DeliveryFailed {
            report["next"] = json!("recover");
        }
        if queue.state == Phase::Partial {
            report["next"] = json!("accept_partial_or_cancel");
        }
        for row in queue
            .jobs
            .get(queue.completed)
            .into_iter()
            .chain(queue.jobs[..queue.completed].last())
        {
            if check_claim(row.id, Some(queue.id)).is_ok()
                && let Ok(Some(value)) = receipt(row.id)
            {
                if value["status_write_failed"] == true {
                    report["status_write_failed"] = json!(true);
                    report["code"] = json!("status_write_failed");
                    report["next"] = json!("recover");
                    if !progress {
                        let mut saved = value.clone();
                        catalog::check_paths(row.id, &mut saved);
                        report["result"] = saved;
                    }
                }
                if value["code"] != "flow_security_warning" {
                    continue;
                }
                report["code"] = json!("flow_security_warning");
                report["warning_job_id"] = json!(row.id);
                report["next"] = json!("inspect_flow");
                break;
            }
        }
        if !running && report["state"] == "ready" && report["next"].is_null() {
            report["next"] = json!("resume_batch");
            report["command"] = json!("gflow-rs batch run");
            report["detail"] = json!(
                "rows remain queued, rerun batch run with this batch id and the original jobs"
            );
        }
        report["runner_active"] = json!(running);
        Ok(report)
    }
}
