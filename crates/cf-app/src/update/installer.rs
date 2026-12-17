//! Resolve the exact Windows installer only after an explicit download click.
use super::{UpdateEvent, Version};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const MAX_SIZE: u64 = 512 * 1024 * 1024;

struct Asset {
    url: String,
    name: String,
    size: u64,
    digest: String,
}

fn installer_name(tag: &str) -> Result<String> {
    let v = Version::parse(tag).ok_or("invalid version")?;
    let version = format!("{}.{}.{}", v.major, v.minor, v.patch);
    if tag != format!("v{version}")
        || !v.is_newer_than(
            &Version::parse(env!("CARGO_PKG_VERSION")).ok_or("invalid build version")?,
        )
    {
        return Err("expected a newer stable release".into());
    }
    Ok(format!("ClipForge-{version}-win64-setup.exe"))
}

fn asset(tag: &str, release: &serde_json::Value) -> Result<Asset> {
    let name = installer_name(tag)?;
    if release["tag_name"] != tag || release["draft"] != false || release["prerelease"] != false {
        return Err("release mismatch".into());
    }
    let url = format!("https://github.com/TonySen1/clipforge/releases/download/{tag}/{name}");
    let item = release["assets"]
        .as_array()
        .ok_or("missing assets")?
        .iter()
        .find(|a| a["name"] == name && a["browser_download_url"] == url && a["state"] == "uploaded")
        .ok_or("Windows installer unavailable")?;
    let size = item["size"]
        .as_u64()
        .filter(|s| (1..=MAX_SIZE).contains(s))
        .ok_or("invalid size")?;
    let digest = item["digest"]
        .as_str()
        .and_then(|s| s.strip_prefix("sha256:"))
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("missing SHA-256")?
        .to_ascii_lowercase();
    Ok(Asset {
        url,
        name,
        size,
        digest,
    })
}

fn copy_verified(
    mut input: impl Read,
    mut output: impl Write,
    asset: &Asset,
    mut progress: impl FnMut(u8),
) -> Result<()> {
    let mut hash = Sha256::new();
    let mut buf = [0; 65536];
    let mut total = 0u64;
    let mut last = 0;
    loop {
        let count = input.read(&mut buf)?;
        if count == 0 {
            break;
        }
        total += count as u64;
        if total > asset.size {
            return Err(
                std::io::Error::new(std::io::ErrorKind::InvalidData, "oversize installer").into(),
            );
        }
        output.write_all(&buf[..count])?;
        hash.update(&buf[..count]);
        let percent = (total * 100 / asset.size) as u8;
        if percent > last && percent < 100 {
            progress(percent);
            last = percent;
        }
    }
    output.flush()?;
    if total != asset.size || format!("{:x}", hash.finalize()) != asset.digest {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "installer size or SHA-256 mismatch",
        )
        .into());
    }
    Ok(())
}

// When an anonymous GitHub API quota is exhausted, use GitHub's own
// expanded asset list. Never take the digest from a neighboring ZIP.
fn page_digest(html: &str, path: &str) -> Result<String> {
    let digest = html
        .split_once(&format!("href=\"{path}\""))
        .and_then(|(_, tail)| tail.split_once("</li>"))
        .and_then(|(row, _)| row.split_once(">sha256:"))
        .and_then(|(_, tail)| tail.split_once('<'))
        .map(|(hash, _)| hash)
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("missing installer digest on release page")?;
    Ok(digest.to_ascii_lowercase())
}

fn download(
    tag: &str,
    dir: &std::path::Path,
    progress: impl FnMut(u8),
) -> Result<std::path::PathBuf> {
    let name = installer_name(tag)?;
    let agent = ureq::config::Config::builder()
        .https_only(true)
        .timeout_global(Some(Duration::from_secs(600)))
        .timeout_connect(Some(Duration::from_secs(15)))
        // A slow but active download must not hit a 45-second whole-body deadline.
        .timeout_per_read(Some(Duration::from_secs(45)))
        .user_agent(concat!("ClipForge/", env!("CARGO_PKG_VERSION")))
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .build(),
        )
        .build()
        .new_agent();
    let api = format!("https://api.github.com/repos/TonySen1/clipforge/releases/tags/{tag}");
    let file = match agent.get(&api).call() {
        Ok(mut response) => {
            let json = response
                .body_mut()
                .with_config()
                .limit(2 * 1024 * 1024)
                .read_to_vec()?;
            asset(tag, &serde_json::from_slice(&json)?)?
        }
        Err(ureq::Error::StatusCode(403 | 429)) => {
            let page =
                format!("https://github.com/TonySen1/clipforge/releases/expanded_assets/{tag}");
            let html = agent
                .get(&page)
                .call()?
                .body_mut()
                .with_config()
                .limit(2 * 1024 * 1024)
                .read_to_string()?;
            let path = format!("/TonySen1/clipforge/releases/download/{tag}/{name}");
            let digest = page_digest(&html, &path)?;
            let url = format!("https://github.com{path}");
            let head = agent.head(&url).call()?;
            let size = head
                .headers()
                .get("content-length")
                .and_then(|h| h.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok())
                .filter(|n| (1..=MAX_SIZE).contains(n))
                .ok_or("missing installer size")?;
            Asset {
                url,
                name,
                size,
                digest,
            }
        }
        Err(error) => return Err(error.into()),
    };
    let mut response = agent.get(&file.url).call()?;
    let partial = dir.join("setup.part");
    let path = dir.join(&file.name);
    copy_verified(
        response.body_mut().as_reader(),
        std::fs::File::create_new(&partial)?,
        &file,
        progress,
    )?;
    std::fs::rename(partial, &path)?;
    Ok(path)
}

