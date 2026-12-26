//! The wallpaper the Mac shows.

use std::path::{Path, PathBuf};

/// The current wallpaper image, if it is a file we can read.
pub fn wallpaper(home: &Path) -> Option<PathBuf> {
    from_index(&std::fs::read(index_path(home)).ok()?, home)
}

/// Where the Mac keeps its wallpaper index, under the user's home.
fn index_path(home: &Path) -> PathBuf {
    home.join("Library/Application Support/com.apple.wallpaper/Store/Index.plist")
}

/// The image file behind the Mac's wallpaper choice in `Index.plist` (`AllSpacesAndDisplays`, else
/// `SystemDefault`): an aerial's thumbnail, or the picked image file. Anything else is `None`.
fn from_index(index: &[u8], home: &Path) -> Option<PathBuf> {
    let root = plist::Value::from_reader(std::io::Cursor::new(index)).ok()?;
    let root = root.as_dictionary()?;
    let choice = ["AllSpacesAndDisplays", "SystemDefault"]
        .iter()
        .find_map(|slot| {
            root.get(slot)?
                .as_dictionary()?
                .get("Linked")?
                .as_dictionary()?
                .get("Content")?
                .as_dictionary()?
                .get("Choices")?
                .as_array()?
                .first()?
                .as_dictionary()
        })?;
    let provider = choice.get("Provider")?.as_string()?;
    let config = choice.get("Configuration")?.as_data()?;
    let config = plist::Value::from_reader(std::io::Cursor::new(config)).ok()?;
    let config = config.as_dictionary()?;
    if provider == "com.apple.wallpaper.choice.aerials" {
        let id = config.get("assetID")?.as_string()?;
        let safe = !id.is_empty()
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        return safe.then(|| {
            home.join("Library/Application Support/com.apple.wallpaper/aerials/thumbnails")
                .join(format!("{id}.png"))
        });
    }
    // an image the user picked: its file URL, either plain or as {relative: "file:///..."}
    let url = config.get("url")?;
    let url = url
        .as_string()
        .or_else(|| url.as_dictionary()?.get("relative")?.as_string())?;
    let path = url.strip_prefix("file://")?;
    let path = percent_encoding::percent_decode_str(path)
        .decode_utf8()
        .ok()?;
    path.starts_with('/').then(|| PathBuf::from(path.as_ref()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binary(v: &plist::Value) -> Vec<u8> {
        let mut out = Vec::new();
        v.to_writer_binary(&mut out).unwrap();
        out
    }
    fn dict(pairs: Vec<(&str, plist::Value)>) -> plist::Value {
        plist::Value::Dictionary(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }
    fn index(slot: &str, provider: &str, config: plist::Value) -> Vec<u8> {
        let choice = dict(vec![
            ("Provider", provider.into()),
            ("Configuration", plist::Value::Data(binary(&config))),
            ("Files", plist::Value::Array(vec![])),
        ]);
        let content = dict(vec![("Choices", plist::Value::Array(vec![choice]))]);
        binary(&dict(vec![(
            slot,
            dict(vec![("Linked", dict(vec![("Content", content)]))]),
        )]))
    }

    #[test]
    fn aerial_points_at_its_thumbnail() {
        let home = Path::new("/Users/u");
        let idx = index(
            "AllSpacesAndDisplays",
            "com.apple.wallpaper.choice.aerials",
            dict(vec![("assetID", "ABC-123".into())]),
        );
        assert_eq!(
            from_index(&idx, home),
            Some(PathBuf::from(
                "/Users/u/Library/Application Support/com.apple.wallpaper/aerials/thumbnails/ABC-123.png"
            ))
        );
    }

    #[test]
    fn system_default_is_the_fallback() {
        let idx = index(
            "SystemDefault",
            "com.apple.wallpaper.choice.aerials",
            dict(vec![("assetID", "X".into())]),
        );
        assert!(from_index(&idx, Path::new("/h"))
            .unwrap()
            .ends_with("aerials/thumbnails/X.png"));
    }

    #[test]
    fn image_choice_uses_its_file_url() {
        let nested = index(
            "AllSpacesAndDisplays",
            "com.apple.wallpaper.choice.image",
            dict(vec![(
                "url",
                dict(vec![(
                    "relative",
                    "file:///Users/u/Pictures/My%20Beach.jpg".into(),
                )]),
            )]),
        );
        assert_eq!(
            from_index(&nested, Path::new("/h")),
            Some(PathBuf::from("/Users/u/Pictures/My Beach.jpg"))
        );
        let flat = index(
            "AllSpacesAndDisplays",
            "com.apple.wallpaper.choice.image",
            dict(vec![("url", "file:///tmp/a.png".into())]),
        );
        assert_eq!(
            from_index(&flat, Path::new("/h")),
            Some(PathBuf::from("/tmp/a.png"))
        );
    }

    #[test]
    fn other_providers_and_junk_are_none() {
        let solid = index(
            "AllSpacesAndDisplays",
            "com.apple.wallpaper.choice.solidcolor",
            dict(vec![("color", "x".into())]),
        );
        assert_eq!(from_index(&solid, Path::new("/h")), None);
        assert_eq!(from_index(b"junk", Path::new("/h")), None);
        // an aerial id that tries to leave the thumbnails folder
        let sneaky = index(
            "AllSpacesAndDisplays",
            "com.apple.wallpaper.choice.aerials",
            dict(vec![("assetID", "../../x".into())]),
        );
        assert_eq!(from_index(&sneaky, Path::new("/h")), None);
        // a remote URL is not a file
        let web = index(
            "AllSpacesAndDisplays",
            "com.apple.wallpaper.choice.image",
            dict(vec![("url", "https://example.com/a.png".into())]),
        );
        assert_eq!(from_index(&web, Path::new("/h")), None);
    }
}
