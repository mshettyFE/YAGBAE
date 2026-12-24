//! The commands that touch files (`shot`, `save`, and `replay`'s reads): a bare name inside the
//! session's directory, never a path. The directory is created on first use.

use std::path::{Path, PathBuf};

use yagbae_core::{Frame, SCREEN_HEIGHT, SCREEN_WIDTH};

use crate::monitor::Refusal;
use crate::session::Session;

/// `shot`: the current frame as a PNG at `<dir>/<name>.png`. Returns the path it wrote.
pub fn shot(session: &mut Session, name: &str) -> Result<String, Refusal> {
    let path = file_path(&session.dir, name, "png")?;
    let bytes = {
        let frame = session.gba.frame();
        png(frame).map_err(|error| Refusal::new(format!("couldn't encode the frame: {error}")))?
    };
    write(&path, &bytes)?;
    Ok(path.display().to_string())
}

/// `save`: the backup's contents at `<dir>/<name>.sav`, or a refusal when there's no backup.
/// Returns the path it wrote.
pub fn save(session: &Session, name: &str) -> Result<String, Refusal> {
    let path = file_path(&session.dir, name, "sav")?;
    let Some(backup) = session.gba.save() else {
        return Err(Refusal::new("this cartridge has no backup to save"));
    };
    write(&path, backup)?;
    Ok(path.display().to_string())
}

/// The path a command's `<name>` names: a bare file name (no `/`, `\` or `..`), joined onto the
/// session's directory and given `extension`. Anything else is refused, so a command can't
/// leave the directory.
pub fn file_path(dir: &Path, name: &str, extension: &str) -> Result<PathBuf, Refusal> {
    if name.is_empty() || name.contains('/') || name.contains('\\') || name.contains("..") {
        return Err(Refusal::new(format!("`{name}` isn't a bare file name")));
    }
    Ok(dir.join(name).with_extension(extension))
}

/// Read a file whole, or why not.
pub fn read(path: &Path) -> Result<Vec<u8>, Refusal> {
    std::fs::read(path).map_err(|error| Refusal::new(format!("couldn't read {}: {error}", path.display())))
}

/// Write `bytes`, creating the directory on first use.
fn write(path: &Path, bytes: &[u8]) -> Result<(), Refusal> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| Refusal::new(format!("couldn't create {}: {error}", parent.display())))?;
    }
    std::fs::write(path, bytes).map_err(|error| Refusal::new(format!("couldn't write {}: {error}", path.display())))
}

/// The frame as an 8-bit RGB PNG: BGR555 widened by `Frame::rgb8`, the same colours the
/// frontend shows.
fn png(frame: &Frame) -> Result<Vec<u8>, png::EncodingError> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, SCREEN_WIDTH as u32, SCREEN_HEIGHT as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        let pixels: Vec<u8> = frame.pixels().iter().flat_map(|&pixel| Frame::rgb8(pixel)).collect();
        writer.write_image_data(&pixels)?;
        writer.finish()?;
    }
    Ok(bytes)
}

/// Interleaved stereo 16-bit PCM as a WAV (RIFF): a 44-byte header, then the samples. Written
/// whole, like the PNG.
///
/// The size is `44 + samples.len() * 2` bytes, and the frame count bounds it (`wav`'s `frames`),
/// so a dump can't run away.
pub fn wav(path: &Path, sample_rate: u32, samples: &[i16]) -> Result<(), Refusal> {
    let block_align = 4u16; // two channels, 16 bits each
    let byte_rate = sample_rate * u32::from(block_align);
    let data_len = (samples.len() * size_of::<i16>()) as u32;
    let mut bytes = Vec::with_capacity(44 + data_len as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes()); // fmt chunk size
    bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
    bytes.extend_from_slice(&2u16.to_le_bytes()); // stereo
    bytes.extend_from_slice(&sample_rate.to_le_bytes());
    bytes.extend_from_slice(&byte_rate.to_le_bytes());
    bytes.extend_from_slice(&block_align.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_len.to_le_bytes());
    for &sample in samples {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    write(path, &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use yagbae_core::Gba;

    const B_SELF: u32 = 0xEAFF_FFFE; // b .

    fn session(name: &str) -> Session {
        let dir = std::env::temp_dir().join(format!("yagbae-headless-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let rom = B_SELF.to_le_bytes().to_vec();
        Session::new(Gba::new(rom), dir)
    }

    #[test]
    fn shot_writes_a_png_the_directory_didnt_have() {
        let mut session = session("shot");
        let path = shot(&mut session, "frame").unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "a PNG signature");
        assert!(path.ends_with("frame.png"));
        std::fs::remove_dir_all(&session.dir).ok();
    }

    #[test]
    fn wav_writes_a_riff_header_and_the_samples() {
        let dir = std::env::temp_dir().join(format!("yagbae-headless-wav-out-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("clip.wav");
        wav(&path, 48_000, &[0, 1, -1, 32767, -32768]).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(&bytes[12..16], b"fmt ");
        assert_eq!(u32::from_le_bytes(bytes[16..20].try_into().unwrap()), 16, "fmt chunk size");
        assert_eq!(u16::from_le_bytes(bytes[20..22].try_into().unwrap()), 1, "PCM");
        assert_eq!(u16::from_le_bytes(bytes[22..24].try_into().unwrap()), 2, "stereo");
        assert_eq!(u32::from_le_bytes(bytes[24..28].try_into().unwrap()), 48_000);
        assert_eq!(u32::from_le_bytes(bytes[28..32].try_into().unwrap()), 192_000, "byte rate");
        assert_eq!(&bytes[36..40], b"data");
        assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 10, "5 samples x 2 bytes");
        assert_eq!(bytes.len(), 44 + 10);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn save_writes_the_backup_and_refuses_without_one() {
        let mut session = session("save");
        assert!(save(&session, "backup").is_err(), "no backup: refused");
        // An SRAM ROM: the ID string is in the header image.
        let mut image = B_SELF.to_le_bytes().to_vec();
        image.extend(b"SRAM_V113\0\0\0");
        session.gba = Gba::new(image);
        let path = save(&session, "backup").unwrap();
        assert!(path.ends_with("backup.sav"));
        assert_eq!(std::fs::read(&path).unwrap().len(), 32 * 1024);
        std::fs::remove_dir_all(&session.dir).ok();
    }

    #[test]
    fn a_name_with_a_path_is_refused() {
        let mut session = session("bare");
        assert!(shot(&mut session, "../escape").is_err());
        assert!(save(&session, "sub/dir").is_err());
    }
}
