use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use voice_engine::audio_format::{FRAME_SAMPLES, SAMPLE_RATE};
use voice_engine::device::StreamStatus;
use voice_engine::loopback::{LoopbackProcessor, run_loopback_worker};
use voice_engine::ring::audio_ring;

fn parse_pcm16_mono_wav(bytes: &[u8]) -> Vec<f32> {
    assert_eq!(&bytes[0..4], b"RIFF");
    assert_eq!(&bytes[8..12], b"WAVE");
    let mut offset = 12;
    let mut sample_rate = 0u32;
    let mut channels = 0u16;
    let mut bits = 0u16;
    while offset + 8 <= bytes.len() {
        let id = &bytes[offset..offset + 4];
        let size = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap()) as usize;
        let body = &bytes[offset + 8..offset + 8 + size];
        if id == b"fmt " {
            channels = u16::from_le_bytes(body[2..4].try_into().unwrap());
            sample_rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
            bits = u16::from_le_bytes(body[14..16].try_into().unwrap());
        } else if id == b"data" {
            assert_eq!(channels, 1);
            assert_eq!(sample_rate, SAMPLE_RATE);
            assert_eq!(bits, 16);
            return body
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| {
                    let sample = i16::from_le_bytes(*pair);
                    f32::from(sample) / 32768.0
                })
                .collect();
        }
        offset += 8 + size + (size & 1);
    }
    panic!("WAV data chunk not found");
}

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
}

#[test]
fn wav_fixture_roundtrips_through_opus_loopback() {
    let wav = include_bytes!("fixtures/tone_1k_48k_mono.wav");
    let pcm = parse_pcm16_mono_wav(wav);
    assert_eq!(pcm.len() % FRAME_SAMPLES, 0);

    let mut processor = LoopbackProcessor::new(SAMPLE_RATE, SAMPLE_RATE).expect("processor");
    let mut decoded = Vec::new();
    for frame in pcm.as_chunks::<FRAME_SAMPLES>().0 {
        processor.feed_capture(frame, &mut decoded).expect("feed");
    }
    assert_eq!(decoded.len(), pcm.len());
    assert!(rms(&decoded) > 0.2, "decoded rms={}", rms(&decoded));
    let peak = decoded
        .iter()
        .fold(0.0f32, |max, sample| max.max(sample.abs()));
    assert!(peak > 0.3, "decoded peak={peak}");
}

#[test]
fn loopback_processor_handles_split_device_rate_input() {
    let mut processor = LoopbackProcessor::new(44_100, 44_100).expect("processor");
    let input: Vec<f32> = (0..44_100)
        .map(|i| (std::f32::consts::TAU * 440.0 * i as f32 / 44_100.0).sin() * 0.4)
        .collect();
    let mut decoded = Vec::new();
    let mut playback = Vec::new();
    let mut all_playback = Vec::new();
    for chunk in input.chunks(313) {
        decoded.clear();
        processor.feed_capture(chunk, &mut decoded).expect("feed");
        if !decoded.is_empty() {
            processor
                .resample_playback(&decoded, &mut playback)
                .expect("resample playback");
            all_playback.extend_from_slice(&playback);
        }
    }
    assert!(all_playback.len() > 40_000, "len={}", all_playback.len());
    assert!(
        rms(&all_playback[2000..]) > 0.1,
        "rms={}",
        rms(&all_playback[2000..])
    );
}

#[test]
fn worker_thread_transfers_simulated_device_rings() {
    let (capture_producer, capture_consumer) = audio_ring(65_536);
    let (playback_producer, playback_consumer) = audio_ring(65_536);
    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = Arc::clone(&stop);

    let worker = thread::spawn(move || {
        run_loopback_worker(
            capture_consumer,
            playback_producer,
            SAMPLE_RATE,
            SAMPLE_RATE,
            worker_stop,
            Arc::new(StreamStatus::default()),
            Arc::new(StreamStatus::default()),
        )
    });

    let input: Vec<f32> = (0..FRAME_SAMPLES * 10)
        .map(|i| (std::f32::consts::TAU * 1000.0 * i as f32 / SAMPLE_RATE as f32).sin() * 0.4)
        .collect();
    let mut sent = 0;
    while sent < input.len() {
        let pushed = capture_producer.push_slice(&input[sent..]);
        sent += pushed;
        if pushed == 0 {
            thread::sleep(Duration::from_millis(2));
        }
    }

    let mut received = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(5);
    while received.len() < input.len() && Instant::now() < deadline {
        let mut batch = [0.0f32; 1024];
        let n = playback_consumer.pop_slice(&mut batch);
        received.extend_from_slice(&batch[..n]);
        if n == 0 {
            thread::sleep(Duration::from_millis(2));
        }
    }
    stop.store(true, Ordering::Relaxed);
    worker
        .join()
        .expect("worker panicked")
        .expect("worker result");

    assert_eq!(received.len(), input.len());
    assert!(rms(&received) > 0.2, "rms={}", rms(&received));
}
