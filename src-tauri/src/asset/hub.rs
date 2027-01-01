//! Files of public Hugging Face repositories at a pinned revision, size and SHA-256.
use super::{Result, check_status, hex, package::Transfer};
use rsa::sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use ureq::Agent;
use ureq::http::{Response, StatusCode, header};

const ROOT: &str = "https://huggingface.co";
/// A connection that brings this much earns another request at once.
const HEADWAY: u64 = 1 << 20;

pub(crate) struct Pin {
    pub repository: &'static str,
    /// The full commit hash, so the repository can never change what the URL serves.
    pub revision: &'static str,
    pub file: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

impl Pin {
    pub(crate) fn path(&self, folder: &Path) -> PathBuf {
        folder.join(self.file)
    }

    /// Whether the verified download is in `folder`. Reads only its size.
    pub(crate) fn is_in(&self, folder: &Path) -> bool {
        fs::metadata(self.path(folder)).is_ok_and(|m| m.is_file() && m.len() == self.size)
    }

    /// Hashes the whole file. `Interrupted` once `stopped`.
    pub(crate) fn matches(&self, path: &Path, stopped: impl Fn() -> bool) -> io::Result<bool> {
        let mut file = File::open(path)?;
        if file.metadata()?.len() != self.size {
            return Ok(false);
        }
        let mut digest = Sha256::new();
        let mut buffer = vec![0; 1 << 20];
        loop {
            if stopped() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            match file.read(&mut buffer)? {
                0 => return Ok(hex(&digest.finalize()) == self.sha256),
                n => digest.update(&buffer[..n]),
            }
        }
    }
}

pub(crate) struct Hub {
    agent: Agent,
    root: String,
}

impl Hub {
    pub(crate) fn public() -> Self {
        Self::new(ROOT.into(), true)
    }

    fn new(root: String, https_only: bool) -> Self {
        let agent = super::agent()
            .https_only(https_only)
            // Names neither the app nor the person.
            .user_agent("ureq")
            // Offsets count the file's own bytes.
            .accept_encoding("identity")
            // A transfer takes as long as it needs, but one that stalls, as after sleep, resumes.
            .timeout_per_read(Some(Duration::from_secs(60)))
            .build()
            .into();
        Self { agent, root }
    }

    #[cfg(test)]
    pub(crate) fn local(root: String) -> Self {
        Self::new(root, false)
    }

    /// The body from byte `from`, or from the start when the server ignores the range.
    fn get(&self, pin: &Pin, from: u64) -> Result<(u64, impl Read + use<>)> {
        let url = format!(
            "{}/{}/resolve/{}/{}",
            self.root, pin.repository, pin.revision, pin.file
        );
        let mut request = self.agent.get(url);
        if from > 0 {
            request = request.header(header::RANGE, format!("bytes={from}-"));
        }
        let response = request.call()?;
        let start = start(&response, from, pin.size)?;
        Ok((start, response.into_body().into_reader()))
    }

    /// Installs the verified file in `folder`. An unfinished download stays in `<file>.part`,
    /// and the next call continues it. Returns `false` once `stopped`.
    pub(crate) fn install(
        &self,
        pin: &Pin,
        folder: &Path,
        transfer: &Transfer,
        space: fn(&Path, u64) -> io::Result<()>,
        stopped: &dyn Fn() -> bool,
    ) -> Result<bool> {
        let target = pin.path(folder);
        let part = target.with_added_extension("part");
        if !self.receive(pin, &part, transfer, space, stopped)? {
            return Ok(false);
        }
        match pin.matches(&part, stopped) {
            Ok(true) => fs::rename(part, target)?,
            Ok(false) => {
                fs::remove_file(part)?;
                return Err("wrong model digest".into());
            }
            Err(_) if stopped() => return Ok(false),
            Err(error) => return Err(error.into()),
        }
        Ok(true)
    }

    fn receive(
        &self,
        pin: &Pin,
        part: &Path,
        transfer: &Transfer,
        space: fn(&Path, u64) -> io::Result<()>,
        stopped: &dyn Fn() -> bool,
    ) -> Result<bool> {
        let mut file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(part)?;
        let mut held = file.metadata()?.len();
        if held > pin.size {
            file.set_len(0)?;
            held = 0;
        }
        space(part.parent().expect("a file in a folder"), pin.size - held)?;
        while held < pin.size {
            if stopped() {
                return Ok(false);
            }
            let before = held;
            let (start, body) = self.get(pin, held)?;
            if start != held {
                file.set_len(start)?;
                held = start;
            }
            file.seek(SeekFrom::Start(held))?;
            let body = transfer.track(body, pin.size, held);
            match append(body, &mut file, &mut held, pin.size, stopped) {
                Ok(true) => {}
                Ok(false) => return Ok(false),
                Err(error) if error.is::<ureq::Error>() && held >= before + HEADWAY => {}
                Err(error) => return Err(error),
            }
        }
        file.sync_all()?;
        Ok(true)
    }
}

/// Fails where the drive of `folder` has less than `required` bytes free.
#[cfg(windows)]
pub(crate) fn check_space(folder: &Path, required: u64) -> io::Result<()> {
    use windows::{Win32::Storage::FileSystem::GetDiskFreeSpaceExW, core::HSTRING};
    let path = HSTRING::from(folder.as_os_str());
    let mut free = 0;
    // SAFETY: the path and the output variable live through the call.
    unsafe { GetDiskFreeSpaceExW(&path, Some(&mut free), None, None) }.map_err(io::Error::other)?;
    if free < required {
        return Err(io::ErrorKind::StorageFull.into());
    }
    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn check_space(_: &Path, _: u64) -> io::Result<()> {
    Ok(())
}

/// Keeps `held` at what `file` holds, also on a failure.
fn append(
    mut body: impl Read,
    file: &mut File,
    held: &mut u64,
    size: u64,
    stopped: &dyn Fn() -> bool,
) -> Result<bool> {
    let mut buffer = vec![0; 64 * 1024];
    while *held < size {
        if stopped() {
            return Ok(false);
        }
        let limit = (size - *held).min(buffer.len() as u64) as usize;
        let n = body.read(&mut buffer[..limit]).map_err(ureq::Error::Io)?;
        if n == 0 {
            return Err(ureq::Error::Io(io::ErrorKind::UnexpectedEof.into()).into());
        }
        file.write_all(&buffer[..n])?;
        *held += n as u64;
    }
    Ok(true)
}

/// Where the body starts in the file. Refuses a file of another size before anything is lost.
fn start<T>(response: &Response<T>, from: u64, size: u64) -> Result<u64> {
    check_status(response, SystemTime::now())?;
    let header = |name| response.headers().get(name).and_then(|v| v.to_str().ok());
    match response.status() {
        StatusCode::PARTIAL_CONTENT
            if header(header::CONTENT_RANGE)
                == Some(&format!("bytes {from}-{}/{size}", size - 1)) =>
        {
            Ok(from)
        }
        StatusCode::OK
            if header(header::CONTENT_LENGTH).is_none_or(|length| length == size.to_string()) =>
        {
            Ok(0)
        }
        _ => Err("unexpected model response".into()),
    }
}
