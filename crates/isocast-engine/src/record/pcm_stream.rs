//! Raw program audio for local live captioning, translation, and dubbing.
//!
//! This is a read-only monitor mix. It has its own bounded queue and never
//! changes or backpressures the recording mixer.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use super::{Packet, ProgramTapSource};
use crate::{Platform, Time};

const QUEUE: usize = super::mix::MONITOR_BURST;
const CHUNKS: usize = 64;

/// One interleaved program audio chunk.
#[derive(Debug, Clone)]
pub struct PcmChunk {
    pub pts: Time,
    pub samples: Vec<f32>,
}

/// A live stream of raw 48 kHz stereo program audio chunks.
pub struct PcmFeed {
    pub chunks: mpsc::Receiver<PcmChunk>,
    pub(super) stop: Arc<AtomicBool>,
    pub(super) thread: Option<JoinHandle<()>>,
}

impl Drop for PcmFeed {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // A producer can be blocked in `send` when the bounded chunk queue
        // is full (for example while a speech worker is stopping). Close
        // the receiver before joining so that `send` returns immediately
        // instead of waiting forever on a consumer that is already gone.
        let closed = mpsc::channel::<PcmChunk>().1;
        drop(std::mem::replace(&mut self.chunks, closed));
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub(super) fn watch<P: Platform>(source: ProgramTapSource<P>) -> anyhow::Result<PcmFeed> {
    let initial = source.tap(QUEUE, Arc::new(std::sync::atomic::AtomicU64::new(0)))?;
    let (tx, chunks) = mpsc::sync_channel::<PcmChunk>(CHUNKS);
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = stop.clone();
    let thread = thread::Builder::new()
        .name("program-pcm".into())
        .spawn(move || {
            let mut tap = Some(initial);
            while !thread_stop.load(Ordering::SeqCst) && !source.stopped() {
                let packet = match tap
                    .as_ref()
                    .expect("attached program audio")
                    .packets
                    .recv_timeout(Duration::from_millis(50))
                {
                    Ok(packet) => packet,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        // A graph change can replace the output routes.
                        tap = None;
                        for attempt in 0..20 {
                            if thread_stop.load(Ordering::SeqCst) || source.stopped() {
                                break;
                            }
                            match source.tap(QUEUE, Arc::new(std::sync::atomic::AtomicU64::new(0)))
                            {
                                Ok(next) => {
                                    tap = Some(next);
                                    break;
                                }
                                Err(_) if attempt < 19 => {
                                    thread::sleep(Duration::from_millis(100));
                                }
                                Err(_) => {}
                            }
                        }
                        if tap.is_none() {
                            break;
                        }
                        continue;
                    }
                };
                let Packet::Audio {
                    track: 0,
                    samples,
                    pts,
                    ..
                } = packet
                else {
                    continue;
                };
                let chunk = PcmChunk {
                    pts,
                    samples: samples.to_vec(),
                };
                if tx.send(chunk).is_err() {
                    break;
                }
            }
        })?;
    Ok(PcmFeed {
        chunks,
        stop,
        thread: Some(thread),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropping_a_full_feed_closes_the_channel_and_joins_its_producer() {
        let (tx, chunks) = mpsc::sync_channel::<PcmChunk>(1);
        tx.send(PcmChunk {
            pts: Time::from_nanos(0),
            samples: vec![0.0, 0.0],
        })
        .unwrap();
        let done = Arc::new(AtomicBool::new(false));
        let thread_done = done.clone();
        let thread = thread::Builder::new()
            .name("pcm-feed-test".into())
            .spawn(move || {
                // Fills the queue, then blocks in send until the receiver closes.
                let _ = tx.send(PcmChunk {
                    pts: Time::from_nanos(1),
                    samples: vec![0.0, 0.0],
                });
                thread_done.store(true, Ordering::SeqCst);
            })
            .unwrap();
        thread::sleep(Duration::from_millis(20));
        let feed = PcmFeed {
            chunks,
            stop: Arc::new(AtomicBool::new(false)),
            thread: Some(thread),
        };
        drop(feed);
        assert!(done.load(Ordering::SeqCst));
    }
}
