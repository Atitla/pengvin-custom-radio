//! Match the title's shared stereo PipeWire stream. Keep filter history across packets.
use rubato::{
    Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType, WindowFunction,
};
use symphonia::core::errors::Error;

pub const RATE: u32 = 48_000;
const BLOCK: usize = 1024;

pub struct Converter {
    rate: u32,
    filter: SincFixedIn<f32>,
    input: Vec<Vec<f32>>,
    output: Vec<Vec<f32>>,
    filled: usize,
    source_frames: u64,
    emitted: u64,
}

impl Converter {
    pub fn new(rate: u32) -> Result<Self, Error> {
        let filter = SincFixedIn::new(
            RATE as f64 / rate as f64,
            1.0,
            SincInterpolationParameters {
                sinc_len: 128,
                f_cutoff: 0.94,
                interpolation: SincInterpolationType::Linear,
                oversampling_factor: 128,
                window: WindowFunction::BlackmanHarris2,
            },
            BLOCK,
            2,
        )
        .map_err(|_| Error::Unsupported("cannot create resampler"))?;
        Ok(Self {
            rate,
            input: filter.input_buffer_allocate(true),
            output: filter.output_buffer_allocate(true),
            filter,
            filled: 0,
            source_frames: 0,
            emitted: 0,
        })
    }

    fn block(&mut self, out: &mut Vec<f32>) -> Result<(), Error> {
        let (_, count) = self
            .filter
            .process_into_buffer(&self.input, &mut self.output, None)
            .map_err(|_| Error::DecodeError("resampling failed"))?;
        self.filled = 0;
        for i in 0..count {
            out.extend_from_slice(&[self.output[0][i], self.output[1][i]]);
        }
        self.emitted += count as u64;
        Ok(())
    }

    pub fn push(
        &mut self,
        samples: &[f32],
        channels: usize,
        out: &mut Vec<f32>,
    ) -> Result<(), Error> {
        for frame in samples.chunks_exact(channels) {
            self.input[0][self.filled] = frame[0];
            self.input[1][self.filled] = frame[channels - 1];
            self.filled += 1;
            self.source_frames += 1;
            if self.filled == BLOCK {
                self.block(out)?;
            }
        }
        Ok(())
    }

    pub fn finish(&mut self, out: &mut Vec<f32>) -> Result<(), Error> {
        // Drain the filter delay and keep just the track's duration, excluding padding.
        let target = self.source_frames * u64::from(RATE) / u64::from(self.rate);
        let remaining = target.saturating_sub(self.emitted) as usize;
        while self.emitted < target {
            for plane in &mut self.input {
                plane[self.filled..].fill(0.0);
            }
            self.block(out)?;
        }
        out.truncate(remaining * 2);
        Ok(())
    }
}

#[test]
fn irregular_packets_preserve_duration_and_duplicate_mono() {
    for rate in [8000, 44100, 96000, 192000] {
        let mut mix = Converter::new(rate).unwrap();
        let mut output = Vec::new();
        let input = vec![0.4; rate as usize];
        for packet in input.chunks(771) {
            mix.push(packet, 1, &mut output).unwrap();
        }
        let mut tail = Vec::new();
        mix.finish(&mut tail).unwrap();
        output.extend(tail);
        assert_eq!(output.len(), RATE as usize * 2);
        assert!(output.as_chunks::<2>().0.iter().all(|s| s[0] == s[1]));
        assert!((output[24000] - 0.4).abs() < 0.01);
    }
}
