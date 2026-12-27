//! A local server that stands in for Hugging Face, and the models it serves.
use super::super::super::catalog::{Entry, Purpose, Recommend};
use super::{GB, pause};
use crate::asset::{self, hub::Pin};
use crate::media::lock;
use fermata_core::diagnostics::MusicAsset;
use rsa::sha2::{Digest, Sha256};
use std::io::{self, BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum Fault {
    #[default]
    None,
    /// Closes the connection without an answer.
    Offline,
    /// Each body breaks off after this many bytes, though its length promised the rest.
    Cut(usize),
    /// Sends the whole file whatever range was asked for.
    NoRange,
    /// Answers a range with another one.
    WrongRange,
    WrongSize,
    Damaged,
    Status(u16, &'static str),
}

#[derive(Default)]
pub(super) struct Served {
    pub(super) fault: Fault,
    /// Each request's headers in lower case, after its path and first byte.
    pub(super) requests: Vec<(String, u64, String)>,
    /// Sends the first half of a body, then waits until this is false.
    pub(super) paused: bool,
}

pub(super) fn body(entry: &Entry) -> Vec<u8> {
    let byte = entry.name.bytes().next().unwrap();
    (0..entry.pin.size)
        .map(|i| byte ^ (i % 251) as u8)
        .collect()
}

/// A small, a large and a huge model. The large one suits 8 GB of video memory.
pub(super) fn purpose(length: usize) -> &'static Purpose {
    let entry = |name: &'static str, extra: usize, recommend| {
        let mut entry = Entry {
            id: name,
            version: 1,
            name,
            pin: Pin {
                repository: "maker/repository",
                revision: "0123",
                file: name,
                size: (length + extra) as u64,
                sha256: "",
            },
            memory: 1,
            translator: None,
            gpu_only: None,
            recommend,
        };
        entry.pin.sha256 = asset::hex(&Sha256::digest(body(&entry))).leak();
        entry
    };
    let models = vec![
        entry("small.gguf", 0, Recommend::Always),
        entry(
            "large.gguf",
            1,
            Recommend::From {
                vram: 8 * GB,
                ram: 16 * GB,
            },
        ),
        entry("huge.gguf", 2, Recommend::Never),
    ];
    Box::leak(Box::new(Purpose {
        folder: "summary",
        asset: MusicAsset::Summary,
        resumes: true,
        probe: fermata_core::summaries::probe,
        models: models.leak(),
    }))
}

pub(super) fn serve(purpose: &'static Purpose) -> (String, Arc<Mutex<Served>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let root = format!("http://{}", listener.local_addr().unwrap());
    let served: Arc<Mutex<Served>> = Arc::default();
    let shared = served.clone();
    let answer = move |stream: std::net::TcpStream| -> io::Result<()> {
        let mut lines = BufReader::new(&stream).lines();
        let first = lines.next().unwrap_or(Ok(String::new()))?;
        let path = first.split(' ').nth(1).unwrap_or_default().to_owned();
        let headers: String = (lines.map_while(io::Result::ok))
            .take_while(|line| !line.is_empty())
            .map(|line| line.to_lowercase() + "\n")
            .collect();
        let range = (headers
            .lines()
            .find_map(|line| line.strip_prefix("range: bytes=")))
        .map(|range| range.trim_end_matches('-').parse::<u64>().unwrap());
        let fault = {
            let mut served = lock(&shared);
            (served.requests).push((path.clone(), range.unwrap_or(0), headers));
            served.fault.clone()
        };
        if fault == Fault::Offline {
            return Ok(());
        }
        let mut out = &stream;
        // Hugging Face sends every download to another host.
        if let Some(file) = path.strip_prefix("/maker/repository/resolve/0123/")
            && !matches!(fault, Fault::Status(..))
        {
            return write!(
                out,
                "HTTP/1.1 302 Found\r\nLocation: /cdn/{file}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
        }
        if let Fault::Status(status, extra) = fault {
            return write!(
                out,
                "HTTP/1.1 {status} No\r\n{extra}Content-Length: 0\r\nConnection: close\r\n\r\n"
            );
        }
        let entry = purpose.find(path.trim_start_matches("/cdn/")).unwrap();
        let mut bytes = body(entry);
        match fault {
            Fault::Damaged => *bytes.last_mut().unwrap() ^= 1,
            Fault::WrongSize => bytes.push(0),
            _ => {}
        }
        let size = bytes.len();
        let from = match fault {
            Fault::NoRange => None,
            Fault::WrongRange => range.map(|from| from - 1),
            _ => range,
        };
        let status = match from {
            Some(from) => format!(
                "206 Partial Content\r\nContent-Range: bytes {from}-{}/{size}",
                size - 1
            ),
            None => "200 OK".into(),
        };
        let bytes = &bytes[from.unwrap_or(0) as usize..];
        write!(
            out,
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            bytes.len()
        )?;
        let sent = match fault {
            Fault::Cut(at) => &bytes[..at.min(bytes.len())],
            _ => bytes,
        };
        let (before, after) = sent.split_at(sent.len() / 2);
        out.write_all(before)?;
        while lock(&shared).paused {
            pause();
        }
        out.write_all(after)
    };
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let answer = answer.clone();
            thread::spawn(move || answer(stream));
        }
    });
    (root, served)
}
