//! Finding and checking the telemetry passphrase. The value itself is never
//! logged or returned in an error.

use quick_xml::events::Event as Xml;
use quick_xml::{Reader, XmlVersion};
use std::io;
use std::path::{Path, PathBuf};

/// The profile attribute the game saves the passphrase under (Options >
/// Comms). CIG's own Stream Deck plugin reads the same attribute.
const ATTRIBUTE: &str = "GameTelemetryPassphrase";

const MAX_LEN: usize = 128;

/// The game profile for the channel folder (LIVE, PTU, ...) that holds the
/// given `Game.log`.
pub fn profile_attributes_path(game_log: &Path) -> Option<PathBuf> {
    let channel = game_log.parent()?;
    Some(channel.join(r"user\client\0\Profiles\default\attributes.xml"))
}

/// The passphrase saved in a game profile. A missing file or attribute gives
/// `None`: builds before 5.0 have no passphrase and need none.
pub fn read_profile_passphrase(path: &Path) -> io::Result<Option<String>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let bad = |e: &dyn std::fmt::Display| io::Error::new(io::ErrorKind::InvalidData, format!("{}: {e}", path.display()));

    let mut reader = Reader::from_str(&text);
    loop {
        match reader.read_event().map_err(|e| bad(&e))? {
            Xml::Eof => return Ok(None),
            Xml::Empty(tag) | Xml::Start(tag) if tag.name().as_ref() == "Attr" => {
                let name = tag.try_get_attribute("name").map_err(|e| bad(&e))?;
                if name.is_some_and(|a| a.value.as_ref() == ATTRIBUTE) {
                    let Some(value) = tag.try_get_attribute("value").map_err(|e| bad(&e))? else {
                        return Ok(None);
                    };
                    let value = value.normalized_value(XmlVersion::Implicit1_0).map_err(|e| bad(&e))?;
                    return Ok(Some(value.into_owned()));
                }
            }
            _ => {}
        }
    }
}

/// Why a passphrase was not sent. Never holds the passphrase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Invalid {
    TooLong,
    NotPrintableAscii,
    PaddedWithSpaces,
}

impl std::fmt::Display for Invalid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Invalid::TooLong => "longer than 128 characters",
            Invalid::NotPrintableAscii => "holds characters other than printable ASCII",
            Invalid::PaddedWithSpaces => "starts or ends with a space",
        })
    }
}

/// The game's own rule: up to 128 printable ASCII characters, with no space
/// at either end.
pub fn validate(passphrase: &str) -> Result<(), Invalid> {
    if passphrase.len() > MAX_LEN {
        return Err(Invalid::TooLong);
    }
    if !passphrase.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
        return Err(Invalid::NotPrintableAscii);
    }
    if passphrase.trim() != passphrase {
        return Err(Invalid::PaddedWithSpaces);
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn write_profile(name: &str, attrs: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("telemetry-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("attributes.xml");
        let doc = format!("<Attributes Version=\"35\">\n <Attr name=\"AudioMasterVolume\" value=\"1\"/>\n{attrs}</Attributes>\n");
        std::fs::write(&path, doc).unwrap();
        path
    }

    pub(crate) fn passphrase_attr(value: &str) -> String {
        format!(" <Attr name=\"GameTelemetryPassphrase\" value=\"{value}\"/>\n")
    }

    #[test]
    fn profile_path_sits_in_the_channel_folder() {
        let log = Path::new(r"D:\RSI\StarCitizen\LIVE\Game.log");
        assert_eq!(
            profile_attributes_path(log).unwrap(),
            PathBuf::from(r"D:\RSI\StarCitizen\LIVE\user\client\0\Profiles\default\attributes.xml")
        );
        assert_eq!(profile_attributes_path(Path::new("")), None);
    }

    #[test]
    fn reads_the_saved_passphrase() {
        let path = write_profile("read", &passphrase_attr("pilot-vanguard-missile"));
        assert_eq!(read_profile_passphrase(&path).unwrap().as_deref(), Some("pilot-vanguard-missile"));
    }

    #[test]
    fn xml_escapes_are_undone() {
        // `&` and `"` are printable ASCII, so a passphrase may hold them.
        let path = write_profile("escape", &passphrase_attr("a&amp;b&quot;c"));
        assert_eq!(read_profile_passphrase(&path).unwrap().as_deref(), Some("a&b\"c"));
    }

    #[test]
    fn absent_is_none_not_an_error() {
        assert_eq!(read_profile_passphrase(&write_profile("absent", "")).unwrap(), None);
        let missing = std::env::temp_dir().join("telemetry-test-no-such-dir").join("attributes.xml");
        assert_eq!(read_profile_passphrase(&missing).unwrap(), None);
    }

    #[test]
    fn malformed_profile_is_an_error() {
        let dir = std::env::temp_dir().join(format!("telemetry-test-{}-malformed", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("attributes.xml");
        std::fs::write(&path, "<Attributes><Attr name=").unwrap();
        assert!(read_profile_passphrase(&path).is_err());
    }

    #[test]
    fn validation_follows_the_game_rule() {
        for ok in ["a", "pilot-vanguard-missile", &"x".repeat(128), "in side"] {
            assert_eq!(validate(ok), Ok(()), "{ok:?}");
        }
        assert_eq!(validate(&"x".repeat(129)), Err(Invalid::TooLong));
        assert_eq!(validate(" lead"), Err(Invalid::PaddedWithSpaces));
        assert_eq!(validate("trail "), Err(Invalid::PaddedWithSpaces));
        assert_eq!(validate("tab\there"), Err(Invalid::NotPrintableAscii));
        assert_eq!(validate("café"), Err(Invalid::NotPrintableAscii));
    }
}
