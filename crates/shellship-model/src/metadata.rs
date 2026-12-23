//! What photos, music and videos say about themselves, for new names: when a picture was taken, who sings a song. Only the
//! part of a file with it is read, also of one on a server.

use std::io::{BufReader, Read, Result, Seek, SeekFrom};
use std::sync::Arc;

use shellship_core::farfile::{self, Source};
use shellship_core::os;
use tokio::sync::Semaphore;

use crate::conn::Conn;
use crate::filekind;
use crate::vfs::{FileEntry, Location};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    /// When a photo or a video was taken, as a Unix time.
    pub taken: Option<i64>,
    pub camera: Option<String>,
    /// In pixels.
    pub size: Option<(usize, usize)>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub track: Option<u32>,
}

/// So much of a file is read at most: a damaged one could ask for all of it, or for the same part again and again.
const MOST: u64 = 32 << 20;
const FILES_AT_ONCE: usize = 16;

/// Of these files in the folder `dir`, in their order. A file that can't be read has no facts.
pub async fn of(dir: &Location, files: &[FileEntry]) -> Vec<Facts> {
    let work: Vec<(Location, Option<&'static str>, u64)> = files.iter().map(|f| (dir.join(&f.name), filekind::icon(&f.name).filter(|_| !f.is_dir), f.size)).collect();
    let conn = match dir.server() {
        Some(server) => crate::conn::get(server).await.ok(),
        None => None,
    };
    crate::rt::run(async move {
        let slots = Arc::new(Semaphore::new(FILES_AT_ONCE));
        let tasks: Vec<_> = work.into_iter().map(|(file, kind, size)| tokio::spawn(one(file, kind, size, conn.clone(), slots.clone()))).collect();
        let mut out = Vec::with_capacity(tasks.len());
        for t in tasks {
            // A reader that fails in an unexpected way takes only its own file with it.
            out.push(t.await.unwrap_or_default());
        }
        out
    })
    .await
}

async fn one(file: Location, kind: Option<&'static str>, size: u64, conn: Option<Arc<Conn>>, slots: Arc<Semaphore>) -> Facts {
    let Some(kind) = kind.filter(|k| ["shellship-image", "shellship-audio", "shellship-video"].contains(k)) else { return Facts::default() };
    let _slot = slots.acquire_owned().await;
    let source: Option<Box<dyn Source>> = match (file, conn) {
        (Location::Remote { path, .. }, Some(c)) => farfile::open(&c.session, &path, size).await.ok(),
        (Location::Local(p), _) => crate::rt::blocking(move || std::fs::metadata(&p).is_ok_and(|m| m.is_file()).then(|| std::fs::File::open(&p).ok()).flatten()).await.map(|f| Box::new(f) as _),
        _ => None,
    };
    let Some(source) = source else { return Facts::default() };
    tokio::task::spawn_blocking(move || facts(Short { inner: source, left: MOST }, kind)).await.unwrap_or_default()
}

/// Ends when it has given a certain number of bytes.
struct Short<R> {
    inner: R,
    left: u64,
}

impl<R: Read> Read for Short<R> {
    fn read(&mut self, to: &mut [u8]) -> Result<usize> {
        let most = usize::try_from(self.left).unwrap_or(usize::MAX).min(to.len());
        let n = self.inner.read(&mut to[..most])?;
        self.left -= n as u64;
        Ok(n)
    }
}

impl<R: Seek> Seek for Short<R> {
    fn seek(&mut self, to: SeekFrom) -> Result<u64> {
        self.inner.seek(to)
    }
}

fn facts(file: impl Read + Seek, kind: &str) -> Facts {
    let mut r = BufReader::new(file);
    let mut f = Facts::default();
    match kind {
        "shellship-image" => {
            f.size = imagesize::reader_size(&mut r).ok().map(|s| (s.width, s.height));
            if r.rewind().is_ok() {
                photo(&mut r, &mut f);
            }
        }
        "shellship-audio" => song(&mut r, &mut f),
        _ => {
            let _ = video(&mut r, &mut f);
        }
    }
    f
}

fn photo(r: &mut (impl std::io::BufRead + Seek), f: &mut Facts) {
    use exif::{In, Tag, Value};
    let Ok(all) = exif::Reader::new().read_from_container(r) else { return };
    let text = |tag| match all.get_field(tag, In::PRIMARY).map(|f| &f.value) {
        Some(Value::Ascii(v)) => v.first().map(|t| String::from_utf8_lossy(t).into_owned()),
        _ => None,
    };
    f.taken = [Tag::DateTimeOriginal, Tag::DateTimeDigitized].into_iter().find_map(|t| camera_time(&text(t)?));
    f.camera = text(Tag::Model).and_then(clean);
}

/// "2026:12:23 16:30:05", in the time of the place.
fn camera_time(text: &str) -> Option<i64> {
    let n: Vec<i32> = text.trim().split([':', ' ', '-', 'T']).map(|p| p.parse().ok()).collect::<Option<_>>()?;
    match n[..] {
        // Cameras whose clock was never set write zeros.
        [year @ 1970..=9999, month @ 1..=12, day @ 1..=31, h @ 0..=23, m @ 0..=59, s @ 0..=60] => Some(os::unix_time(year, month - 1, day, [h, m, s])),
        _ => None,
    }
}

fn song(r: &mut (impl Read + Seek), f: &mut Facts) {
    use lofty::config::ParseOptions;
    use lofty::prelude::*;
    let probe = lofty::probe::Probe::new(BufReader::new(r)).options(ParseOptions::new().read_properties(false).read_cover_art(false));
    let Some(file) = probe.guess_file_type().ok().and_then(|p| p.read().ok()) else { return };
    let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) else { return };
    f.title = tag.title().and_then(|t| clean(t.into_owned()));
    f.artist = tag.artist().and_then(|t| clean(t.into_owned()));
    f.album = tag.album().and_then(|t| clean(t.into_owned()));
    f.track = tag.track();
}

