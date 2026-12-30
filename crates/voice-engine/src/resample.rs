//! Streaming sample-rate conversion with pre-allocated buffers.
//!
//! Resampling runs on worker threads, never in audio callbacks.

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Async, FixedAsync, PolynomialDegree, Resampler};

use crate::error::EngineError;

/// A mono streaming resampler from `input_rate` to `output_rate`.
pub struct StreamResampler {
    same_rate: bool,
    resampler: Option<Async<f32>>,
    input_buf: Vec<f32>,
    input_len: usize,
    output_buf: Vec<f32>,
}

impl StreamResampler {
    pub fn new(input_rate: u32, output_rate: u32) -> Result<Self, EngineError> {
        if input_rate == 0 || output_rate == 0 {
            return Err(EngineError::Resample(
                "sample rates must be greater than zero".to_owned(),
            ));
        }
        if input_rate == output_rate {
            return Ok(Self {
                same_rate: true,
                resampler: None,
                input_buf: Vec::new(),
                input_len: 0,
                output_buf: Vec::new(),
            });
        }

        let ratio = f64::from(output_rate) / f64::from(input_rate);
        let chunk_size = ((input_rate as usize) / 100).max(32);
        let resampler = Async::<f32>::new_poly(
            ratio,
            1.0,
            PolynomialDegree::Cubic,
            chunk_size,
            1,
            FixedAsync::Input,
        )
        .map_err(|err| EngineError::Resample(err.to_string()))?;

        let input_len = resampler.input_frames_max().max(chunk_size);
        let output_len = resampler.output_frames_max().max(1);

        Ok(Self {
            same_rate: false,
            resampler: Some(resampler),
            input_buf: vec![0.0; input_len],
            input_len: 0,
            output_buf: vec![0.0; output_len],
        })
    }

    /// Resample `input` and append the resulting samples to `out`.
    pub fn process_into(&mut self, input: &[f32], out: &mut Vec<f32>) -> Result<(), EngineError> {
        if self.same_rate {
            out.extend_from_slice(input);
            return Ok(());
        }

        let Self {
            resampler,
            input_buf,
            input_len,
            output_buf,
            ..
        } = self;
        let resampler = resampler
            .as_mut()
            .ok_or_else(|| EngineError::Resample("resampler is not initialized".to_owned()))?;

        let mut position = 0;
        while position < input.len() {
            let needed = resampler.input_frames_next();
            if input_buf.len() < needed {
                input_buf.resize(needed, 0.0);
            }
            let space = needed - *input_len;
            let take = space.min(input.len() - position);
            input_buf[*input_len..*input_len + take]
                .copy_from_slice(&input[position..position + take]);
            *input_len += take;
            position += take;

            if *input_len == needed {
                let input_adapter = InterleavedSlice::new(&input_buf[..needed], 1, needed)
                    .map_err(|err| EngineError::Resample(err.to_string()))?;
                let output_capacity = output_buf.len();
                let mut output_adapter = InterleavedSlice::new_mut(output_buf, 1, output_capacity)
                    .map_err(|err| EngineError::Resample(err.to_string()))?;
                let (_consumed, written) = resampler
                    .process_into_buffer(&input_adapter, &mut output_adapter, None)
                    .map_err(|err| EngineError::Resample(err.to_string()))?;
                if written > output_capacity {
                    return Err(EngineError::Resample(
                        "resampler wrote beyond its output buffer".to_owned(),
                    ));
                }
                out.extend_from_slice(&output_buf[..written]);
                *input_len = 0;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    fn rms(samples: &[f32]) -> f32 {
        if samples.is_empty() {
            return 0.0;
        }
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    #[test]
    fn passthrough_when_rates_match() {
        let mut resampler = StreamResampler::new(48_000, 48_000).expect("construct");
        let input: Vec<f32> = (0..100).map(|i| i as f32 / 100.0).collect();
        let mut out = Vec::new();
        resampler.process_into(&input, &mut out).expect("process");
        assert_eq!(out, input);
    }

    #[test]
    fn resamples_44100_to_48000_with_energy() {
        let rate = 44_100u32;
        let input: Vec<f32> = (0..rate)
            .map(|i| (TAU * 1000.0 * i as f32 / rate as f32).sin() * 0.5)
            .collect();
        let mut resampler = StreamResampler::new(rate, 48_000).expect("construct");
        let mut out = Vec::new();
        for chunk in input.chunks(313) {
            resampler.process_into(chunk, &mut out).expect("process");
        }
        assert!(
            out.len() > 46_000 && out.len() < 50_000,
            "len={}",
            out.len()
        );
        assert!(rms(&out[2000..]) > 0.2, "rms={}", rms(&out[2000..]));
    }

    #[test]
    fn resamples_48000_to_44100_with_energy() {
        let input: Vec<f32> = (0..48_000)
            .map(|i| (TAU * 1000.0 * i as f32 / 48_000.0).sin() * 0.5)
            .collect();
        let mut resampler = StreamResampler::new(48_000, 44_100).expect("construct");
        let mut out = Vec::new();
        for chunk in input.chunks(480) {
            resampler.process_into(chunk, &mut out).expect("process");
        }
        assert!(
            out.len() > 42_000 && out.len() < 46_000,
            "len={}",
            out.len()
        );
        assert!(rms(&out[2000..]) > 0.2, "rms={}", rms(&out[2000..]));
    }
}
