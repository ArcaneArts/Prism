use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use prism_core::{PrismError, Result};

const HASH_CHUNK: usize = 65_536;

/// Computes the classic OpenSubtitles 64-bit video hash from `file_size`, the first 64 KiB,
/// and the last 64 KiB. Works cleanly with only 2 tiny range reads even over encrypted S3!
pub fn compute_opensubtitles_hash(file_size: u64, head: &[u8], tail: &[u8]) -> String {
    let mut hash: u64 = file_size;
    for chunk in head.chunks_exact(8) {
        hash = hash.wrapping_add(u64::from_le_bytes(chunk.try_into().unwrap()));
    }
    for chunk in tail.chunks_exact(8) {
        hash = hash.wrapping_add(u64::from_le_bytes(chunk.try_into().unwrap()));
    }
    format!("{hash:016x}")
}

pub fn compute_opensubtitles_hash_from_file(path: &Path) -> Result<(String, String)> {
    file_hashes(path, true)
}

pub fn compute_edge_hashes_from_file(path: &Path) -> Result<(String, String)> {
    file_hashes(path, false)
}

fn file_hashes(path: &Path, include_middle: bool) -> Result<(String, String)> {
    let mut f = File::open(path).map_err(|e| {
        PrismError::Media(format!("open failed for hashing {}: {e}", path.display()))
    })?;
    let size = f
        .metadata()
        .map_err(|e| PrismError::Media(format!("metadata failed: {e}")))?
        .len();

    let head_len = (size as usize).min(HASH_CHUNK);
    let mut head = vec![0u8; head_len];
    f.read_exact(&mut head)
        .map_err(|e| PrismError::Media(format!("read head failed: {e}")))?;

    let mid_offset = size / 2;
    let mid_len = if include_middle {
        ((size - mid_offset) as usize).min(HASH_CHUNK)
    } else {
        0
    };
    let mut mid = vec![0u8; mid_len];
    if mid_len > 0 {
        f.seek(SeekFrom::Start(mid_offset))
            .map_err(|e| PrismError::Media(format!("seek mid failed: {e}")))?;
        f.read_exact(&mut mid)
            .map_err(|e| PrismError::Media(format!("read mid failed: {e}")))?;
    }

    let tail_offset = size.saturating_sub(HASH_CHUNK as u64);
    let tail_len = (size - tail_offset) as usize;
    let mut tail = vec![0u8; tail_len];
    if tail_len > 0 {
        f.seek(SeekFrom::Start(tail_offset))
            .map_err(|e| PrismError::Media(format!("seek tail failed: {e}")))?;
        f.read_exact(&mut tail)
            .map_err(|e| PrismError::Media(format!("read tail failed: {e}")))?;
    }

    let os_hash = compute_opensubtitles_hash(size, &head, &tail);
    let mut b3 = blake3::Hasher::new();
    b3.update(&size.to_le_bytes());
    b3.update(&head);
    b3.update(&mid);
    b3.update(&tail);
    let fingerprint = hex::encode(&b3.finalize().as_bytes()[..16]);

    Ok((os_hash, fingerprint))
}
