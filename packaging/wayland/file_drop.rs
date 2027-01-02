// Additional Wayland file transfer support for Seika's Linux builds.
use ashpd::zbus::{Connection, zvariant::Value};
use http_client::Url;
use smallvec::SmallVec;
use std::{collections::HashMap, path::PathBuf};

const PORTAL: [&str; 2] = [
    "application/vnd.portal.filetransfer",
    "application/vnd.portal.files",
];
const URIS: [&str; 2] = ["text/uri-list", "application/x-kde4-urilist"];

pub(super) fn is_portal(mime: &str) -> bool {
    PORTAL.contains(&mime)
}

pub(super) fn choose_mime(sandboxed: bool, offered: impl Fn(&str) -> bool) -> Option<&'static str> {
    let (first, second) = if sandboxed {
        (PORTAL, URIS)
    } else {
        (URIS, PORTAL)
    };
    first.into_iter().chain(second).find(|mime| offered(mime))
}

pub(super) fn local_paths(text: &str) -> SmallVec<[PathBuf; 2]> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| Url::parse(line).ok())
        .filter(|url| url.scheme() == "file")
        .filter_map(|url| url.to_file_path().ok())
        .collect()
}

pub(super) async fn retrieve(key: &str) -> anyhow::Result<SmallVec<[PathBuf; 2]>> {
    let connection = Connection::session().await?;
    let options = HashMap::<&str, Value<'_>>::new();
    let reply = connection
        .call_method(
            Some("org.freedesktop.portal.Documents"),
            "/org/freedesktop/portal/documents",
            Some("org.freedesktop.portal.FileTransfer"),
            "RetrieveFiles",
            &(key.trim_end_matches(['\0', '\r', '\n']), options),
        )
        .await?;
    let files: Vec<String> = reply.body().deserialize()?;
    Ok(files
        .into_iter()
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefer_file_portal_in_sandbox_and_uri_list_elsewhere() {
        let both = |m: &str| m == PORTAL[0] || m == URIS[0];
        assert_eq!(choose_mime(true, both), Some(PORTAL[0]));
        assert_eq!(choose_mime(false, both), Some(URIS[0]));
        assert_eq!(choose_mime(true, |m| m == URIS[0]), Some(URIS[0]));
        assert_eq!(choose_mime(false, |m| m == PORTAL[1]), Some(PORTAL[1]));
        assert_eq!(choose_mime(false, |m| m == URIS[1]), Some(URIS[1]));
        assert_eq!(choose_mime(false, |m| m == "text/plain"), None);
    }

    #[test]
    fn drop_local_files_only_in_source_order() {
        let uris = "# list\r\nfile:///tmp/first%20one\r\nhttps://example.org/file\nfile://host/share\nfile:///tmp/%D0%AF.txt\n";
        assert_eq!(
            local_paths(uris).as_slice(),
            &[PathBuf::from("/tmp/first one"), PathBuf::from("/tmp/Я.txt")]
        );
    }
}
