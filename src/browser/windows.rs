use super::*;
use std::os::windows::io::AsRawHandle;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};

type WriteRequest = (Vec<u8>, SyncSender<io::Result<()>>);
pub(super) struct Transport {
    input: SyncSender<WriteRequest>,
    output: Receiver<io::Result<Vec<u8>>>,
    pending: Option<Vec<u8>>,
}

impl Transport {
    pub(super) fn spawn(mut cmd: Command) -> Result<(Child, Self)> {
        let (rx, mut writer) = io::pipe()?;
        let (reader, tx) = io::pipe()?;
        let handles = [rx.as_raw_handle(), tx.as_raw_handle()];
        for h in handles {
            if unsafe { SetHandleInformation(h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0 {
                return Err(io::Error::last_os_error().into());
            }
        }
        // Chromium adopts inherited pipe handles in read,write order on Windows.
        cmd.arg(format!(
            "--remote-debugging-io-pipes={},{}",
            handles[0] as u32, handles[1] as u32
        ));
        let process = cmd.spawn().context("browser launch failed")?;
        drop((rx, tx));
        let (input, requests) = mpsc::sync_channel::<WriteRequest>(1);
        std::thread::spawn(move || {
            for (data, reply) in requests {
                let result = writer.write_all(&data);
                let failed = result.is_err();
                let _ = reply.send(result);
                if failed {
                    break;
                }
            }
        });
        let (events, output) = mpsc::sync_channel(8);
        std::thread::spawn(move || {
            let mut reader = BufReader::new(reader);
            loop {
                let mut data = Vec::new();
                match (&mut reader).take(32 << 20).read_until(0, &mut data) {
                    Ok(_) if data.pop() == Some(0) => {
                        if events.send(Ok(data)).is_err() {
                            break;
                        }
                    }
                    Ok(_) => {
                        let _ = events.send(Err(io::Error::other(
                            "invalid browser message or disconnected pipe",
                        )));
                        break;
                    }
                    Err(e) => {
                        let _ = events.send(Err(e));
                        break;
                    }
                }
            }
        });
        Ok((
            process,
            Self {
                input,
                output,
                pending: None,
            },
        ))
    }

    pub(super) fn write(&self, data: Vec<u8>, deadline: Instant) -> Result<()> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.input
            .try_send((data, tx))
            .map_err(|_| anyhow::anyhow!("browser disconnected"))?;
        rx.recv_timeout(remaining(deadline)?)
            .context("browser command deadline exceeded")??;
        Ok(())
    }
    pub(super) fn ready(&mut self, timeout: Duration) -> Result<bool> {
        if self.pending.is_some() {
            return Ok(true);
        }
        match self.output.recv_timeout(timeout) {
            Ok(data) => {
                self.pending = Some(data?);
                Ok(true)
            }
            Err(RecvTimeoutError::Timeout) => Ok(false),
            Err(RecvTimeoutError::Disconnected) => bail!("browser disconnected"),
        }
    }
    pub(super) fn read(&mut self, deadline: Instant) -> Result<Vec<u8>> {
        ensure!(
            self.ready(remaining(deadline)?)?,
            "browser command deadline exceeded"
        );
        self.pending.take().context("browser disconnected")
    }
}
