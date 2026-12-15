//! Bounded block matching and the blocks-v1 snapshot wire format.
use crate::{protocol::MAX_SNAPSHOT_BYTES, Result, SyncError};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};

pub(crate) const MANIFEST_PATH: &str = "/catalogue/manifest";
pub(crate) const BLOCKS_PATH: &str = "/catalogue/blocks";
pub(crate) const CAPABILITY: &str = "incremental=blocks-v1";
pub(crate) const BLOCK_SIZE: usize = 4096;
pub(crate) const BATCH_SIZE: usize = 64 * 1024 * 1024 / BLOCK_SIZE;
pub(crate) const MAX_REQUEST_BYTES: usize = 128 * 1024;
pub(crate) const MAX_RESPONSE_BYTES: usize = BATCH_SIZE * BLOCK_SIZE;
const MANIFEST_MAGIC: &[u8] = b"ICAM1\0";
const REQUEST_MAGIC: &[u8] = b"ICAB1\0";
const DIGEST_BYTES: usize = 32;
pub(crate) const MAX_MANIFEST_BYTES: usize = MANIFEST_MAGIC.len()
    + 8
    + DIGEST_BYTES
    + (MAX_SNAPSHOT_BYTES / BLOCK_SIZE as u64) as usize * DIGEST_BYTES;
type DigestBytes = [u8; DIGEST_BYTES];

pub(crate) struct Manifest {
    pub size: u64,
    pub digest: DigestBytes,
    hashes: Vec<DigestBytes>,
}

fn malformed() -> SyncError {
    SyncError::Protocol("invalid incremental catalogue message".into())
}

fn block_count(size: u64) -> Result<usize> {
    if size == 0 || size > MAX_SNAPSHOT_BYTES {
        return Err(malformed());
    }
    usize::try_from(size.div_ceil(BLOCK_SIZE as u64)).map_err(|_| malformed())
}

fn block_len(size: u64, offset: u64) -> usize {
    size.saturating_sub(offset).min(BLOCK_SIZE as u64) as usize
}

