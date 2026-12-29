//! Voice message recording.
//!
//! The composer talks to a [`VoiceRecorder`]; the only implementation,
//! [`GstLaunchRecorder`], runs the GStreamer pipeline in a `gst-launch-1.0`
//! child process, because the GStreamer Rust bindings are not in the
//! dependency tree (GTK's media backend links GStreamer privately, without
//! exposing it). The child writes Opus/Ogg to a file and raw PCM to its
//! standard output; the PCM feeds the level meter and the waveform. Where
//! `gst-launch-1.0` is missing, starting fails with
//! [`VoiceRecorderError::Unavailable`] and the composer shows a toast.

use std::cell::Cell;
use std::cell::RefCell;
use std::future::Future;
use std::path::Path;
use std::path::PathBuf;
use std::pin::Pin;
use std::rc::Rc;

use gettextrs::gettext;
use gtk::gio;
use gtk::gio::prelude::*;
use gtk::glib;

use crate::utils::voice_waveform::RecordSamples;
use crate::utils::voice_waveform::chunk_level;
use crate::utils::voice_waveform::waveform_base64;

/// Sample rate of the recording (and of the PCM tap).
pub(crate) const SAMPLE_RATE: u32 = 48_000;
/// Recordings shorter than this are discarded instead of sent, as the
/// official clients do with accidental taps.
pub(crate) const MIN_DURATION_MS: u64 = 700;

#[derive(Debug)]
pub(crate) enum VoiceRecorderError {
    /// No recording backend on this system.
    Unavailable,
    /// The backend started but failed (no microphone, pipeline error, …).
    Failed(String),
}

impl VoiceRecorderError {
    pub(crate) fn message(&self) -> String {
        match self {
            Self::Unavailable => {
                gettext("Voice recording needs GStreamer (gst-launch-1.0), which was not found")
            }
            Self::Failed(reason) => {
                crate::i18n::gettext_f("Voice recording failed: {error}", &[("error", reason)])
            }
        }
    }
}

/// A finished recording, ready for `inputMessageVoiceNote`.
#[derive(Debug, Clone)]
pub(crate) struct VoiceRecording {
    pub(crate) path: PathBuf,
    pub(crate) duration_ms: u64,
    /// Base64 of the 5-bit packed waveform.
    pub(crate) waveform: String,
}

pub(crate) type StopFuture = Pin<Box<dyn Future<Output = Result<VoiceRecording, VoiceRecorderError>>>>;

pub(crate) trait VoiceRecorder {
    /// Current input level, 0.0..=1.0.
    fn level(&self) -> f32;
    /// Milliseconds of audio captured so far.
    fn duration_ms(&self) -> u64;
    /// Finishes the file and returns the recording.
    fn stop(self: Box<Self>) -> StopFuture;
    /// Aborts and deletes the file.
    fn cancel(self: Box<Self>);
}

/// Starts recording into `path` with the default backend.
pub(crate) fn start(path: &Path) -> Result<Box<dyn VoiceRecorder>, VoiceRecorderError> {
    GstLaunchRecorder::start(path).map(|recorder| Box::new(recorder) as Box<dyn VoiceRecorder>)
}

