//! The commands that touch files (`shot`, `save`, and `replay`'s reads): a bare name inside the
//! session's directory, never a path. The directory is created on first use.

use std::path::{Path, PathBuf};

use gba_core::{Frame, SCREEN_HEIGHT, SCREEN_WIDTH};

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

/// The frame as an 8-bit RGB PNG: BGR555 widened to 8 bits a channel (`c << 3 | c >> 2`, so 0
/// stays 0 and 31 becomes 255), the frontend's own conversion.
fn png(frame: &Frame) -> Result<Vec<u8>, png::EncodingError> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, SCREEN_WIDTH as u32, SCREEN_HEIGHT as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        let pixels: Vec<u8> = frame.pixels().iter().flat_map(|&pixel| rgb(pixel)).collect();
        writer.write_image_data(&pixels)?;
        writer.finish()?;
    }
    Ok(bytes)
}

/// A BGR555 colour (red in bits 0–4, green 5–9, blue 10–14) as 8-bit RGB.
fn rgb(bgr555: u16) -> [u8; 3] {
    let channel = |shift: u32| {
        let c = (bgr555 >> shift & 0x1F) as u8;
        c << 3 | c >> 2
    };
    [channel(0), channel(5), channel(10)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use gba_core::Gba;

    const B_SELF: u32 = 0xEAFF_FFFE; // b .

    fn session(name: &str) -> Session {
        let dir = std::env::temp_dir().join(format!("gba-headless-{name}-{}", std::process::id()));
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
