use std::fs::File;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::Path;

use prism_core::{PrismError, Result};

pub(super) const STORAGE_HINT: &str =
    "check free space and file size limits on the worker's transcode disk";
const LOCAL_HEADER_LIMIT: usize = 256;

#[derive(Clone, Copy)]
pub(super) enum Fragment {
    Init,
    Media,
}

fn incomplete() -> PrismError {
    PrismError::Transcode(format!("incomplete HLS output; {STORAGE_HINT}"))
}

struct BoxHeader {
    kind: [u8; 4],
    size: u64,
    header_size: u64,
}

impl BoxHeader {
    fn read(mut input: impl Read, remaining: u64) -> Option<Self> {
        let mut bytes = [0; 8];
        input.read_exact(&mut bytes).ok()?;
        let (size, header_size) = match u32::from_be_bytes(bytes[..4].try_into().unwrap()) {
            0 => (remaining, 8),
            1 => {
                let mut extended = [0; 8];
                input.read_exact(&mut extended).ok()?;
                (u64::from_be_bytes(extended), 16)
            }
            size => (u64::from(size), 8),
        };
        Some(Self {
            kind: bytes[4..].try_into().unwrap(),
            size,
            header_size,
        })
    }
}

pub struct Mp4Input {
    length: u64,
    next: Option<u64>,
    header: Vec<u8>,
}

impl Mp4Input {
    pub fn new(length: u64) -> Self {
        Self {
            length,
            next: Some(0),
            header: Vec::new(),
        }
    }

    pub fn observe(&mut self, start: u64, bytes: &[u8]) -> Result<()> {
        while let Some(offset) = self.next {
            let remaining = self.length - offset;
            let capacity = remaining.min(16) as usize - self.header.len();
            let wanted = offset + self.header.len() as u64;
            let Some(chunk) = wanted
                .checked_sub(start)
                .and_then(|index| bytes.get(usize::try_from(index).ok()?..))
            else {
                break;
            };
            let count = chunk.len().min(capacity);
            self.header.extend_from_slice(&chunk[..count]);
            let Some(header) = BoxHeader::read(&self.header[..], remaining) else {
                break;
            };
            self.header.clear();
            self.advance(offset, header)?;
        }
        Ok(())
    }

    fn advance(&mut self, offset: u64, header: BoxHeader) -> Result<()> {
        let remaining = self.length - offset;
        if offset == 0 && &header.kind != b"ftyp" {
            self.next = None;
        } else if &header.kind == b"mdat" && header.size > remaining {
            return Err(PrismError::Transcode(
                "incomplete or damaged media input; finish copying or restore the MP4 file".into(),
            ));
        } else {
            self.next = (header.size >= header.header_size && header.size < remaining)
                .then(|| offset + header.size);
        }
        Ok(())
    }

    pub(super) fn check_local(path: &Path) -> Result<()> {
        if !path.symlink_metadata().is_ok_and(|meta| meta.is_file()) {
            return Ok(());
        }
        let Ok(mut file) = File::open(path) else {
            return Ok(());
        };
        let Ok(meta) = file.metadata() else {
            return Ok(());
        };
        let mut input = Self::new(meta.len());
        for _ in 0..LOCAL_HEADER_LIMIT {
            let Some(offset) = input.next else {
                break;
            };
            if file.seek(SeekFrom::Start(offset)).is_err() {
                break;
            }
            let Some(header) = BoxHeader::read(&mut file, input.length - offset) else {
                break;
            };
            input.advance(offset, header)?;
        }
        Ok(())
    }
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
            let BoxHeader {
                kind,
                size,
                header_size,
            } = BoxHeader::read(&mut input, length - offset).ok_or_else(incomplete)?;
            if size < header_size || size > length - offset {
                return Err(incomplete());
            }
            match (self, &kind) {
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
    use super::{Fragment, Mp4Input};

    const INIT: &[u8] = b"\0\0\0\x0cftypiso5\0\0\0\x0cmoovdata";
    const SEGMENT: &[u8] = b"\0\0\0\x08styp\0\0\0\x0cmoofdata\0\0\0\x0cmdataaaa";

    #[test]
    fn input_detects_only_declared_media_past_eof_across_ranges() {
        let extended = b"\0\0\0\x01mdat\0\0\0\0\0\0\0\x14data";
        for media in [extended.as_slice(), b"\0\0\0\x0cmdataaaa"] {
            let bytes = [INIT, b"\0\0\0\x08free", media].concat();
            for end in [bytes.len() - 1, bytes.len()] {
                for split in 0..=end {
                    let mut input = Mp4Input::new(end as u64);
                    let result = input
                        .observe(0, &bytes[..split])
                        .and_then(|_| input.observe(split as u64, &bytes[split..end]));
                    assert_eq!(
                        result.is_ok(),
                        end == bytes.len(),
                        "split={split}, end={end}"
                    );
                }
            }
        }
    }

    #[test]
    fn input_skips_payloads_and_does_not_infer_damage_from_unknown_lengths() {
        for bytes in [
            [INIT, b"\0\0\0\0mdatdata"].concat(),
            [INIT, b"\0\0\0\x10mdat\0\0\0\x20mdat"].concat(),
            [INIT, b"\0\0\0\x20free"].concat(),
            [INIT, b"\0\0\0\x01mdat\0"].concat(),
            [SEGMENT, b"\0\0\0\x20mdat"].concat(),
        ] {
            Mp4Input::new(bytes.len() as u64)
                .observe(0, &bytes)
                .unwrap();
        }
        let mut input = Mp4Input::new(1_048_600);
        input
            .observe(0, b"\0\0\0\x10ftypisom0000\0\x10\0\0moov")
            .unwrap();
        input.observe(524_288, b"\0\0\0\x20mdat").unwrap();
        assert!(input.observe(1_048_592, b"\0\0\0\x20mdat").is_err());
    }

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
