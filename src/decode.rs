//! Decode incrementally into the stereo mix used by PengVIn.
use crate::mix::{Converter, RATE};
use std::fs::File;
use std::io::ErrorKind;
use std::path::Path;
use symphonia::core::{
    audio::{SampleBuffer, SignalSpec},
    codecs::Decoder,
    errors::Error,
    formats::FormatReader,
    io::MediaSourceStream,
    probe::Hint,
};

#[derive(Clone, Copy)]
pub struct Progress {
    pub elapsed: f64,
    pub duration: Option<f64>,
}

pub struct Song {
    reader: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    id: u32,
    pub spec: SignalSpec,
    buffer: SampleBuffer<f32>,
    mix: Option<Converter>,
    stereo: Vec<f32>,
    offset: usize,
    ended: bool,
    written_samples: u64,
    duration: Option<f64>,
}

pub fn probe(path: &Path) -> Result<symphonia::core::probe::ProbeResult, Error> {
    use symphonia::core::meta::{Limit, MetadataOptions};
    let stream = MediaSourceStream::new(Box::new(File::open(path)?), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let options = MetadataOptions {
        limit_visual_bytes: Limit::Maximum(16 * 1024 * 1024),
        ..Default::default()
    };
    symphonia::default::get_probe().format(&hint, stream, &Default::default(), &options)
}

impl Song {
    pub fn open(path: &Path) -> Result<Self, Error> {
        let reader = probe(path)?.format;
        let track = reader
            .default_track()
            .ok_or(Error::Unsupported("no default track"))?;
        let id = track.id;
        let params = &track.codec_params;
        let duration = params.n_frames.filter(|&n| n > 0).and_then(|n| {
            let seconds = if let Some(base) = params.time_base {
                n as f64 * f64::from(base.numer) / f64::from(base.denom)
            } else {
                n as f64 / f64::from(params.sample_rate?)
            };
            (seconds.is_finite() && seconds > 0.).then_some(seconds)
        });
        let decoder =
            symphonia::default::get_codecs().make(&track.codec_params, &Default::default())?;
        let mut song = Self {
            reader,
            decoder,
            id,
            spec: SignalSpec::new(0, symphonia::core::audio::Channels::FRONT_LEFT),
            buffer: SampleBuffer::new(
                0,
                SignalSpec::new(0, symphonia::core::audio::Channels::FRONT_LEFT),
            ),
            mix: None,
            stereo: Vec::new(),
            offset: 0,
            ended: false,
            written_samples: 0,
            duration,
        };
        if !song.refill()? {
            return Err(Error::DecodeError("empty track"));
        }
        Ok(song)
    }

    pub fn samples(&self) -> &[f32] {
        &self.stereo[self.offset..]
    }
    pub fn advance(&mut self, written: usize) {
        self.offset += written;
        self.written_samples += written as u64;
    }

    pub fn progress(&self, queued_frames: usize) -> Progress {
        let played = (self.written_samples / 2).saturating_sub(queued_frames as u64);
        Progress {
            elapsed: played as f64 / f64::from(RATE),
            duration: self.duration,
        }
    }

    pub fn refill(&mut self) -> Result<bool, Error> {
        if !self.samples().is_empty() {
            return Ok(true);
        }
        if self.ended {
            return Ok(false);
        }
        self.stereo.clear();
        self.offset = 0;
        for _ in 0..128 {
            let packet = match self.reader.next_packet() {
                Err(Error::IoError(e)) if e.kind() == ErrorKind::UnexpectedEof => {
                    self.ended = true;
                    if let Some(mix) = &mut self.mix {
                        mix.finish(&mut self.stereo)?;
                    }
                    return Ok(!self.stereo.is_empty());
                }
                result => result?,
            };
            if packet.track_id() != self.id {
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
            if !(1..=2).contains(&spec.channels.count()) || !(8000..=192000).contains(&spec.rate) {
                return Err(Error::Unsupported("expected mono or stereo at 8–192 kHz"));
            }
            if self.spec.rate != 0 && spec != self.spec {
                return Err(Error::Unsupported("audio format changed mid-track"));
            }
            if self.spec.rate == 0 && spec.rate != RATE {
                self.mix = Some(Converter::new(spec.rate)?);
            }
            self.spec = spec;
            if self.buffer.capacity() < audio.frames() * spec.channels.count() {
                self.buffer = SampleBuffer::new(audio.capacity() as u64, spec);
            }
            self.buffer.copy_interleaved_ref(audio);
            if !self.buffer.samples().iter().all(|s| s.is_finite()) {
                return Err(Error::DecodeError("invalid PCM"));
            }
            let samples = self.buffer.samples();
            let channels = spec.channels.count();
            if let Some(mix) = &mut self.mix {
                mix.push(samples, channels, &mut self.stereo)?;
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
#[ignore = "set RADIO_TEST_FILE to a local track for a full read-only decode"]
fn local_file() {
    let path = std::env::var_os("RADIO_TEST_FILE").expect("set RADIO_TEST_FILE");
    let mut song = Song::open(Path::new(&path)).unwrap();
    let mut samples = 0;
    let mut peak = 0.0f32;
    while song.refill().unwrap() {
        let n = song.samples().len();
        samples += n;
        for s in song.samples() {
            peak = peak.max(s.abs());
        }
        song.advance(n);
    }
    eprintln!(
        "Decoded {samples} samples, peak {peak:.3}, input {:?}",
        song.spec
    );
    assert!(peak > 0.001 && samples > 0);
}