fn clean(text: String) -> Option<String> {
    Some(text.trim_matches(|c: char| c.is_whitespace() || c == '\0').to_string()).filter(|t| !t.is_empty())
}

/// MP4 and QuickTime: boxes with a size and a name, `moov` has what is wanted.
fn video(r: &mut (impl Read + Seek), f: &mut Facts) -> Result<()> {
    let end = r.seek(SeekFrom::End(0))?;
    let Some((from, to)) = boxes(r, 0, end)?.into_iter().find(|b| &b.0 == b"moov").map(|b| (b.1, b.2)) else { return Ok(()) };
    for (name, from, to) in boxes(r, from, to)? {
        match &name {
            b"mvhd" => {
                r.seek(SeekFrom::Start(from))?;
                let mut head = [0; 12];
                r.read_exact(&mut head)?;
                let time = if head[0] == 1 { u64::from_be_bytes(head[4..].try_into().expect("8 bytes")) } else { u32::from_be_bytes(head[4..8].try_into().expect("4 bytes")).into() };
                // Seconds since 1904. Without a time it is 0.
                f.taken = i64::try_from(time).ok().and_then(|t| t.checked_sub(2_082_844_800)).filter(|t| *t > 0);
            }
            b"trak" => {
                for (_, from, to) in boxes(r, from, to)?.into_iter().filter(|b| &b.0 == b"tkhd") {
                    r.seek(SeekFrom::Start(to.saturating_sub(8).max(from)))?;
                    let mut size = [0; 8];
                    r.read_exact(&mut size)?;
                    let side = |i: usize| usize::from(u16::from_be_bytes([size[i], size[i + 1]]));
                    // The sound has none.
                    if side(0) > 0 && side(4) > 0 && f.size.is_none() {
                        f.size = Some((side(0), side(4)));
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Name, begin and end of the content of each box.
fn boxes(r: &mut (impl Read + Seek), mut at: u64, end: u64) -> Result<Vec<([u8; 4], u64, u64)>> {
    let mut out = Vec::new();
    // More than any real file has beside each other.
    while at + 8 <= end && out.len() < 1000 {
        r.seek(SeekFrom::Start(at))?;
        let mut head = [0; 8];
        r.read_exact(&mut head)?;
        let mut begin = at + 8;
        let size = match u32::from_be_bytes(head[..4].try_into().expect("4 bytes")) {
            0 => end - at,
            1 => {
                let mut long = [0; 8];
                r.read_exact(&mut long)?;
                begin += 8;
                u64::from_be_bytes(long)
            }
            n => n.into(),
        };
        let Some(next) = at.checked_add(size).filter(|n| *n >= begin && *n <= end) else { break };
        out.push((head[4..].try_into().expect("4 bytes"), begin, next));
        at = next;
    }
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Cursor;

    use super::*;

    /// A photo with the size, the camera and the time, and nothing to see.
    pub(crate) fn a_photo(time: &str) -> Vec<u8> {
        let mut tiff = b"II*\0\x08\0\0\0\x02\0".to_vec();
        let entry = |tag: u16, kind: u16, count: u32, value: u32| [tag.to_le_bytes().as_slice(), &kind.to_le_bytes(), &count.to_le_bytes(), &value.to_le_bytes()].concat();
        // The first list has the model and says where the second one is, which has the time.
        tiff.extend(entry(0x0110, 2, 6, 38));
        tiff.extend(entry(0x8769, 4, 1, 44));
        tiff.extend([0; 4]);
        tiff.extend(b"X 100\0");
        tiff.extend(1u16.to_le_bytes());
        tiff.extend(entry(0x9003, 2, 20, 62));
        tiff.extend([0; 4]);
        tiff.extend(time.as_bytes());
        tiff.push(0);
        let mut out = b"\xff\xd8\xff\xe1".to_vec();
        out.extend(u16::try_from(tiff.len() + 8).unwrap().to_be_bytes());
        out.extend(b"Exif\0\0");
        out.extend(tiff);
        out.extend(b"\xff\xc0\0\x0b\x08\x01\xe0\x02\x80\x01\x01\x11\0\xff\xd9");
        out
    }

    fn boxed(name: &[u8; 4], content: &[u8]) -> Vec<u8> {
        [&u32::try_from(content.len() + 8).unwrap().to_be_bytes(), name.as_slice(), content].concat()
    }

    #[test]
    fn photos() {
        let f = facts(Cursor::new(a_photo("2024:07:09 08:05:03")), "shellship-image");
        assert_eq!(f, Facts { taken: Some(os::unix_time(2024, 6, 9, [8, 5, 3])), camera: Some("X 100".into()), size: Some((640, 480)), ..Facts::default() });
        assert_eq!(facts(Cursor::new(a_photo("0000:00:00 00:00:00")), "shellship-image").taken, None);
        assert_eq!(facts(Cursor::new(b"no picture at all".to_vec()), "shellship-image"), Facts::default());
    }

    fn a_song() -> Vec<u8> {
        let frame = |id: &str, text: &str| [id.as_bytes(), &u32::try_from(text.len() + 1).unwrap().to_be_bytes(), &[0, 0, 3], text.as_bytes()].concat();
        let frames = [frame("TIT2", "Öl/Wasser"), frame("TPE1", " Band "), frame("TALB", "One"), frame("TRCK", "7/12")].concat();
        let mut file = b"ID3\x03\0\0".to_vec();
        // Seven bits in each byte.
        file.extend([0, 0, (frames.len() >> 7) as u8, (frames.len() & 127) as u8]);
        file.extend(frames);
        let mut sound = vec![0xff, 0xfb, 0x90, 0];
        sound.resize(417, 0);
        file.extend(sound.repeat(4));
        file
    }

    #[test]
    fn songs() {
        let f = facts(Cursor::new(a_song()), "shellship-audio");
        assert_eq!((f.title.as_deref(), f.artist.as_deref(), f.album.as_deref(), f.track), (Some("Öl/Wasser"), Some("Band"), Some("One"), Some(7)));
    }

    fn a_video() -> Vec<u8> {
        let time = u32::try_from(1_700_000_000i64 + 2_082_844_800).unwrap();
        let mvhd = boxed(b"mvhd", &[&[0; 4], time.to_be_bytes().as_slice(), &[0; 92]].concat());
        let track = |w: u16, h: u16| boxed(b"trak", &boxed(b"tkhd", &[&[0; 76], w.to_be_bytes().as_slice(), &[0; 2], &h.to_be_bytes(), &[0; 2]].concat()));
        [boxed(b"ftyp", b"isom"), boxed(b"mdat", &[0; 200]), boxed(b"moov", &[mvhd, track(0, 0), track(1920, 1080)].concat())].concat()
    }

    #[test]
    fn videos() {
        let f = facts(Cursor::new(a_video()), "shellship-video");
        assert_eq!((f.taken, f.size), (Some(1_700_000_000), Some((1920, 1080))));
    }

    /// Whoever wrote the file: reading it ends, and nothing panics.
    #[test]
    fn damaged_media() {
        let mut seed = 1u64;
        let mut some = |below: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % below
        };
        for (file, kind) in [(a_photo("2024:07:09 08:05:03"), "shellship-image"), (a_song(), "shellship-audio"), (a_video(), "shellship-video")] {
            for n in 0..20_000 {
                let mut bad = file.clone();
                for _ in 0..=some(4) {
                    let at = some(bad.len());
                    bad[at] = [0, 1, 0x7f, 0x80, 0xff, some(256) as u8][some(6)];
                }
                if n % 4 == 0 {
                    bad.truncate(some(bad.len()));
                }
                facts(Cursor::new(bad), kind);
            }
        }
    }

    #[test]
    fn no_more_than_allowed() {
        let mut out = Vec::new();
        Short { inner: std::io::repeat(1), left: 10 }.read_to_end(&mut out).unwrap();
        assert_eq!(out.len(), 10);
    }
}
