//! Which release of the app is newer than this one, read from what GitHub says.

use crate::error::CoreError;
use rustycrew_i18n::t;
use semver::Version;
use serde::Deserialize;

/// How the file of the app ends, among those of a release.
const FILE: &str = "-android.apk";
const HASH: &str = "sha256:";

/// A newer app, and what its file has to be.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Update {
    pub version: String,
    pub url: String,
    pub bytes: u64,
    /// SHA-256, in lower case hexadecimal.
    pub hash: String,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    /// GitHub computes it when the file is added to the release.
    digest: Option<String>,
}

/// Reads the answer of `/repos/…/releases/latest`. `None` when it has no app newer than
/// `current`.
#[uniffi::export]
pub fn newer_release(answer: String, current: String) -> Result<Option<Update>, CoreError> {
    let bad = |reason: String| CoreError::BadRelease(reason);
    let release: Release = serde_json::from_str(&answer).map_err(|error| bad(error.to_string()))?;
    let tag = release.tag_name.as_str();
    let version = |text: &str| {
        Version::parse(text).map_err(|error| {
            bad(t!(
                format!("\"{text}\" is no version ({error})"),
                format!("« {text} » n’est pas une version ({error})")
            ))
        })
    };
    let found = version(tag.strip_prefix('v').unwrap_or(tag))?;
    if found.cmp_precedence(&version(&current)?).is_le() {
        return Ok(None);
    }
    let Some(asset) = release.assets.into_iter().find(|a| a.name.ends_with(FILE)) else {
        return Ok(None);
    };
    let digest = asset.digest.unwrap_or_default().to_lowercase();
    let hash = digest
        .strip_prefix(HASH)
        .filter(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| {
            let name = &asset.name;
            bad(t!(
                format!("{name} has no SHA-256"),
                format!("{name} n’a pas d’empreinte SHA-256")
            ))
        })?;
    Ok(Some(Update {
        version: found.to_string(),
        url: asset.browser_download_url,
        bytes: asset.size,
        hash: hash.to_owned(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(tag: &str, name: &str, digest: &str) -> String {
        format!(
            r#"{{"tag_name":"{tag}","draft":false,"assets":[
            {{"name":"SHA256SUMS","browser_download_url":"https://x/s","size":1,"digest":null}},
            {{"name":"{name}","browser_download_url":"https://x/a","size":7,"digest":{digest}}}]}}"#
        )
    }

    fn found(tag: &str, current: &str) -> Option<String> {
        let digest = format!("\"sha256:{}\"", "Ab".repeat(32));
        let answer = answer(tag, "rustycrew-v1-android.apk", &digest);
        newer_release(answer, current.into())
            .unwrap()
            .map(|update| update.version)
    }

    #[test]
    fn only_a_newer_version_counts() {
        assert_eq!(found("v0.2.0", "0.1.0").as_deref(), Some("0.2.0"));
        assert_eq!(found("0.10.0", "0.9.9").as_deref(), Some("0.10.0"));
        assert_eq!(found("v0.2.0", "0.2.0-rc.1").as_deref(), Some("0.2.0"));
        for current in ["0.2.0", "0.2.0+build", "0.2.1", "1.0.0"] {
            assert_eq!(found("v0.2.0", current), None, "{current}");
        }
    }

    #[test]
    fn a_release_without_the_app_is_not_an_update() {
        let programs = answer("v9.0.0", "rustycrew-v9-x86_64.tar.gz", "null");
        assert_eq!(newer_release(programs, "0.1.0".into()), Ok(None));
        let empty = r#"{"tag_name":"v9.0.0"}"#.to_owned();
        assert_eq!(newer_release(empty, "0.1.0".into()), Ok(None));
    }

    #[test]
    fn a_file_without_a_whole_hash_is_refused() {
        let short = format!("\"sha256:{}\"", "a".repeat(63));
        let long = format!("\"sha256:{}\"", "a".repeat(65));
        let other = format!("\"sha512:{}\"", "a".repeat(64));
        let strange = format!("\"sha256:{}\"", "é".repeat(32));
        for digest in ["null", "\"\"", &short, &long, &other, &strange] {
            let answer = answer("v9.0.0", "a-android.apk", digest);
            let refused = newer_release(answer, "0.1.0".into());
            assert!(matches!(refused, Err(CoreError::BadRelease(_))), "{digest}");
        }
    }

    #[test]
    fn another_answer_is_refused() {
        for answer in ["", "{}", "[]", r#"{"tag_name":"nightly"}"#] {
            let refused = newer_release(answer.into(), "0.1.0".into());
            assert!(matches!(refused, Err(CoreError::BadRelease(_))), "{answer}");
        }
    }
}
