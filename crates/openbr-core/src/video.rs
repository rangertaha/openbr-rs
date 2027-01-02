//! Reading video files and streams by running `ffprobe` and `ffmpeg` and
//! taking raw RGB frames from a pipe, sampled at a fixed rate.

use std::io::Read;
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};

use image::RgbImage;

use crate::{Error, Result};

/// URL schemes accepted for streams.
pub const STREAM_SCHEMES: [&str; 5] = ["rtsp", "rtsps", "http", "https", "file"];
const PROTOCOLS: &str =
    "file,pipe,crypto,data,rtp,srtp,rtsp,rtsps,udp,tcp,tls,http,https,httpproxy,hls";

/// Where frames come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VideoSource {
    /// A file on this machine.
    File(String),
    /// A stream or remote file URL.
    Url(String),
}

impl VideoSource {
    /// Classifies and checks a source: a URL with one of
    /// [`STREAM_SCHEMES`], or a path to an existing regular file.
    ///
    /// ```
    /// use openbr_core::video::VideoSource;
    /// assert!(VideoSource::parse("rtsp://camera.local/stream").is_ok());
    /// assert!(VideoSource::parse("gopher://x").is_err());
    /// assert!(VideoSource::parse("/no/such/file.mp4").is_err());
    /// ```
    pub fn parse(s: &str) -> Result<VideoSource> {
        let s = s.trim();
        if s.is_empty() || s.len() > 4096 || s.chars().any(char::is_control) {
            return Err(Error::Invalid("invalid video source".into()));
        }
        if let Some((scheme, _)) = s.split_once("://") {
            let scheme = scheme.to_ascii_lowercase();
            if !STREAM_SCHEMES.contains(&scheme.as_str()) {
                return Err(Error::Invalid(format!(
                    "unsupported URL scheme {scheme:?}; use one of {}",
                    STREAM_SCHEMES.join(", ")
                )));
            }
            return Ok(VideoSource::Url(s.to_string()));
        }
        if s.starts_with('-') {
            return Err(Error::Invalid("invalid video path".into()));
        }
        let meta = std::fs::metadata(s).map_err(|e| Error::io(s, e))?;
        if !meta.is_file() {
            return Err(Error::Invalid(format!("{s} is not a file")));
        }
        Ok(VideoSource::File(s.to_string()))
    }

    /// The path or URL.
    pub fn as_str(&self) -> &str {
        match self {
            VideoSource::File(s) | VideoSource::Url(s) => s,
        }
    }

    /// True for URLs (live streams may never end).
    pub fn is_url(&self) -> bool {
        matches!(self, VideoSource::Url(_))
    }
}

/// How to sample frames.
#[derive(Debug, Clone, PartialEq)]
pub struct VideoOptions {
    /// Frames per second to analyze, 0.1 to 30.
    pub fps: f32,
    /// Stop after this many sampled frames.
    pub max_frames: Option<u64>,
    /// Frames larger than this on their longer side are scaled down.
    pub max_side: u32,
    /// `ffmpeg` program.
    pub ffmpeg: String,
    /// `ffprobe` program.
    pub ffprobe: String,
}

impl Default for VideoOptions {
    fn default() -> Self {
        Self {
            fps: 2.0,
            max_frames: None,
            max_side: 1280,
            ffmpeg: "ffmpeg".into(),
            ffprobe: "ffprobe".into(),
        }
    }
}

/// One sampled frame.
#[derive(Debug, Clone)]
pub struct Frame {
    /// Index among the sampled frames, from 0.
    pub index: u64,
    /// Time from the start in milliseconds.
    pub ms: u64,
    /// The pixels.
    pub image: RgbImage,
}

/// Reads sampled frames from a running `ffmpeg`, which is killed when the
/// reader is dropped.
#[derive(Debug)]
pub struct FrameReader {
    child: Child,
    stdout: ChildStdout,
    width: u32,
    height: u32,
    fps: f32,
    next: u64,
    max_frames: Option<u64>,
}

/// Size to scale `w` x `h` down to so the longer side is at most `max`,
/// keeping even dimensions as rawvideo scaling expects.
pub fn output_size(w: u32, h: u32, max: u32) -> (u32, u32) {
    let max = max.max(16);
    let scale = (max as f64 / w.max(h).max(1) as f64).min(1.0);
    let even = |v: f64| ((v.round() as u32) / 2 * 2).max(2);
    (even(w as f64 * scale), even(h as f64 * scale))
}

/// Parses `ffprobe`'s `WIDTHxHEIGHT` output.
pub fn parse_probe(out: &str) -> Option<(u32, u32)> {
    let line = out.lines().map(str::trim).find(|l| !l.is_empty())?;
    let (w, h) = line.split_once('x')?;
    let (w, h) = (
        w.trim().parse().ok()?,
        h.trim().trim_end_matches('x').parse().ok()?,
    );
    (w > 0 && h > 0 && w <= 16384 && h <= 16384).then_some((w, h))
}

