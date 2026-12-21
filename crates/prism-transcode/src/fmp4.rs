use std::fs::File;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::Path;

use prism_core::{PrismError, Result};

pub(super) const STORAGE_HINT: &str =
    "check free space and file size limits on the worker's transcode disk";

#[derive(Clone, Copy)]
pub(super) enum Fragment {
    Init,
    Media,
}

fn incomplete() -> PrismError {
    PrismError::Transcode(format!("incomplete HLS output; {STORAGE_HINT}"))
}

impl Fragment {
    pub(super) fn file_bytes(self, path: &Path) -> Result<u64> {
        let file = File::open(path).map_err(|_| incomplete())?;
        let size = file.metadata().map_err(|_| incomplete())?.len();
        self.check(file, size)?;
        Ok(size)
    }

    pub(super) fn check_bytes(self, bytes: &[u8]) -> Result<()> {
        self.check(Cursor::new(bytes), bytes.len() as u64)
    }

    fn check(self, mut input: impl Read + Seek, length: u64) -> Result<()> {
        let mut offset = 0;
        let mut pending = false;
        let mut complete = false;
        while offset < length {
            input
                .seek(SeekFrom::Start(offset))
                .map_err(|_| incomplete())?;
            let mut header = [0; 8];
            input.read_exact(&mut header).map_err(|_| incomplete())?;
            let (size, header_size) = match u32::from_be_bytes(header[..4].try_into().unwrap()) {
                0 => (length - offset, 8),
                1 => {
                    let mut extended = [0; 8];
                    input.read_exact(&mut extended).map_err(|_| incomplete())?;
                    (u64::from_be_bytes(extended), 16)
                }
                size => (u64::from(size), 8),
            };
            if size < header_size || size > length - offset {
                return Err(incomplete());
            }
            match (self, &header[4..]) {
                (Self::Init, b"ftyp") | (Self::Media, b"moof") => {
                    if pending || size == header_size {
                        return Err(incomplete());
                    }
                    pending = true;
                }
                (Self::Init, b"moov") | (Self::Media, b"mdat") => {
                    if !pending || size == header_size {
                        return Err(incomplete());
                    }
                    pending = false;
                    complete = true;
                }
                _ => {}
            }
            offset += size;
        }
        if !complete || pending {
            return Err(incomplete());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Fragment;

    const INIT: &[u8] = b"\0\0\0\x0cftypiso5\0\0\0\x0cmoovdata";
    const SEGMENT: &[u8] = b"\0\0\0\x08styp\0\0\0\x0cmoofdata\0\0\0\x0cmdataaaa";

    #[test]
    fn accepts_extra_boxes_multiple_fragments_and_large_or_final_sizes() {
        Fragment::Init.check_bytes(INIT).unwrap();
        let extended = b"\0\0\0\x01mdat\0\0\0\0\0\0\0\x14data";
        let final_box = b"\0\0\0\0mdatdata";
        for media in [extended.as_slice(), final_box.as_slice()] {
            let bytes = [SEGMENT, b"\0\0\0\x08free", &SEGMENT[..20], media].concat();
            Fragment::Media.check_bytes(&bytes).unwrap();
        }
    }

    #[test]
    fn rejects_short_headers_payloads_and_unpaired_boxes() {
        for (kind, data) in [(Fragment::Init, INIT), (Fragment::Media, SEGMENT)] {
            for end in 0..data.len() {
                assert!(kind.check_bytes(&data[..end]).is_err(), "end={end}");
            }
        }
        assert!(Fragment::Init.check_bytes(SEGMENT).is_err());
        assert!(Fragment::Media.check_bytes(INIT).is_err());
        assert!(Fragment::Media.check_bytes(&SEGMENT[20..]).is_err());
        for tail in [
            &SEGMENT[..20],
            b"\0\0\0\x07free",
            b"\0\0\0\x01free",
            b"\0\0\0\x01free\0\0\0\0\0\0\0\x0f",
            b"\0\0\0\x01free\xff\xff\xff\xff\xff\xff\xff\xff",
            b"\0\0\0\x0cmoofdata\0\0\0\x08mdat",
        ] {
            assert!(Fragment::Media
                .check_bytes(&[SEGMENT, tail].concat())
                .is_err());
        }
    }
}
