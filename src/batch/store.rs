use super::*;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

pub(super) struct Store(PathBuf);

impl Store {
    pub fn open(id: Uuid, create: bool) -> Result<Self> {
        let root = home()?;
        ensure!(
            root.metadata()?.permissions().mode() & 0o077 == 0,
            "private home required"
        );
        let dir = root.join("batches").join(id.to_string());
        if create {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&dir)?;
        }
        ensure!(dir.is_dir(), "batch not found");
        Ok(Self(dir))
    }

    fn lock(&self, name: &str) -> Result<fs::File> {
        Ok(fs::File::options()
            .create(true)
            .write(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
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

    fn claim_path(job_id: Uuid) -> Result<PathBuf> {
        Ok(home()?.join("batches").join(format!("{job_id}.claim")))
    }

    pub fn reserve(batch_id: Uuid, job_id: Uuid) -> Result<()> {
        let path = Self::claim_path(job_id)?;
        let mut file = fs::File::options()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(&path)
            .context("batch row already claimed")?;
        file.write_all(batch_id.as_bytes())?;
        file.sync_all()?;
        fs::File::open(path.parent().unwrap())?.sync_all()?;
        Ok(())
    }

    pub fn owner(job_id: Uuid) -> Result<Option<Uuid>> {
        match fs::read(Self::claim_path(job_id)?) {
            Ok(raw) => Ok(Some(Uuid::from_slice(&raw)?)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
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
        let mut file = fs::File::options()
            .create(true)
            .write(true)
            .truncate(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&tmp)?;
        file.write_all(&serde_json::to_vec(data)?)?;
        file.sync_all()?;
        fs::rename(tmp, self.0.join(name))?;
        fs::File::open(&self.0)?.sync_all()?;
        Ok(())
    }

    fn metadata(&self) -> Result<Queue> {
        Ok(serde_json::from_slice(
            &fs::read(self.0.join("queue.json")).context("batch not found")?,
        )?)
    }

    fn checkpoint(&self) -> Result<(usize, Phase)> {
        Ok(serde_json::from_slice(&fs::read(
            self.0.join("checkpoint.json"),
        )?)?)
    }

    pub fn ensure_dispatching(&self) -> Result<()> {
        ensure!(
            self.checkpoint()?.1 == Phase::Dispatching && self.active()?,
            "batch cancelled or no longer active"
        );
        Ok(())
    }

    fn load(&self, q: &mut Queue) -> Result<()> {
        (q.completed, q.state) = self.checkpoint()?;
        ensure!(
            q.completed <= q.jobs.len()
                && ((q.state == Phase::Complete) == (q.completed == q.jobs.len())),
            "invalid batch checkpoint"
        );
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
                let previous = self.metadata()?;
                ensure!(
                    previous.id == q.id && previous.fingerprint == q.fingerprint,
                    "batch manifest changed"
                );
            }
            self.load(q)?;
        }
        let result = update(q)?;
        self.save("checkpoint.json", &(q.completed, q.state))?;
        if first {
            self.save("queue.json", q)?;
        }
        Ok(result)
    }

    pub fn cancel(&self) -> Result<Value> {
        let mut q = self.metadata()?;
        self.change(&mut q, false, |q| {
            q.cancel();
            Ok(q.report())
        })
    }

    pub fn status(&self) -> Result<Value> {
        let mut queue = self.metadata()?;
        self.load(&mut queue)?;
        let mut report = queue.report();
        report["runner_active"] = json!(self.active()?);
        Ok(report)
    }
}
