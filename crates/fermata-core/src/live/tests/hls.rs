//! A local live HLS stream: ffmpeg makes one-second segments up front, and a small HTTP server
//! releases one a second as a live playlist would, with outages, freezes, an end, and a private
//! ending on demand.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use jiff::Timestamp;

/// Seconds per segment, which the fake probe also reports.
pub(super) const SEGMENT: f64 = 1.0;

/// How long the stream waits for ffmpeg to make its media, or a test for the stream to air.
const PATIENCE: Duration = Duration::from_secs(120);

/// How the server answers now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Live,
    /// Every request fails with 503, as during a network outage.
    Outage,
    /// Requests get no answer until the mode changes, as when the network goes quiet.
    Hang,
    /// The playlist stops growing, as while an encoder restarts. Time stands still for it.
    Frozen,
    /// The playlist ends with every segment so far.
    Ended,
    /// Every request fails with 403, as for a video that turned private.
    Private,
}

struct State {
    mode: Mode,
    /// Seconds of broadcast that the stream has produced before `since`.
    produced: f64,
    since: Instant,
    /// Segments before the media sequence started again at 0, as after an encoder restart.
    renumbered: usize,
}

pub(super) struct Stream {
    segments: Vec<Vec<u8>>,
    /// Segments listed, counted back from the newest. `None` lists all, as with DVR on.
    window: Option<usize>,
    state: Mutex<State>,
    changed: Condvar,
    /// The stream's actual start on the wall clock.
    pub start: Timestamp,
    pub url: String,
}

impl Stream {
    /// Makes `seconds` of media with `ffmpeg` in `folder` and starts serving it live.
    pub(super) fn start(
        ffmpeg: &Path,
        folder: &Path,
        seconds: u32,
        window: Option<usize>,
    ) -> Arc<Self> {
        let mut encoder = Command::new(ffmpeg)
            .args(["-hide_banner", "-nostdin", "-loglevel", "error", "-y"])
            .args(["-f", "lavfi", "-i", "testsrc2=size=640x360:rate=25"])
            .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"])
            .args(["-t", &seconds.to_string()])
            // ffmpeg writes its output in 256 KiB blocks, so a low bitrate would look stalled.
            .args(["-c:v", "libopenh264", "-b:v", "6M", "-pix_fmt", "yuv420p"])
            .args(["-force_key_frames", "expr:gte(t,n_forced*1)"])
            .args(["-c:a", "aac", "-ac", "1"])
            .args(["-f", "hls", "-hls_time", "1", "-hls_list_size", "0"])
            .arg("-hls_segment_filename")
            .arg(folder.join("seg-%04d.ts"))
            .arg(folder.join("all.m3u8"))
            .spawn()
            .expect("ffmpeg runs");
        let deadline = Instant::now() + PATIENCE;
        let status = loop {
            if let Some(status) = encoder.try_wait().unwrap() {
                break status;
            }
            if Instant::now() >= deadline {
                let _ = encoder.kill();
                let _ = encoder.wait();
                panic!("ffmpeg never finished making the segments");
            }
            thread::sleep(Duration::from_millis(50));
        };
        assert!(status.success(), "ffmpeg made the segments");
        let mut segments = Vec::new();
        while let Ok(bytes) = std::fs::read(folder.join(format!("seg-{:04}.ts", segments.len()))) {
            segments.push(bytes);
        }
        assert!(segments.len() + 1 >= seconds as usize);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let stream = Arc::new(Self {
            segments,
            window,
            state: Mutex::new(State {
                mode: Mode::Live,
                produced: 0.0,
                since: Instant::now(),
                renumbered: 0,
            }),
            changed: Condvar::new(),
            start: Timestamp::now(),
            url: format!("http://127.0.0.1:{port}/live/index.m3u8"),
        });
        let served = Arc::downgrade(&stream);
        thread::spawn(move || {
            for connection in listener.incoming() {
                let Some(stream) = served.upgrade() else {
                    return;
                };
                if let Ok(connection) = connection {
                    thread::spawn(move || stream.serve(connection));
                }
            }
        });
        stream
    }