impl Manifest {
    pub fn read(source: &mut impl Read, size: u64) -> Result<Self> {
        let count = block_count(size)?;
        let mut hashes = Vec::with_capacity(count);
        let mut digest = Sha256::new();
        let mut buffer = [0; BLOCK_SIZE];
        for index in 0..count {
            let len = block_len(size, index as u64 * BLOCK_SIZE as u64);
            let bytes = buffer.get_mut(..len).ok_or_else(malformed)?;
            source.read_exact(bytes)?;
            digest.update(&*bytes);
            hashes.push(Sha256::digest(bytes).into());
        }
        Ok(Self {
            size,
            digest: digest.finalize().into(),
            hashes,
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(MANIFEST_MAGIC);
        bytes.extend_from_slice(&self.size.to_le_bytes());
        bytes.extend_from_slice(&self.digest);
        for hash in &self.hashes {
            bytes.extend_from_slice(hash);
        }
        bytes
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let rest = bytes.strip_prefix(MANIFEST_MAGIC).ok_or_else(malformed)?;
        let (size, rest) = rest.split_first_chunk::<8>().ok_or_else(malformed)?;
        let size = u64::from_le_bytes(*size);
        let count = block_count(size)?;
        let (digest, hashes) = rest
            .split_first_chunk::<DIGEST_BYTES>()
            .ok_or_else(malformed)?;
        if hashes.len() != count * DIGEST_BYTES {
            return Err(malformed());
        }
        Ok(Self {
            size,
            digest: *digest,
            hashes: hashes.as_chunks::<DIGEST_BYTES>().0.to_vec(),
        })
    }

    pub fn range(&self, index: u32) -> Result<(u64, usize)> {
        if self.hashes.get(index as usize).is_none() {
            return Err(malformed());
        }
        let offset = u64::from(index) * BLOCK_SIZE as u64;
        Ok((offset, block_len(self.size, offset)))
    }

    pub fn offsets(
        &self,
        local: &mut (impl Read + Seek),
        local_size: u64,
    ) -> Result<Vec<Option<u64>>> {
        block_count(local_size)?;
        let mut found: HashMap<(DigestBytes, usize), u64> = HashMap::new();
        local.rewind()?;
        let mut buffer = [0; BLOCK_SIZE];
        for offset in (0..local_size).step_by(BLOCK_SIZE) {
            let len = block_len(local_size, offset);
            let bytes = buffer.get_mut(..len).ok_or_else(malformed)?;
            local.read_exact(bytes)?;
            found
                .entry((Sha256::digest(bytes).into(), len))
                .or_insert(offset);
        }
        Ok(self
            .hashes
            .iter()
            .enumerate()
            .map(|(index, hash)| {
                let len = block_len(self.size, index as u64 * BLOCK_SIZE as u64);
                found.get(&(*hash, len)).copied()
            })
            .collect())
    }

    pub fn write_block(
        &self,
        target: &mut (impl Write + Seek),
        index: u32,
        bytes: &[u8],
    ) -> Result<()> {
        let (offset, len) = self.range(index)?;
        let digest: DigestBytes = Sha256::digest(bytes).into();
        if bytes.len() != len || self.hashes.get(index as usize) != Some(&digest) {
            return Err(SyncError::Integrity("catalogue block hash mismatch".into()));
        }
        target.seek(SeekFrom::Start(offset))?;
        target.write_all(bytes)?;
        Ok(())
    }

    pub fn verify(&self, target: &mut (impl Read + Seek)) -> Result<()> {
        target.rewind()?;
        let mut digest = Sha256::new();
        let bytes = std::io::copy(&mut target.take(self.size + 1), &mut digest)?;
        let actual: DigestBytes = digest.finalize().into();
        if bytes != self.size || actual != self.digest {
            return Err(SyncError::Integrity(
                "reconstructed catalogue hash mismatch".into(),
            ));
        }
        Ok(())
    }
}

pub(crate) fn encode_request(digest: &DigestBytes, indexes: &[u32]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(REQUEST_MAGIC);
    bytes.extend_from_slice(digest);
    for index in indexes {
        bytes.extend_from_slice(&index.to_le_bytes());
    }
    bytes
}

pub(crate) fn decode_request(bytes: &[u8]) -> Result<(DigestBytes, Vec<u32>)> {
    let rest = bytes.strip_prefix(REQUEST_MAGIC).ok_or_else(malformed)?;
    let (digest, indexes) = rest
        .split_first_chunk::<DIGEST_BYTES>()
        .ok_or_else(malformed)?;
    let (entries, remainder) = indexes.as_chunks::<4>();
    if entries.is_empty() || entries.len() > BATCH_SIZE || !remainder.is_empty() {
        return Err(malformed());
    }
    let indexes: Vec<_> = entries.iter().copied().map(u32::from_le_bytes).collect();
    if !indexes.is_sorted_by(|left, right| left < right) {
        return Err(malformed());
    }
    Ok((*digest, indexes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn moved_duplicate_and_partial_blocks_reconstruct_exact_bytes() {
        let a = [1; BLOCK_SIZE];
        let b = [2; BLOCK_SIZE];
        let missing = [3; BLOCK_SIZE];
        let tail = [4; 17];
        let local = [a.as_slice(), b.as_slice(), &tail].concat();
        let wanted = [b.as_slice(), a.as_slice(), b.as_slice(), &missing, &tail].concat();
        let manifest = Manifest::read(&mut wanted.as_slice(), wanted.len() as u64).unwrap();
        let wire = manifest.encode();
        let manifest = Manifest::decode(&wire).unwrap();
        for short in 0..wire.len() {
            assert!(Manifest::decode(&wire[..short]).is_err());
        }
        let offsets = manifest
            .offsets(&mut Cursor::new(&local), local.len() as u64)
            .unwrap();
        assert_eq!(
            offsets,
            [
                Some(BLOCK_SIZE as u64),
                Some(0),
                Some(BLOCK_SIZE as u64),
                None,
                Some((2 * BLOCK_SIZE) as u64)
            ]
        );

        let mut staged = Cursor::new(Vec::new());
        for (index, offset) in offsets.into_iter().enumerate() {
            let (_, len) = manifest.range(index as u32).unwrap();
            let bytes = offset.map_or(missing.as_slice(), |offset| {
                &local[offset as usize..][..len]
            });
            manifest
                .write_block(&mut staged, index as u32, bytes)
                .unwrap();
        }
        assert!(manifest.write_block(&mut staged, 3, &a).is_err());
        manifest.verify(&mut staged).unwrap();
        assert_eq!(staged.into_inner(), wanted);
    }

    #[test]
    fn checked_requests_require_order_and_exact_index_encoding() {
        let digest = [1; DIGEST_BYTES];
        for indexes in [&[][..], &[1, 1], &[2, 1], &vec![0; BATCH_SIZE + 1]] {
            assert!(decode_request(&encode_request(&digest, indexes)).is_err());
        }
        let mut bytes = encode_request(&digest, &[0, 1]);
        assert_eq!(decode_request(&bytes).unwrap(), (digest, vec![0, 1]));
        bytes.push(0);
        assert!(decode_request(&bytes).is_err());
    }
}