/// The frame size of the first video stream.
pub fn probe(src: &VideoSource, opts: &VideoOptions) -> Result<(u32, u32)> {
    let out = Command::new(&opts.ffprobe)
        .args(["-v", "error", "-protocol_whitelist", PROTOCOLS])
        .args([
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height",
        ])
        .args(["-of", "csv=p=0:s=x", "--", src.as_str()])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| Error::Model(format!("cannot run {}: {e}", opts.ffprobe)))?;
    if !out.status.success() {
        let msg = String::from_utf8_lossy(&out.stderr);
        return Err(Error::Invalid(format!(
            "cannot read video {}: {}",
            src.as_str(),
            msg.trim()
        )));
    }
    parse_probe(&String::from_utf8_lossy(&out.stdout))
        .ok_or_else(|| Error::Invalid(format!("no video stream in {}", src.as_str())))
}

impl FrameReader {
    /// Probes the source and starts `ffmpeg`.
    pub fn open(src: &VideoSource, opts: &VideoOptions) -> Result<FrameReader> {
        if !(0.1..=30.0).contains(&opts.fps) {
            return Err(Error::Invalid("fps must be between 0.1 and 30".into()));
        }
        let (w, h) = probe(src, opts)?;
        let (width, height) = output_size(w, h, opts.max_side);
        let filter = format!("fps={},scale={width}:{height}", opts.fps);
        let mut child = Command::new(&opts.ffmpeg)
            .args([
                "-nostdin",
                "-hide_banner",
                "-loglevel",
                "error",
                "-noautorotate",
            ])
            .args(["-protocol_whitelist", PROTOCOLS, "-i", src.as_str()])
            .args([
                "-an", "-sn", "-dn", "-vf", &filter, "-f", "rawvideo", "-pix_fmt", "rgb24",
                "pipe:1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| Error::Model(format!("cannot run {}: {e}", opts.ffmpeg)))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| Error::Model("ffmpeg has no stdout".into()))?;
        Ok(FrameReader {
            child,
            stdout,
            width,
            height,
            fps: opts.fps,
            next: 0,
            max_frames: opts.max_frames,
        })
    }

    /// Output frame size.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// The next frame, or `None` at the end of the video.
    pub fn next_frame(&mut self) -> Result<Option<Frame>> {
        if self.max_frames.is_some_and(|m| self.next >= m) {
            return Ok(None);
        }
        let len = self.width as usize * self.height as usize * 3;
        let mut buf = vec![0u8; len];
        let mut filled = 0;
        while filled < len {
            match self.stdout.read(&mut buf[filled..]) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(Error::io(Path::new("ffmpeg"), e)),
            }
        }
        if filled < len {
            return Ok(None);
        }
        let image = RgbImage::from_raw(self.width, self.height, buf)
            .ok_or_else(|| Error::Inference("frame size mismatch".into()))?;
        let index = self.next;
        self.next += 1;
        Ok(Some(Frame {
            index,
            ms: (index as f64 * 1000.0 / self.fps as f64).round() as u64,
            image,
        }))
    }
}

impl Drop for FrameReader {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_parsing() {
        assert!(VideoSource::parse("RTSP://cam/1").unwrap().is_url());
        assert!(VideoSource::parse("ftp://x/y").is_err());
        assert!(VideoSource::parse("").is_err());
        assert!(VideoSource::parse("-i").is_err());
        assert!(VideoSource::parse("a\nb").is_err());
        let dir = tempfile::tempdir().unwrap();
        assert!(VideoSource::parse(dir.path().to_str().unwrap()).is_err());
        let f = dir.path().join("v.mp4");
        std::fs::write(&f, b"x").unwrap();
        let s = VideoSource::parse(f.to_str().unwrap()).unwrap();
        assert!(!s.is_url());
        assert_eq!(s.as_str(), f.to_str().unwrap());
    }

    #[test]
    fn sizes_and_probe_output() {
        assert_eq!(output_size(1920, 1080, 1280), (1280, 720));
        assert_eq!(output_size(640, 480, 1280), (640, 480));
        assert_eq!(output_size(641, 481, 1280), (640, 480));
        assert_eq!(output_size(1, 1, 0), (2, 2));
        assert_eq!(parse_probe("1280x720\n"), Some((1280, 720)));
        assert_eq!(parse_probe("\n640x480x\n"), Some((640, 480)));
        assert_eq!(parse_probe("0x5"), None);
        assert_eq!(parse_probe("garbage"), None);
        assert_eq!(parse_probe(""), None);
    }

    #[test]
    fn missing_ffmpeg_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("v.mp4");
        std::fs::write(&f, b"x").unwrap();
        let opts = VideoOptions {
            ffprobe: "/nonexistent/ffprobe".into(),
            ..Default::default()
        };
        let src = VideoSource::parse(f.to_str().unwrap()).unwrap();
        assert!(FrameReader::open(&src, &opts).is_err());
        let bad_fps = VideoOptions {
            fps: 0.0,
            ..Default::default()
        };
        assert!(FrameReader::open(&src, &bad_fps).is_err());
    }
}
