use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use fermata_core::import::Cancel;
use fermata_core::language::{Device, Error};
use fermata_core::process::{self, Process};

use super::{Program, Result, Runtime, check, pc};

pub(super) const POLL: Duration = Duration::from_millis(40);

/// The Vulkan device a run uses.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Card {
    pub name: String,
    /// Free video memory in bytes, with what an integrated GPU shares.
    pub free: u64,
}

impl Card {
    /// Reads `Name (16211 MiB, 15436 MiB free)`. On Windows the second number leaves out what
    /// other processes use, so the first one minus their use counts too.
    fn read(line: &str) -> Self {
        let (name, memory) = line.rsplit_once(" (").unwrap_or((line, ""));
        let name = name.trim();
        let bytes = |text: &str, unit| Some(text.strip_suffix(unit)?.parse::<u64>().ok()? << 20);
        let free = memory.split_once(", ").and_then(|(all, free)| {
            let all = bytes(all, " MiB")?;
            let left = all.saturating_sub(pc::in_use(name).unwrap_or(0));
            Some(bytes(free, " MiB free)")?.min(left))
        });
        Self {
            name: name.into(),
            // Without a number the start itself has to show whether it fits.
            free: free.unwrap_or(u64::MAX),
        }
    }
}

impl Program {
    fn command(&self) -> Command {
        let mut cmd = process::command(&self.path);
        cmd.current_dir(self.path.parent().expect("absolute bundled path"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(test)]
        if let Some(script) = &self.fake {
            cmd.args([
                "run",
                "--no-config",
                "--no-prompt",
                "--allow-net=127.0.0.1",
                "--allow-env=LLAMA_API_KEY,VK_DRIVER_FILES,FAKE_BUILD",
                "--allow-write",
            ])
            .arg(script)
            .env("FAKE_BUILD", super::BUILD);
        }
        cmd
    }

    #[cfg(test)]
    pub(super) fn device(&self, cancel: &Cancel) -> Result<Device> {
        Ok(match self.vulkan(cancel)? {
            Some(_) => Device::Vulkan,
            None => Device::Cpu,
        })
    }

    pub(super) fn vulkan(&self, cancel: &Cancel) -> Result<Option<Card>> {
        let mut command = self.command();
        command.arg("--list-devices");
        let mut child = Process::spawn(command).map_err(|_| Error::Unavailable)?;
        let stdout = child.stdout().ok_or(Error::Unavailable)?;
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut output = Vec::new();
            let read = stdout.take(65536).read_to_end(&mut output);
            let _ = tx.send(read.map(|_| output).map_err(|_| Error::Backend));
        });
        let deadline = Instant::now() + self.detect;
        let bytes = wait(cancel, deadline, rx)?;
        // Anything else means enumeration failed partway, which the CPU attempt survives.
        let text = String::from_utf8_lossy(&bytes);
        let mut lines = text.lines().map(str::trim);
        if let Some(device) = lines.clone().find_map(|line| line.strip_prefix("Vulkan0:")) {
            Ok(Some(Card::read(device)))
        } else if lines.any(|line| line == "(none)") {
            Ok(None)
        } else {
            Err(Error::Backend)
        }
    }
}

impl Runtime {
    pub(super) fn start<'a>(
        &self,
        model: &Path,
        context: u32,
        cancel: &'a Cancel,
        device: Device,
    ) -> Result<Server<'a>> {
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes).map_err(|_| Error::Unavailable)?;
        let key = URL_SAFE_NO_PAD.encode(bytes);
        let mut cmd = self.program.command();
        cmd.env("LLAMA_API_KEY", &key)
            .args([
                "--offline",
                "--no-ui",
                "--no-slots",
                "--no-agent",
                "--log-jsonl",
                "--host",
                "127.0.0.1",
                "--port",
                "0",
                "--parallel",
                "1",
                "--threads",
                "4",
                "--no-context-shift",
                // Fermata sets the context and layers, so skip the memory probe.
                "--fit",
                "off",
                "--ctx-size",
            ])
            .arg(context.to_string())
            .args(self.flags)
            .arg("--model")
            .arg(model);
        match device {
            Device::Vulkan => cmd.args(["--device", "Vulkan0", "-ngl", "all"]),
            // Even with zero offloaded layers ggml enumerates Vulkan drivers.
            Device::Cpu => cmd
                .env("VK_DRIVER_FILES", "NUL")
                .env("VK_ICD_FILENAMES", "NUL")
                .args(["--device", "none", "-ngl", "0"]),
        };
        let mut child = Process::spawn(cmd).map_err(|_| Error::Unavailable)?;
        let stdout = child.stdout().ok_or(Error::Unavailable)?;
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let _ = tx.send(listening(&mut reader));
            // Keep draining without retaining or logging any of the child's output.
            let _ = io::copy(&mut reader, &mut io::sink());
        });
        let port = wait(cancel, Instant::now() + self.limits.start, rx)?;
        let agent = ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            // llama-server drops idle connections after 5 seconds, sometimes mid-reuse.
            .max_idle_connections(0)
            .build()
            .into();
        Ok(Server {
            child,
            cancel,
            agent,
            port,
            key,
            timeout: self.limits.request,
        })
    }
}

