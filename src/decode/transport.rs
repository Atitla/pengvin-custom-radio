//! Positions are in stereo frames at the mix rate, before speed changes.
use std::collections::VecDeque;
use std::ops::Range;

use crate::mix::RATE;

const OUTPUT_FRAMES: usize = 512;
pub(super) const HISTORY: usize = RATE as usize * 4;

pub(super) struct Transport {
    start: usize,
    frames: VecDeque<[f32; 2]>,
    cursor: f64,
    pub(super) speed: f64,
    output: Vec<f32>,
    offset: usize,
}

impl Transport {
    pub(super) fn new() -> Self {
        Self {
            start: 0,
            frames: VecDeque::new(),
            cursor: 0.0,
            speed: 1.0,
            output: Vec::with_capacity(2 * OUTPUT_FRAMES),
            offset: 0,
        }
    }

    pub(super) fn audible_frame(&self, queued: usize) -> f64 {
        (self.cursor - queued as f64 * self.speed).max(0.0)
    }

    // The host discards its queue at the same time. Resume at the audible frame.
    pub(super) fn change_speed(&mut self, speed: f64, queued: usize) {
        self.cursor = self.audible_frame(queued).round();
        self.speed = speed;
        self.clear_output();
    }

    fn clear_output(&mut self) {
        self.output.clear();
        self.offset = 0;
    }

    pub(super) fn samples(&self) -> &[f32] {
        &self.output[self.offset..]
    }

    pub(super) fn advance(&mut self, written_samples: usize) {
        // A partial write can split a stereo pair. Count only complete frames.
        let previous_frames = self.offset / 2;
        self.offset += written_samples;
        self.cursor += (self.offset / 2 - previous_frames) as f64 * self.speed;
    }

    pub(super) fn required_frames(&self) -> Range<usize> {
        let end = self.cursor + OUTPUT_FRAMES as f64 * self.speed;
        self.cursor.min(end).floor() as usize..self.cursor.max(end).ceil() as usize
    }

    pub(super) fn needs_seek(&self, frame: usize) -> bool {
        frame < self.start
    }

    pub(super) fn reset_window(&mut self, start: usize) {
        self.frames.clear();
        self.start = start;
    }

    pub(super) fn window_end(&self) -> usize {
        self.start + self.frames.len()
    }

    pub(super) fn append(&mut self, stereo: &[f32]) {
        self.frames.extend(stereo.as_chunks::<2>().0);
        // Keep recent audio for instant direction changes, even with a full host queue.
        let discard = self.frames.len().saturating_sub(HISTORY + RATE as usize);
        self.frames.drain(..discard);
        self.start += discard;
    }

    pub(super) fn render(&mut self) -> bool {
        self.clear_output();
        if self.speed == 1.0 {
            let start = (self.cursor as usize - self.start).min(self.frames.len());
            let end = (start + OUTPUT_FRAMES).min(self.frames.len());
            self.output.extend(self.frames.range(start..end).flatten());
            return !self.output.is_empty();
        }

        // The last fast-forward step may have covered less than a full interval.
        if self.speed < 0.0 {
            self.cursor = self.cursor.min(self.window_end() as f64);
        }
        let mut pos = self.cursor;
        for _ in 0..OUTPUT_FRAMES {
            let next = pos + self.speed;
            let from = pos.min(next).max(0.0);
            let to = pos.max(next).min(self.window_end() as f64);
            if from >= to {
                break;
            }
            // Average the traversed interval to attenuate aliasing. Weight partial
            // frames at both ends so small changes in pressure sound continuous.
            let mut frame = [0.0; 2];
            for i in from as usize..to.ceil() as usize {
                let weight = (to.min((i + 1) as f64) - from.max(i as f64)) as f32;
                let [left, right] = self.frames[i - self.start];
                frame[0] += left * weight;
                frame[1] += right * weight;
            }
            self.output.extend(frame.map(|s| s / (to - from) as f32));
            pos = next;
        }
        !self.output.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp() -> Transport {
        let mut audio = Transport::new();
        for n in 0..100 {
            audio.append(&[n as f32, -(n as f32)]);
        }
        audio
    }

    #[test]
    fn fast_forward_and_rewind_keep_channels_and_resume_at_audible_frame() {
        let mut audio = ramp();
        audio.change_speed(2.0, 0);
        assert!(audio.render());
        assert_eq!(&audio.samples()[..4], &[0.5, -0.5, 2.5, -2.5]);
        audio.advance(5);
        assert_eq!(audio.audible_frame(0), 4.0);
        assert_eq!(audio.samples()[0], -4.5);
        audio.advance(15);
        audio.change_speed(-2.0, 4); // 20 submitted - 8 queued = 12 heard.
        assert!(audio.render());
        assert_eq!(&audio.samples()[..4], &[10.5, -10.5, 8.5, -8.5]);
        audio.advance(8);
        audio.change_speed(1.0, 1); // 4 submitted + 2 queued = 6 heard.
        assert!(audio.render());
        assert_eq!(&audio.samples()[..4], &[6., -6., 7., -7.]);
    }

    #[test]
    fn reverse_after_a_partial_final_interval() {
        let mut audio = ramp();
        audio.change_speed(9., 0);
        assert!(audio.render());
        audio.advance(audio.samples().len());
        audio.change_speed(-2., 0);
        assert!(audio.render());
        assert_eq!(&audio.samples()[..2], &[98.5, -98.5]);
    }

    #[test]
    fn fractional_rates_and_track_boundaries() {
        let mut audio = ramp();
        audio.change_speed(2.5, 0);
        assert!(audio.render());
        assert_eq!(audio.samples().len(), 80);
        assert_eq!(&audio.samples()[..4], &[0.8, -0.8, 3.2, -3.2]);
        audio.advance(80);
        assert!(!audio.render());
        audio.change_speed(-10., 0);
        assert!(audio.render());
        assert_eq!(audio.samples().len(), 20);
        audio.advance(20);
        assert!(!audio.render());
        assert_eq!(audio.audible_frame(0), 0.);
        audio.change_speed(1., 0);
        assert!(audio.render());
        assert_eq!(audio.samples()[0], 0.);
    }
}
