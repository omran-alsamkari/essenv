//! Text files of Windows that others write too (hosts, `.wslconfig`): an editor may have saved them as
//! UTF-16 or in the PC's own code page. They are read whatever they are and written back the same
//! way, so nothing in them is lost.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Encoding {
    /// `bom`: with a byte order mark.
    Utf8 { bom: bool },
    Utf16 { big: bool },
    /// Not Unicode: every byte is kept as the character of its number, so writing gives it back.
    Bytes,
}

fn decode(bytes: &[u8]) -> (String, Encoding) {
    let wide = |unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes[2..].chunks_exact(2).map(|c| unit([c[0], c[1]])).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xff, 0xfe, ..] => (wide(u16::from_le_bytes), Encoding::Utf16 { big: false }),
        [0xfe, 0xff, ..] => (wide(u16::from_be_bytes), Encoding::Utf16 { big: true }),
        _ => {
            let bom = bytes.starts_with(&[0xef, 0xbb, 0xbf]);
            match std::str::from_utf8(&bytes[if bom { 3 } else { 0 }..]) {
                Ok(text) => (text.to_string(), Encoding::Utf8 { bom }),
                Err(_) => (bytes.iter().map(|b| *b as char).collect(), Encoding::Bytes),
            }
        }
    }
}

fn encode(text: &str, encoding: Encoding) -> Vec<u8> {
    match encoding {
        Encoding::Utf8 { bom: false } => text.as_bytes().to_vec(),
        Encoding::Utf8 { bom: true } => [&[0xef, 0xbb, 0xbf], text.as_bytes()].concat(),
        Encoding::Utf16 { big } => {
            let bytes = |u: u16| if big { u.to_be_bytes() } else { u.to_le_bytes() };
            std::iter::once(0xfeff).chain(text.encode_utf16()).flat_map(bytes).collect()
        }
        // A new character the old encoding cannot hold makes the whole file UTF-8.
        Encoding::Bytes => text.chars().map(|c| u8::try_from(c as u32).ok()).collect::<Option<Vec<u8>>>().unwrap_or_else(|| text.as_bytes().to_vec()),
    }
}

/// The text of `path`, whatever it is saved as (empty when there is no such file).
pub fn read(path: &Path) -> std::io::Result<String> {
    match fs::read(path) {
        Ok(bytes) => Ok(decode(&bytes).0),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e),
    }
}

/// Write `text` to `path` the way the file is saved now (a new file: UTF-8).
pub fn write(path: &Path, text: &str) -> std::io::Result<()> {
    let encoding = match fs::read(path) {
        Ok(bytes) => decode(&bytes).1,
        Err(e) if e.kind() == ErrorKind::NotFound => Encoding::Utf8 { bom: false },
        Err(e) => return Err(e),
    };
    fs::write(path, encode(text, encoding))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_keeps_its_encoding() {
        let path = std::env::temp_dir().join(format!("essenv-textfile-{}.txt", std::process::id()));
        let _ = fs::remove_file(&path);
        assert_eq!(read(&path).unwrap(), "");
        write(&path, "a=1\r\n").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"a=1\r\n");

        let utf16 = |s: &str| -> Vec<u8> { [0xff, 0xfe].into_iter().chain(s.encode_utf16().flat_map(u16::to_le_bytes)).collect() };
        for (before, after) in [
            // "# Büro" in Windows-1252: not UTF-8.
            (b"# B\xfcro\r\n".to_vec(), b"# B\xfcro\r\nnew=1\r\n".to_vec()),
            ("# Büro\r\n".as_bytes().to_vec(), "# Büro\r\nnew=1\r\n".as_bytes().to_vec()),
            (b"\xef\xbb\xbfa=1\r\n".to_vec(), b"\xef\xbb\xbfa=1\r\nnew=1\r\n".to_vec()),
            (utf16("# Büro €\r\n"), utf16("# Büro €\r\nnew=1\r\n")),
            (vec![0xfe, 0xff, 0, b'a'], vec![0xfe, 0xff, 0, b'a', 0, b'n', 0, b'e', 0, b'w', 0, b'=', 0, b'1', 0, b'\r', 0, b'\n']),
        ] {
            fs::write(&path, &before).unwrap();
            let text = read(&path).unwrap();
            assert!(!text.starts_with('\u{feff}'));
            write(&path, &format!("{text}new=1\r\n")).unwrap();
            assert_eq!(fs::read(&path).unwrap(), after);
        }

        // Something the PC's code page cannot hold: UTF-8 from then on, nothing dropped.
        fs::write(&path, b"# B\xfcro").unwrap();
        write(&path, "# Büro كلمة").unwrap();
        assert_eq!(fs::read(&path).unwrap(), "# Büro كلمة".as_bytes());
        let _ = fs::remove_file(&path);
    }
}
