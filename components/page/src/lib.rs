//! The web page's files, compiled into the binary.

static ASSETS: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/assets.rs"));

/// Tells this build's page from any other: a hash of every file that is served.
pub const VERSION: &str = include!(concat!(env!("OUT_DIR"), "/version.rs"));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Asset {
    pub content_type: &'static str,
    pub body: &'static str,
}

/// The file served at `/<name>`, `vendor/<file>` included; `index.html` is also what `/`
/// serves.
pub fn asset(name: &str) -> Option<Asset> {
    let (_, body) = ASSETS.iter().find(|(asset, _)| *asset == name)?;
    let content_type = match name.rsplit_once('.')?.1 {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        _ => return None,
    };
    Some(Asset { content_type, body })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typescript_is_served_as_javascript() {
        assert_eq!(asset("main.ts"), None);
        assert_eq!(
            asset("main.js").unwrap().content_type,
            "text/javascript; charset=utf-8"
        );
    }

    #[test]
    fn only_the_vendored_scripts_are_served_from_vendor() {
        assert_eq!(
            asset("vendor/marked.esm.js").unwrap().content_type,
            "text/javascript; charset=utf-8"
        );
        assert_eq!(asset("vendor/marked.d.ts"), None);
        assert_eq!(asset("vendor/README.md"), None);
        assert_eq!(asset("vendor/LICENSE"), None);
        let vendored: Vec<_> = ASSETS
            .iter()
            .map(|(name, _)| *name)
            .filter(|name| name.starts_with("vendor/"))
            .collect();
        assert_eq!(vendored, ["vendor/marked.esm.js"]);
    }

    #[test]
    fn the_version_is_a_hash() {
        assert_eq!(VERSION.len(), 16);
        assert!(VERSION.bytes().all(|b| b.is_ascii_hexdigit()));
    }

    #[test]
    fn the_page_knows_its_version() {
        let html = asset("index.html").unwrap().body;
        let meta = format!(r#"<meta name="ludwig-version" content="{VERSION}">"#);
        assert!(html.contains(&meta), "{html}");
    }

    #[test]
    fn every_file_has_a_content_type() {
        for (name, _) in ASSETS {
            assert!(asset(name).is_some(), "{name} has no content type");
        }
    }
}
