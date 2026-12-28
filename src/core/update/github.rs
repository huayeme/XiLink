use super::{Release, Result, MAX_PACKAGE, VERSION};
use semver::Version;
use serde::Deserialize;
use std::{io::Read, time::Duration};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use xilink_i18n::tr;

const LATEST: &str = "https://api.github.com/repos/huayeme/XiLink/releases/latest";
const DOWNLOAD: &str = "https://github.com/huayeme/XiLink/releases/download";
const MAX_RESPONSE: u64 = 1024 * 1024;
const INVALID: &str = tr!(update.release_error);

#[derive(Deserialize)]
struct Metadata {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    body: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    state: String,
    digest: Option<String>,
    size: u64,
}

fn get(url: &str, download: bool) -> Result<impl Read> {
    let error = if download {
        tr!(update.download_error)
    } else {
        tr!(update.network)
    };
    let agent = ureq::config::Config::builder()
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .https_only(true)
        .user_agent(concat!("XiLink/", env!("CARGO_PKG_VERSION")))
        .timeout_connect(Some(Duration::from_secs(setting!(update.connect_seconds))))
        .timeout_global(Some(Duration::from_secs(if download {
            setting!(update.download_seconds)
        } else {
            setting!(update.check_seconds)
        })))
        .max_redirects(if download { 5 } else { 0 })
        .build()
        .new_agent();
    let response = agent
        .get(url)
        .header(
            "Accept",
            if download {
                "application/octet-stream"
            } else {
                "application/vnd.github+json"
            },
        )
        .call()
        .map_err(|_| error)?;
    if response.status() != 200 {
        return Err(error.into());
    }
    Ok(response.into_body().into_reader())
}

pub(super) fn latest() -> Result<Option<Release>> {
    let mut bytes = Vec::new();
    get(LATEST, false)?
        .take(MAX_RESPONSE + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| tr!(update.network))?;
    if bytes.len() as u64 > MAX_RESPONSE {
        return Err(INVALID.into());
    }
    parse(&bytes, VERSION)
}

pub(super) fn package(release: &Release) -> Result<impl Read> {
    // Derive the URL only from the configured repository and validated version.
    let url = format!("{DOWNLOAD}/{}/{}", release.tag, filename(release.version()));
    get(&url, true)
}

fn filename(version: &str) -> String {
    format!("XiLink-V{version}-Windows-x86_64.zip")
}

pub(super) fn newer(tag: &str, current: &str) -> Result<bool> {
    let value = tag.strip_prefix(['v', 'V']).ok_or(INVALID)?;
    let v = Version::parse(value).map_err(|_| INVALID)?;
    if !v.pre.is_empty() || !v.build.is_empty() {
        return Err(INVALID.into());
    }
    Ok(v > Version::parse(current).map_err(|_| INVALID)?)
}

pub(super) fn parse(bytes: &[u8], current: &str) -> Result<Option<Release>> {
    let meta: Metadata = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    if meta.draft || meta.prerelease {
        return Err(INVALID.into());
    }
    if !newer(&meta.tag_name, current)? {
        return Ok(None);
    }
    let expected = filename(&meta.tag_name[1..]);
    let mut matches = meta.assets.into_iter().filter(|a| a.name == expected);
    let asset = matches.next().ok_or(INVALID)?;
    if matches.next().is_some()
        || asset.state != "uploaded"
        || !(1..=MAX_PACKAGE).contains(&asset.size)
    {
        return Err(INVALID.into());
    }
    let sha = asset
        .digest
        .as_deref()
        .and_then(|s| s.strip_prefix("sha256:"))
        .filter(|d| d.len() == 64 && d.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or(INVALID)?
        .to_ascii_lowercase();
    let body = meta.body.unwrap_or_default();
    if body.len() > 64 * 1024 {
        return Err(INVALID.into());
    }
    let mut notes = Vec::new();
    for line in body.lines().map(str::trim).filter(|s| !s.is_empty()) {
        let text = line
            .strip_prefix("- ")
            .or_else(|| line.strip_prefix("* "))
            .unwrap_or(line);
        if notes.len() == 256 {
            return Err(INVALID.into());
        }
        notes.push(text.to_owned());
    }
    if notes.is_empty() {
        notes.push(tr!(update.empty).to_owned())
    }
    Ok(Some(Release {
        tag: meta.tag_name,
        notes,
        sha,
        size: asset.size,
    }))
}
