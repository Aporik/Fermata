//! A local live HLS stream: ffmpeg makes one-second segments up front, and a small HTTP server
//! releases one a second as a live playlist would, with outages, freezes, an end, and a private
//! ending on demand. It can also serve the picture and the sound as playlists of their own, as
//! YouTube does.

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

/// Lists the pair and the muxed playlist as formats of one height, as YouTube does.
const MASTER: &str = r#"#EXTM3U
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="sound",NAME="sound",URI="audio.m3u8"
#EXT-X-STREAM-INF:BANDWIDTH=6100000,CODECS="avc1.42c01e,mp4a.40.2",RESOLUTION=640x360,AUDIO="sound"
video.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=6200000,CODECS="avc1.42c01e,mp4a.40.2",RESOLUTION=640x360
index.m3u8
"#;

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
    /// The playlist whose next request fails.
    failing: Option<&'static str>,
}

/// The picture and the sound as one playlist each, which list every segment from their first on.
struct Pair {
    video: Vec<Vec<u8>>,
    audio: Vec<Vec<u8>>,
    first: First,
}

/// The first segment that each playlist of a pair lists.
#[derive(Clone, Copy, Debug)]
pub(super) struct First {
    pub video: usize,
    pub audio: usize,
}

pub(super) struct Stream {
    segments: Vec<Vec<u8>>,
    pair: Option<Pair>,
    /// Segments that the muxed playlist lists, counted back from the newest. `None` lists all. The
    /// playlists of a pair list every segment from their first on.
    window: Option<usize>,
    state: Mutex<State>,
    changed: Condvar,
    /// The stream's actual start on the wall clock.
    pub start: Timestamp,
    pub url: String,
    /// The playlist that lists the pair and the muxed playlist, when there is a pair.
    pub master: String,
}

impl Stream {
    /// Makes `seconds` of media with `ffmpeg` in `folder` and starts serving it live.
    pub(super) fn start(
        ffmpeg: &Path,
        folder: &Path,
        seconds: u32,
        window: Option<usize>,
        pair: Option<First>,
    ) -> Arc<Self> {
        let run = |command: &mut Command| {
            let status = command.status().expect("ffmpeg runs");
            assert!(status.success(), "{command:?} failed");
        };
        let quiet = ["-hide_banner", "-nostdin", "-loglevel", "error", "-y"];
        // The picture costs most to encode, and no test looks at it, so it repeats every 10
        // seconds. The sound does not repeat, because its frames do not fill 10 seconds exactly.
        let picture = folder.join("picture.mkv");
        run(Command::new(ffmpeg)
            .args(quiet)
            .args(["-f", "lavfi", "-i", "testsrc2=size=640x360:rate=25"])
            .args(["-t", "10"])
            // ffmpeg writes its output in 256 KiB blocks, so a low bitrate would look stalled.
            .args(["-c:v", "libopenh264", "-b:v", "6M", "-pix_fmt", "yuv420p"])
            .args(["-force_key_frames", "expr:gte(t,n_forced*1)"])
            .arg(&picture));
        let encode = || {
            let mut command = Command::new(ffmpeg);
            command
                .args(quiet)
                .args(["-stream_loop", "-1", "-i"])
                .arg(&picture)
                .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000"])
                .args(["-t", &seconds.to_string()])
                .args(["-c:v", "copy", "-c:a", "aac", "-ac", "1"])
                .args(["-f", "hls", "-hls_time", "1", "-hls_list_size", "0"]);
            command
        };
        let made = |stem: &str| {
            let mut segments = Vec::new();
            while let Ok(bytes) =
                std::fs::read(folder.join(format!("{stem}-{:04}.ts", segments.len())))
            {
                segments.push(bytes);
            }
            assert!(segments.len() + 1 >= seconds as usize);
            segments
        };
        run(encode()
            .arg("-hls_segment_filename")
            .arg(folder.join("seg-%04d.ts"))
            .arg(folder.join("all.m3u8")));
        let segments = made("seg");
        let pair = pair.map(|first| {
            run(encode()
                .args(["-map", "0:v", "-map", "1:a"])
                .args(["-var_stream_map", "v:0,name:video a:0,name:audio"])
                .arg("-hls_segment_filename")
                .arg(folder.join("%v-%04d.ts"))
                .arg(folder.join("all-%v.m3u8")));
            Pair {
                video: made("video"),
                audio: made("audio"),
                first,
            }
        });
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let stream = Arc::new(Self {
            segments,
            pair,
            window,
            state: Mutex::new(State {
                mode: Mode::Live,
                produced: 0.0,
                since: Instant::now(),
                renumbered: 0,
                failing: None,
            }),
            changed: Condvar::new(),
            start: Timestamp::now(),
            url: format!("http://127.0.0.1:{port}/live/index.m3u8"),
            master: format!("http://127.0.0.1:{port}/live/master.m3u8"),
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

    /// Fails the next request for the `video` or `audio` playlist alone.
    pub(super) fn fail_once(&self, playlist: &'static str) {
        self.lock().failing = Some(playlist);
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

    /// The playlist or the segment at `path`.
    fn body(&self, path: &str) -> Option<Vec<u8>> {
        let name = path.strip_prefix("/live/")?;
        if let Some(stem) = name.strip_suffix(".m3u8") {
            if self
                .lock()
                .failing
                .take_if(|failing| *failing == stem)
                .is_some()
            {
                return None;
            }
            let first = self.pair.as_ref().map(|pair| pair.first);
            let text = match (stem, first) {
                ("index", _) => self.muxed(),
                ("master", Some(_)) => MASTER.to_owned(),
                ("video", Some(first)) => self.playlist(stem, first.video, self.available()),
                ("audio", Some(first)) => self.playlist(stem, first.audio, self.available()),
                _ => return None,
            };
            return Some(text.into_bytes());
        }
        let (stem, number) = name.strip_suffix(".ts")?.split_once('-')?;
        let number: usize = number.parse().ok()?;
        let (segments, sequence) = match (stem, &self.pair) {
            ("seg", _) => (&self.segments, number + self.lock().renumbered),
            ("video", Some(pair)) => (&pair.video, number),
            ("audio", Some(pair)) => (&pair.audio, number),
            _ => return None,
        };
        (sequence < self.available()).then(|| segments[sequence].clone())
    }

    fn muxed(&self) -> String {
        let available = self.available();
        let renumbered = self.lock().renumbered;
        let first = self
            .window
            .map_or(0, |window| available.saturating_sub(window))
            .max(renumbered);
        self.playlist("seg", first - renumbered, available - renumbered)
    }

    /// Lists the segments of `stem` from sequence `first` until `end`.
    fn playlist(&self, stem: &str, first: usize, end: usize) -> String {
        let mut text = format!(
            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:{SEGMENT}\n#EXT-X-MEDIA-SEQUENCE:{first}\n"
        );
        for sequence in first..end {
            text.push_str(&format!("#EXTINF:{SEGMENT:.3},\n{stem}-{sequence:04}.ts\n"));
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
                _ => match self.body(&path) {
                    Some(body) => ("200 OK", body),
                    None => ("404 Not Found", Vec::new()),
                },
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
        let deadline = Instant::now() + Duration::from_secs(120);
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