fn listening(reader: &mut impl BufRead) -> Result<u16> {
    #[derive(serde::Deserialize)]
    struct Log {
        msg: String,
    }
    // b13368 emits this event after loading the model and warming up the device.
    let mut line = Vec::new();
    loop {
        line.clear();
        let size = reader
            .by_ref()
            .take(65536)
            .read_until(b'\n', &mut line)
            .map_err(|_| Error::Backend)?;
        if size == 0 {
            return Err(Error::Backend);
        }
        if size == 65536 {
            return Err(Error::Protocol);
        }
        if let Ok(log) = serde_json::from_slice::<Log>(&line)
            && let Some(port) = log
                .msg
                .trim()
                .strip_prefix("srv  server_on_li: listening on http://127.0.0.1:")
        {
            return port
                .parse()
                .ok()
                .filter(|port| *port != 0)
                .ok_or(Error::Protocol);
        }
    }
}

pub(super) fn wait<T>(cancel: &Cancel, deadline: Instant, rx: Receiver<Result<T>>) -> Result<T> {
    loop {
        check(cancel)?;
        if Instant::now() >= deadline {
            return Err(Error::Timeout);
        }
        match rx.recv_timeout(POLL) {
            Ok(value) => {
                check(cancel)?;
                return value;
            }
            Err(RecvTimeoutError::Disconnected) => return Err(Error::Backend),
            Err(RecvTimeoutError::Timeout) => (),
        }
    }
}

pub(super) struct Server<'a> {
    child: Process,
    cancel: &'a Cancel,
    agent: ureq::Agent,
    port: u16,
    key: String,
    timeout: Duration,
}

impl Server<'_> {
    pub(super) fn send(
        &mut self,
        endpoint: &'static str,
        body: Option<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        check(self.cancel)?;
        if self.child.try_wait().map_err(|_| Error::Backend)?.is_some() {
            return Err(Error::Backend);
        }
        let url = format!("http://127.0.0.1:{}/{endpoint}", self.port);
        let auth = format!("Bearer {}", self.key);
        let agent = &self.agent;
        thread::scope(|scope| {
            let (tx, rx) = mpsc::channel();
            scope.spawn(move || {
                let response = match body {
                    Some(data) => agent
                        .post(url)
                        .header("Authorization", auth)
                        .header("Content-Type", "application/json")
                        .send(data),
                    None => agent.get(url).header("Authorization", auth).call(),
                };
                let result = response
                    .and_then(|mut res| {
                        if res.status() != 200 {
                            return Err(ureq::Error::StatusCode(res.status().as_u16()));
                        }
                        res.body_mut()
                            .with_config()
                            .limit(4 * 1024 * 1024)
                            .read_to_vec()
                    })
                    .map_err(|error| match error {
                        // Includes a prompt over the context.
                        ureq::Error::StatusCode(400) => Error::InvalidInput,
                        ureq::Error::StatusCode(500..=599)
                        | ureq::Error::Io(_)
                        | ureq::Error::ConnectionFailed => Error::Backend,
                        _ => Error::Protocol,
                    });
                let _ = tx.send(result);
            });
            match wait(self.cancel, Instant::now() + self.timeout, rx) {
                Err(error @ (Error::Cancelled | Error::Timeout)) => {
                    // End the worker's socket I/O before joining it, even if a stranger
                    // took the port.
                    self.child.stop();
                    self.agent.clone().shutdown();
                    Err(error)
                }
                // A child that died mid-reply can leave any kind of HTTP error.
                Err(_) if !matches!(self.child.try_wait(), Ok(None)) => Err(Error::Backend),
                result => result,
            }
        })
    }
}