    pub(super) fn set(&self, mode: Mode) {
        let mut state = self.lock();
        state.produced = self.produced(&state);
        state.since = Instant::now();
        state.mode = mode;
        self.changed.notify_all();
    }

    /// Starts the media sequence again at 0 from the next segment, as an encoder restart on
    /// the same video ID can.
    pub(super) fn renumber(&self) {
        let available = self.available();
        self.lock().renumbered = available;
    }

    pub(super) fn mode(&self) -> Mode {
        self.lock().mode
    }

    /// Seconds of broadcast so far. Stands still while frozen or ended.
    fn produced(&self, state: &State) -> f64 {
        let running = !matches!(state.mode, Mode::Frozen | Mode::Ended);
        let more = if running {
            state.since.elapsed().as_secs_f64()
        } else {
            0.0
        };
        state.produced + more
    }

    /// Segments complete so far.
    pub(super) fn available(&self) -> usize {
        let state = self.lock();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "small"
        )]
        let complete = (self.produced(&state) / SEGMENT).floor() as usize;
        complete.min(self.segments.len())
    }

    fn playlist(&self) -> String {
        let available = self.available();
        let renumbered = self.lock().renumbered;
        let first = self
            .window
            .map_or(0, |window| available.saturating_sub(window))
            .max(renumbered);
        let mut text = format!(
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:{SEGMENT}\n#EXT-X-MEDIA-SEQUENCE:{}\n",
            first - renumbered
        );
        for sequence in first - renumbered..available - renumbered {
            text.push_str(&format!("#EXTINF:{SEGMENT:.3},\nseg-{sequence:04}.ts\n"));
        }
        if self.mode() == Mode::Ended {
            text.push_str("#EXT-X-ENDLIST\n");
        }
        text
    }

    fn serve(&self, connection: TcpStream) {
        let mut reader = BufReader::new(connection.try_clone().unwrap());
        let mut writer = connection;
        loop {
            let mut request = String::new();
            if reader.read_line(&mut request).unwrap_or(0) == 0 {
                return;
            }
            let mut header = String::new();
            while reader.read_line(&mut header).is_ok_and(|read| read > 2) {
                header.clear();
            }
            let target = request.split_whitespace().nth(1).unwrap_or("/");
            let path = target.split('?').next().unwrap_or(target).to_owned();
            let mut state = self.lock();
            while state.mode == Mode::Hang {
                state = self.changed.wait(state).unwrap();
            }
            drop(state);
            let (status, body) = match self.mode() {
                Mode::Outage | Mode::Hang => ("503 Service Unavailable", Vec::new()),
                Mode::Private => ("403 Forbidden", Vec::new()),
                _ if path == "/live/index.m3u8" => ("200 OK", self.playlist().into_bytes()),
                _ => {
                    let sequence = path
                        .strip_prefix("/live/seg-")
                        .and_then(|rest| rest.strip_suffix(".ts"))
                        .and_then(|number| number.parse::<usize>().ok())
                        .map(|sequence| sequence + self.lock().renumbered)
                        .filter(|sequence| *sequence < self.available());
                    match sequence {
                        Some(sequence) => ("200 OK", self.segments[sequence].clone()),
                        None => ("404 Not Found", Vec::new()),
                    }
                }
            };
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n",
                body.len()
            );
            if writer.write_all(head.as_bytes()).is_err() || writer.write_all(&body).is_err() {
                return;
            }
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    /// Waits until the stream has produced `seconds`.
    pub(super) fn wait_for(&self, seconds: f64) {
        let deadline = Instant::now() + PATIENCE;
        let mut state = self.lock();
        loop {
            let left = seconds - self.produced(&state);
            if left <= 0.0 {
                return;
            }
            assert!(Instant::now() < deadline, "the stream stalled");
            let wait = Duration::from_secs_f64(left.min(1.0));
            state = self.changed.wait_timeout(state, wait).unwrap().0;
        }
    }

    /// Waits until the stream has produced `seconds` more.
    pub(super) fn wait_more(&self, seconds: f64) {
        let now = self.produced(&self.lock());
        self.wait_for(now + seconds);
    }
}
