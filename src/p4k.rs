//! Reads single files out of the game's `Data.p4k` archive: a ZIP64 file whose entries are
//! stored or compressed with Zstandard (method 100). Used to read the game's own labels for the
//! actions (key bindings and translations) from the player's install. Nothing is copied out.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};

/// Where the RSI launcher installs the game by default.
pub const DEFAULT_GAME_DIRS: &[&str] = &[
    r"C:\Program Files\Roberts Space Industries\StarCitizen\LIVE",
    r"D:\Program Files\Roberts Space Industries\StarCitizen\LIVE",
    r"C:\Roberts Space Industries\StarCitizen\LIVE",
    r"D:\Roberts Space Industries\StarCitizen\LIVE",
    r"E:\Roberts Space Industries\StarCitizen\LIVE",
];

/// The first `Data.p4k` found in [`DEFAULT_GAME_DIRS`].
pub fn find() -> Option<PathBuf> {
    DEFAULT_GAME_DIRS.iter().map(|d| Path::new(d).join("Data.p4k")).find(|p| p.is_file())
}

struct Entry {
    method: u16,
    compressed: u64,
    size: u64,
    local_header: u64,
}

/// Extracts the files whose path (case-insensitive, `\` or `/`) is in `wanted`, in that order.
/// A file not in the archive is `None`.
pub fn read_files(archive: &Path, wanted: &[&str]) -> Result<Vec<Option<Vec<u8>>>> {
    let mut f = File::open(archive).with_context(|| format!("opening {}", archive.display()))?;
    let wanted: Vec<String> = wanted.iter().map(|w| w.to_lowercase().replace('/', "\\")).collect();
    let mut found: Vec<Option<Entry>> = wanted.iter().map(|_| None).collect();

    // ZIP64 end of central directory, through its locator in the last 64 KiB.
    let len = f.seek(SeekFrom::End(0))?;
    let tail_len = len.min(65_536);
    f.seek(SeekFrom::Start(len - tail_len))?;
    let mut tail = vec![0; tail_len as usize];
    f.read_exact(&mut tail)?;
    let at = tail.windows(4).rposition(|w| w == b"PK\x06\x07").context("not a ZIP64 archive")?;
    let eocd = u64_at(&tail, at + 8);
    f.seek(SeekFrom::Start(eocd))?;
    let mut e = [0u8; 56];
    f.read_exact(&mut e)?;
    if &e[..4] != b"PK\x06\x06" {
        bail!("ZIP64 end record not found");
    }
    let (count, cd_size, cd_offset) = (u64_at(&e, 32), u64_at(&e, 40), u64_at(&e, 48));

    // The central directory: about 460 MB for 1.4 million files, read in one go.
    f.seek(SeekFrom::Start(cd_offset))?;
    let mut cd = vec![0; cd_size as usize];
    f.read_exact(&mut cd)?;
    let mut pos = 0;
    for _ in 0..count {
        if pos + 46 > cd.len() || &cd[pos..pos + 4] != b"PK\x01\x02" {
            bail!("damaged central directory");
        }
        let method = u16_at(&cd, pos + 10);
        let (mut compressed, mut size) = (u32_at(&cd, pos + 20) as u64, u32_at(&cd, pos + 24) as u64);
        let (name_len, extra_len, comment_len) =
            (u16_at(&cd, pos + 28) as usize, u16_at(&cd, pos + 30) as usize, u16_at(&cd, pos + 32) as usize);
        let mut local_header = u32_at(&cd, pos + 42) as u64;
        let name = &cd[pos + 46..pos + 46 + name_len];
        let slot = wanted.iter().position(|w| w.len() == name.len() && w.as_bytes().eq_ignore_ascii_case(name));
        if let Some(slot) = slot {
            // ZIP64 extra field: the 64-bit values for the fields saturated at u32::MAX.
            let extra = &cd[pos + 46 + name_len..pos + 46 + name_len + extra_len];
            let mut j = 0;
            while j + 4 <= extra.len() {
                let (tag, n) = (u16_at(extra, j), u16_at(extra, j + 2) as usize);
                if tag == 1 {
                    let mut k = j + 4;
                    for field in [&mut size, &mut compressed, &mut local_header] {
                        if *field == u32::MAX as u64 && k + 8 <= j + 4 + n {
                            *field = u64_at(extra, k);
                            k += 8;
                        }
                    }
                    break;
                }
                j += 4 + n;
            }
            found[slot] = Some(Entry { method, compressed, size, local_header });
        }
        pos += 46 + name_len + extra_len + comment_len;
    }

    found
        .into_iter()
        .map(|entry| entry.map(|e| extract(&mut f, &e)).transpose())
        .collect()
}

fn extract(f: &mut File, e: &Entry) -> Result<Vec<u8>> {
    f.seek(SeekFrom::Start(e.local_header))?;
    let mut h = [0u8; 30];
    f.read_exact(&mut h)?;
    if &h[..4] != b"PK\x03\x04" {
        bail!("damaged local header");
    }
    let skip = u16_at(&h, 26) as i64 + u16_at(&h, 28) as i64;
    f.seek(SeekFrom::Current(skip))?;
    let mut data = vec![0; e.compressed as usize];
    f.read_exact(&mut data)?;
    match e.method {
        0 => Ok(data),
        100 => {
            let mut out = Vec::with_capacity(e.size as usize);
            ruzstd::decoding::StreamingDecoder::new(data.as_slice())
                .context("zstd")?
                .read_to_end(&mut out)?;
            Ok(out)
        }
        m => bail!("compression method {m} isn't supported"),
    }
}

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}
fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(b[i..i + 4].try_into().unwrap())
}
fn u64_at(b: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(b[i..i + 8].try_into().unwrap())
}
