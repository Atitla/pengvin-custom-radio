//! Decode incrementally into the stereo mix used by PengVIn.
mod transport;

use std::fs::File;
use std::io::ErrorKind;
use std::path::Path;

use symphonia::core::{
    audio::{Channels, SampleBuffer, SignalSpec},
    codecs::{CodecParameters, Decoder},
    errors::Error,
    formats::{FormatReader, SeekMode, SeekTo},
    io::MediaSourceStream,
    probe::{Hint, ProbeResult},
};

use crate::mix::{Converter, RATE};
use transport::{HISTORY, Transport};

pub const MAX_COVER_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy)]
pub struct Progress {
    pub elapsed: f64,
    pub duration: Option<f64>,
}

pub struct Song {
    reader: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track_id: u32,
    pub spec: SignalSpec,
    buffer: SampleBuffer<f32>,
    resampler: Option<Converter>,
    stereo: Vec<f32>,
    transport: Transport,
    ended: bool,
    duration: Option<f64>,
}

pub fn probe(path: &Path) -> Result<ProbeResult, Error> {
    use symphonia::core::meta::{Limit, MetadataOptions};
    let stream = MediaSourceStream::new(Box::new(File::open(path)?), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let options = MetadataOptions {
        limit_visual_bytes: Limit::Maximum(MAX_COVER_BYTES),
        ..Default::default()
    };
    symphonia::default::get_probe().format(&hint, stream, &Default::default(), &options)
}

fn track_duration(params: &CodecParameters) -> Option<f64> {
    let frames = params.n_frames? as f64;
    let seconds = if let Some(base) = params.time_base {
        frames * f64::from(base.numer) / f64::from(base.denom)
    } else {
        frames / f64::from(params.sample_rate?)
    };
    (seconds.is_finite() && seconds > 0.).then_some(seconds)
}

impl Song {
    pub fn open(path: &Path) -> Result<Self, Error> {
        let reader = probe(path)?.format;
        let track = reader
            .default_track()
            .ok_or(Error::Unsupported("no default track"))?;
        let track_id = track.id;
        let duration = track_duration(&track.codec_params);
        let decoder =
            symphonia::default::get_codecs().make(&track.codec_params, &Default::default())?;
        // The first nonempty packet supplies the actual channel layout and rate.
        let spec = SignalSpec::new(0, Channels::FRONT_LEFT);
        let mut song = Self {
            reader,
            decoder,
            track_id,
            spec,
            buffer: SampleBuffer::new(0, spec),
            resampler: None,
            stereo: Vec::new(),
            transport: Transport::new(),
            ended: false,
            duration,
        };
        if !song.refill()? {
            return Err(Error::DecodeError("empty track"));
        }
        Ok(song)
    }

    pub fn samples(&self) -> &[f32] {
        self.transport.samples()
    }

    pub fn advance(&mut self, written: usize) {
        self.transport.advance(written);
    }

    pub fn speed(&self) -> f64 {
        self.transport.speed
    }

    pub fn change_speed(&mut self, speed: f64, queued_frames: usize) {
        self.transport.change_speed(speed, queued_frames);
    }

    pub fn progress(&self, queued_frames: usize) -> Progress {
        Progress {
            elapsed: self.transport.audible_frame(queued_frames) / f64::from(RATE),
            duration: self.duration,
        }
    }

    // Decode an earlier window forward, then read its frames in reverse. Seek to
    // a packet boundary and account for the actual timestamp returned by the demuxer.
    fn seek_back(&mut self, frame: usize) -> Result<(), Error> {
        let params = &self
            .reader
            .default_track()
            .ok_or(Error::Unsupported("no default track"))?
            .codec_params;
        let base = params
            .time_base
            .unwrap_or_else(|| symphonia::core::units::TimeBase::new(1, self.spec.rate));
        let start = params.start_ts;
        let frames_per_tick = f64::from(RATE) * f64::from(base.numer) / f64::from(base.denom);
        let ts = start + (frame.saturating_sub(HISTORY) as f64 / frames_per_tick) as u64;
        let seek = self.reader.seek(
            SeekMode::Accurate,
            SeekTo::TimeStamp {
                ts,
                track_id: self.track_id,
            },
        )?;
        let first_frame =
            (seek.actual_ts.saturating_sub(start) as f64 * frames_per_tick).round() as usize;
        self.transport.reset_window(first_frame);
        self.decoder.reset();
        if self.resampler.is_some() {
            self.resampler = Some(Converter::new(self.spec.rate)?);
        }
        self.ended = false;
        Ok(())
    }

    /// Keep unread samples intact across partial host writes.
    pub fn refill(&mut self) -> Result<bool, Error> {
        if !self.samples().is_empty() {
            return Ok(true);
        }
        let needed = self.transport.required_frames();
        if needed.is_empty() {
            return Ok(false);
        }
        if self.transport.needs_seek(needed.start) {
            self.seek_back(needed.start)?;
        }
        while self.transport.window_end() < needed.end && self.decode_chunk()? {
            self.transport.append(&self.stereo);
        }
        if self.transport.needs_seek(needed.start) {
            return Err(Error::DecodeError("seek missed requested audio"));
        }
        Ok(self.transport.render())
    }

    fn decode_chunk(&mut self) -> Result<bool, Error> {
        if self.ended {
            return Ok(false);
        }
        self.stereo.clear();
        for _ in 0..128 {
            let packet = match self.reader.next_packet() {
                Err(Error::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => {
                    self.ended = true;
                    if let Some(resampler) = &mut self.resampler {
                        resampler.finish(&mut self.stereo)?;
                    }
                    return Ok(!self.stereo.is_empty());
                }
                result => result?,
            };
            if packet.track_id() != self.track_id {
                continue;
            }
            let audio = match self.decoder.decode(&packet) {
                Err(Error::DecodeError(_)) => continue,
                result => result?,
            };
            if audio.frames() == 0 {
                continue;
            }
            let spec = *audio.spec();
            let channels = spec.channels.count();
            if !(1..=2).contains(&channels) || !(8_000..=192_000).contains(&spec.rate) {
                return Err(Error::Unsupported("expected mono or stereo at 8–192 kHz"));
            }
            if self.spec.rate == 0 {
                self.spec = spec;
                if spec.rate != RATE {
                    self.resampler = Some(Converter::new(spec.rate)?);
                }
            } else if spec != self.spec {
                return Err(Error::Unsupported("audio format changed mid-track"));
            }
            if self.buffer.capacity() < audio.frames() * channels {
                self.buffer = SampleBuffer::new(audio.capacity() as u64, spec);
            }
            self.buffer.copy_interleaved_ref(audio);
            let samples = self.buffer.samples();
            if !samples.iter().all(|s| s.is_finite()) {
                return Err(Error::DecodeError("invalid PCM"));
            }
            if let Some(resampler) = &mut self.resampler {
                resampler.push(samples, channels, &mut self.stereo)?;
                if self.stereo.is_empty() {
                    continue;
                }
            } else if channels == 1 {
                self.stereo.extend(samples.iter().flat_map(|&s| [s, s]));
            } else {
                self.stereo.extend_from_slice(samples);
            }
            return Ok(true);
        }
        Err(Error::DecodeError("too many empty or invalid packets"))
    }
}

#[test]
fn duration_prefers_time_base_then_sample_rate() {
    use symphonia::core::units::TimeBase;

    let mut params = CodecParameters::new();
    params.with_n_frames(96_000);
    assert_eq!(track_duration(&params), None);
    params.with_sample_rate(48_000);
    assert_eq!(track_duration(&params), Some(2.0));
    params.with_time_base(TimeBase::new(1, 24_000));
    assert_eq!(track_duration(&params), Some(4.0));
    params.with_n_frames(0);
    assert_eq!(track_duration(&params), None);
}

#[test]
#[ignore = "set RADIO_TEST_FILE to a local track for a full read-only decode"]
fn local_file() {
    let path = std::env::var_os("RADIO_TEST_FILE").expect("set RADIO_TEST_FILE");
    let mut song = Song::open(Path::new(&path)).unwrap();
    let mut samples = 0;
    let mut peak = 0.0f32;
    while song.refill().unwrap() {
        let chunk = song.samples();
        samples += chunk.len();
        for sample in chunk {
            peak = peak.max(sample.abs());
        }
        song.advance(chunk.len());
    }
    eprintln!(
        "Decoded {samples} samples, peak {peak:.3}, input {:?}",
        song.spec
    );
    assert!(peak > 0.001 && samples > 0);
}

#[test]
#[ignore = "set RADIO_TEST_FILE to an audio file longer than 10 seconds"]
fn long_track_rewind() {
    let path = std::env::var_os("RADIO_TEST_FILE").expect("set RADIO_TEST_FILE");
    let mut song = Song::open(Path::new(&path)).unwrap();
    song.change_speed(10.0, 0);
    for _ in 0..90 {
        assert!(song.refill().unwrap());
        song.advance(song.samples().len());
    }
    assert_eq!(song.progress(0).elapsed, 9.6);
    song.change_speed(-6.0, 0);
    let mut frames = 0;
    while song.refill().unwrap() {
        frames += song.samples().len() / 2;
        song.advance(song.samples().len());
    }
    assert_eq!(frames, 76800);
    assert_eq!(song.progress(0).elapsed, 0.);
    song.change_speed(1.0, 0);
    assert!(song.refill().unwrap());
    assert_eq!(song.samples().len(), 1024);
}
