//! Bounded background decoding for visible grid thumbnails.
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError};

const QUEUE_CAPACITY: usize = 16;
pub(super) const MAX_ENCODED_BYTES: usize = 8 * 1024 * 1024;
const MAX_EDGE: u32 = 1024;

struct Request {
    id: i64,
    token: u64,
    generation: u64,
    bytes: Vec<u8>,
    orientation: Option<i64>,
}

pub(super) struct Decoded {
    pub id: i64,
    pub token: u64,
    pub generation: u64,
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

pub(super) struct Loader {
    sender: Option<SyncSender<Request>>,
    results: Receiver<Option<Decoded>>,
    generation: u64,
    pending: usize,
    next_token: u64,
}

impl Loader {
    pub fn new() -> Self {
        let (sender, requests) = mpsc::sync_channel(QUEUE_CAPACITY);
        let (results, receiver) = mpsc::sync_channel(QUEUE_CAPACITY);
        let sender = match std::thread::Builder::new()
            .name("icatalog-thumbnail-decode".into())
            .spawn(move || {
                while let Ok(request) = requests.recv() {
                    if results.send(decode(request)).is_err() {
                        break;
                    }
                }
            }) {
            Ok(_) => Some(sender),
            Err(_) => None,
        };
        Self {
            sender,
            results: receiver,
            generation: 0,
            pending: 0,
            next_token: 0,
        }
    }

    pub fn submit(&mut self, id: i64, bytes: Vec<u8>, orientation: Option<i64>) -> Option<u64> {
        if !self.has_capacity() {
            return None;
        }
        let Some(sender) = &self.sender else {
            return None;
        };
        let token = self.next_token.wrapping_add(1);
        match sender.try_send(Request {
            id,
            token,
            generation: self.generation,
            bytes,
            orientation,
        }) {
            Ok(()) => {
                self.pending = self.pending.saturating_add(1);
                self.next_token = token;
                Some(token)
            }
            Err(TrySendError::Full(_)) => None,
            Err(TrySendError::Disconnected(_)) => {
                self.sender = None;
                None
            }
        }
    }

    pub fn poll(&mut self) -> Vec<Decoded> {
        let mut ready = Vec::new();
        for _ in 0..QUEUE_CAPACITY * 2 {
            match self.results.try_recv() {
                Ok(result) => {
                    self.pending = self.pending.saturating_sub(1);
                    if let Some(result) = result.filter(|r| r.generation == self.generation) {
                        ready.push(result);
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.sender = None;
                    self.pending = 0;
                    break;
                }
            }
        }
        ready
    }

    pub fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn is_pending(&self) -> bool {
        self.pending > 0
    }

    pub fn is_available(&self) -> bool {
        self.sender.is_some()
    }

    pub fn has_capacity(&self) -> bool {
        self.sender.is_some() && self.pending < QUEUE_CAPACITY
    }
}

fn decode(request: Request) -> Option<Decoded> {
    if request.bytes.len() > MAX_ENCODED_BYTES {
        return None;
    }
    let image =
        icatalog_media::decode_thumbnail_rgba_with_orientation(&request.bytes, request.orientation)
            .ok()?;
    if image.width > MAX_EDGE || image.height > MAX_EDGE {
        return None;
    }
    Some(Decoded {
        id: request.id,
        token: request.token,
        generation: request.generation,
        width: usize::try_from(image.width).ok()?,
        height: usize::try_from(image.height).ok()?,
        rgba: image.rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_and_hostile_results_are_bounded() {
        let mut loader = Loader::new();
        let mut bmp = vec![0; 58];
        bmp[0..2].copy_from_slice(b"BM");
        bmp[2..6].copy_from_slice(&58_u32.to_le_bytes());
        bmp[10..14].copy_from_slice(&54_u32.to_le_bytes());
        bmp[14..18].copy_from_slice(&40_u32.to_le_bytes());
        bmp[18..22].copy_from_slice(&1_u32.to_le_bytes());
        bmp[22..26].copy_from_slice(&1_u32.to_le_bytes());
        bmp[26..28].copy_from_slice(&1_u16.to_le_bytes());
        bmp[28..30].copy_from_slice(&24_u16.to_le_bytes());
        bmp[54..57].copy_from_slice(&[30, 20, 10]);
        assert!(loader.submit(1, bmp.clone(), None).is_some());
        loader.invalidate();
        assert!(loader
            .submit(2, vec![0; MAX_ENCODED_BYTES + 1], None)
            .is_some());
        assert!(loader.submit(3, bmp, None).is_some());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let mut ready = Vec::new();
        while loader.is_pending() && std::time::Instant::now() < deadline {
            ready.extend(loader.poll());
            std::thread::yield_now();
        }
        assert!(!loader.is_pending());
        assert_eq!(ready.len(), 1);
        assert_eq!(ready[0].id, 3);
        assert_eq!((ready[0].width, ready[0].height), (1, 1));
    }

    #[test]
    fn full_queue_refuses_requests_before_the_caller_reads_more_blobs() {
        let mut loader = Loader::new();
        for id in 0..QUEUE_CAPACITY {
            assert!(loader.has_capacity());
            assert!(loader
                .submit(id as i64, b"bad image".to_vec(), None)
                .is_some());
        }
        assert!(!loader.has_capacity());
        assert!(loader.submit(99, b"bad image".to_vec(), None).is_none());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while !loader.has_capacity() && std::time::Instant::now() < deadline {
            loader.poll();
            std::thread::yield_now();
        }
        assert!(loader.has_capacity());
    }
}