/// The arguments of the recording pipeline: the default source, mono 48 kHz,
/// encoded as Opus at 32 kbit/s in Ogg, with the raw samples teed to stdout.
pub(crate) fn pipeline_args(path: &str) -> Vec<String> {
    let caps = format!("audio/x-raw,format=S16LE,channels=1,rate={SAMPLE_RATE}");
    [
        "gst-launch-1.0",
        "-q",
        "-e",
        "autoaudiosrc",
        "!",
        "audioconvert",
        "!",
        "audioresample",
        "!",
        caps.as_str(),
        "!",
        "tee",
        "name=t",
        "t.",
        "!",
        "queue",
        "!",
        "opusenc",
        "bitrate=32000",
        "!",
        "oggmux",
        "!",
        "filesink",
        &format!("location={path}"),
        "t.",
        "!",
        "queue",
        "!",
        "fdsink",
        "fd=1",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

/// State the PCM reader shares with the recorder handle.
#[derive(Default)]
struct Tap {
    samples: RefCell<RecordSamples>,
    level: Cell<f32>,
    /// A byte left over when a read ended in the middle of a sample.
    carry: Cell<Option<u8>>,
}

impl Tap {
    fn feed(&self, bytes: &[u8]) {
        let mut data = Vec::with_capacity(bytes.len() + 1);
        if let Some(byte) = self.carry.take() {
            data.push(byte);
        }
        data.extend_from_slice(bytes);
        if data.len() % 2 == 1 {
            self.carry.set(data.pop());
        }
        let chunk: Vec<i16> = data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| i16::from_le_bytes(*pair))
            .collect();
        if chunk.is_empty() {
            return;
        }
        self.level.set(chunk_level(&chunk));
        self.samples.borrow_mut().push(&chunk);
    }

    fn duration_ms(&self) -> u64 {
        self.samples.borrow().count() * 1000 / u64::from(SAMPLE_RATE)
    }
}

pub(crate) struct GstLaunchRecorder {
    process: gio::Subprocess,
    path: PathBuf,
    tap: Rc<Tap>,
    /// Resolves when the PCM stream ended (the child closed its stdout).
    drained: async_channel::Receiver<()>,
}

impl GstLaunchRecorder {
    fn start(path: &Path) -> Result<Self, VoiceRecorderError> {
        let Some(path_str) = path.to_str() else {
            return Err(VoiceRecorderError::Failed(String::from("bad file path")));
        };
        let args = pipeline_args(path_str);
        if glib::find_program_in_path(&args[0]).is_none() {
            return Err(VoiceRecorderError::Unavailable);
        }
        let argv: Vec<&std::ffi::OsStr> = args.iter().map(std::ffi::OsStr::new).collect();
        let process = gio::Subprocess::newv(
            &argv,
            gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
        )
        .map_err(|error| VoiceRecorderError::Failed(error.message().to_owned()))?;

        let tap = Rc::new(Tap::default());
        let (done, drained) = async_channel::bounded(1);
        if let Some(stdout) = process.stdout_pipe() {
            let tap = tap.clone();
            glib::spawn_future_local(async move {
                loop {
                    match stdout
                        .read_bytes_future(16 * 1024, glib::Priority::DEFAULT)
                        .await
                    {
                        Ok(bytes) if !bytes.is_empty() => tap.feed(&bytes),
                        _ => break,
                    }
                }
                _ = done.send(()).await;
            });
        }

        Ok(Self {
            process,
            path: path.to_owned(),
            tap,
            drained,
        })
    }
}

impl VoiceRecorder for GstLaunchRecorder {
    fn level(&self) -> f32 {
        self.tap.level.get()
    }

    fn duration_ms(&self) -> u64 {
        self.tap.duration_ms()
    }

    fn stop(self: Box<Self>) -> StopFuture {
        Box::pin(async move {
            // SIGINT with `-e` makes gst-launch send EOS first, so the Ogg
            // stream is finalized before the process exits.
            self.process.send_signal(2);
            let exited = self.process.wait_future().await;
            _ = self.drained.recv().await;
            if let Err(error) = exited {
                _ = std::fs::remove_file(&self.path);
                return Err(VoiceRecorderError::Failed(error.message().to_owned()));
            }

            let duration_ms = self.tap.duration_ms();
            let has_file = std::fs::metadata(&self.path).is_ok_and(|meta| meta.len() > 0);
            if !has_file || duration_ms == 0 {
                _ = std::fs::remove_file(&self.path);
                return Err(VoiceRecorderError::Failed(gettext(
                    "nothing was recorded; check the microphone",
                )));
            }

            let waveform = waveform_base64(self.tap.samples.borrow().samples());
            Ok(VoiceRecording {
                path: self.path.clone(),
                duration_ms,
                waveform,
            })
        })
    }

    fn cancel(self: Box<Self>) {
        self.process.force_exit();
        _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipeline_is_mono_48k_opus_in_ogg() {
        let args = pipeline_args("/tmp/voice.oga");
        let line = args.join(" ");
        assert!(line.starts_with("gst-launch-1.0 -q -e autoaudiosrc ! audioconvert ! audioresample"));
        assert!(line.contains("audio/x-raw,format=S16LE,channels=1,rate=48000"));
        assert!(line.contains("opusenc bitrate=32000 ! oggmux ! filesink location=/tmp/voice.oga"));
        assert!(line.ends_with("fdsink fd=1"));
    }

    #[test]
    fn tap_reassembles_samples_split_across_reads() {
        let tap = Tap::default();
        // 0x0100 = 256 and 0x4000 = 16384, delivered as 3 + 1 bytes.
        tap.feed(&[0x00, 0x01, 0x00]);
        assert_eq!(tap.samples.borrow().count(), 1);
        tap.feed(&[0x40]);
        assert_eq!(tap.samples.borrow().count(), 2);
        assert_eq!(tap.level.get(), 0.5);
    }

    #[test]
    fn tap_duration_follows_the_sample_count() {
        let tap = Tap::default();
        tap.feed(&vec![0u8; 2 * 24_000]);
        assert_eq!(tap.duration_ms(), 500);
    }
}