fn download_error(err: &(dyn std::error::Error + 'static)) -> &'static str {
    let io = err.downcast_ref::<std::io::Error>();
    let network = err
        .downcast_ref::<ureq::Error>()
        .or_else(|| io?.get_ref()?.downcast_ref::<ureq::Error>());
    if matches!(network, Some(ureq::Error::Timeout(_)))
        || io.is_some_and(|e| e.kind() == std::io::ErrorKind::TimedOut)
    {
        "update.timeout"
    } else if io.is_some_and(|e| e.kind() == std::io::ErrorKind::InvalidData) {
        "update.verify_failed"
    } else {
        "update.download_failed"
    }
}

pub fn start(ctx: egui::Context, tag: String) -> Receiver<UpdateEvent> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let send = |event| {
            let _ = tx.send(event);
            ctx.request_repaint();
        };
        let mut stage = "update.storage_failed";
        let mut run = || -> Result<()> {
            let dir = tempfile::Builder::new()
                .prefix("ClipForge-update-")
                .tempdir()?;
            stage = "update.download_failed";
            let path = download(&tag, dir.path(), |percent| {
                send(UpdateEvent::Progress(percent))
            })?;
            // No silent-install switches. Keep the private directory alive until NSIS exits.
            stage = "update.launch_failed";
            let mut child = std::process::Command::new(path)
                .current_dir(dir.path())
                .spawn()?;
            send(UpdateEvent::InstallerOpen);
            child.wait()?;
            Ok(())
        };
        match run() {
            Ok(()) => send(UpdateEvent::InstallerClosed(tag)),
            Err(err) => {
                let key = if stage == "update.download_failed" {
                    download_error(err.as_ref())
                } else {
                    stage
                };
                send(UpdateEvent::DownloadFailed(tag, key, err.to_string()));
            }
        }
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_accept_the_expected_installer_and_its_own_digest() {
        let hash = "1a".repeat(32);
        let name = "ClipForge-9.0.0-win64-setup.exe";
        let path = format!("/TonySen1/clipforge/releases/download/v9.0.0/{name}");
        let mut release = serde_json::json!({
            "tag_name":"v9.0.0","draft":false,"prerelease":false,
            "assets":[{"name":name,"browser_download_url":format!("https://github.com{path}"),
                "size":42,"digest":format!("sha256:{hash}"),"state":"uploaded"}]
        });
        assert_eq!(asset("v9.0.0", &release).unwrap().digest, hash);
        release["assets"][0]["browser_download_url"] = "https://example.org/setup.exe".into();
        assert!(asset("v9.0.0", &release).is_err());
        let link = format!("<li><a href=\"{path}\"></a>");
        let digest = format!("<span>sha256:{hash}</span></li>");
        assert_eq!(
            page_digest(&format!("{link}{digest}"), &path).unwrap(),
            hash
        );
        assert!(page_digest(&format!("{link}</li><li>{digest}"), &path).is_err());
    }

    #[test]
    fn timeout_wrapped_by_body_reader_is_reported() {
        let err = std::io::Error::other(ureq::Error::Timeout(ureq::Timeout::RecvBody));
        assert_eq!(download_error(&err), "update.timeout");
    }

    #[test]
    fn reject_invalid_installers() {
        let asset = Asset {
            name: String::new(),
            url: String::new(),
            size: 3,
            digest: format!("{:x}", Sha256::digest(b"abc")),
        };
        for bad in [b"ab".as_slice(), b"abd", b"abcd"] {
            assert!(copy_verified(bad, Vec::new(), &asset, |_| {}).is_err());
        }
        assert!(copy_verified(&b"abc"[..], Vec::new(), &asset, |_| {}).is_ok());
        assert!(installer_name("v9.0.0/other").is_err());
        assert!(installer_name("v0.0.1").is_err());
    }

    #[test]
    #[ignore = "downloads a real GitHub installer, never executes it"]
    fn live_download() {
        let tag = super::super::latest_tag().unwrap().unwrap();
        if installer_name(&tag).is_err() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = download(&tag, dir.path(), |_| {}).unwrap();
        println!("Verified {tag}: {} bytes", path.metadata().unwrap().len());
    }
}
