//! A standard public GitHub release can announce a new version even before
//! the signed channel is published. This type deliberately holds no URL,
//! archive, or installable update. Only aa-updater authorizes downloads.
use super::{CURRENT_BUILD, FeedConfig, UpdateOutcome};
use serde::Deserialize;

const LATEST: &str = "https://api.github.com/repos/haskbasirat/OpenAllies/releases/latest";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Announcement(pub u32);

fn parse(bytes: &[u8]) -> Option<Announcement> {
    let release: Release = serde_json::from_slice(bytes).ok()?;
    if release.draft || release.prerelease {
        return None;
    }
    let number = release.tag_name.strip_prefix("development-")?;
    let build = number.parse::<u32>().ok()?;
    if number != build.to_string() || build == 0 {
        return None;
    }
    Some(Announcement(build))
}

pub(super) fn discover(config: &FeedConfig, signed: &UpdateOutcome) -> Option<Announcement> {
    if config.is_test_mode()
        || config.feed_url != aa_updater::PRODUCTION_FEED
        || !matches!(signed, UpdateOutcome::NoUpdate | UpdateOutcome::Failed(_))
    {
        return None;
    }
    let bytes = aa_updater::fetch_bytes(LATEST, aa_updater::MAX_FEED_BYTES, 8, false).ok()?;
    parse(&bytes).filter(|release| release.0 > CURRENT_BUILD)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_standard_published_tags_are_announcements() {
        let view = |name: &str, draft: bool, pre: bool| {
            parse(&serde_json::to_vec(&serde_json::json!({
            "tag_name":name,"draft":draft,"prerelease":pre,"assets":[{"browser_download_url":"ignored"}]
        })).unwrap())
        };
        assert_eq!(view("development-44", false, false), Some(Announcement(44)));
        for name in [
            "development-0",
            "v7",
            "development-+99",
            "development-044",
            "development-44-beta",
            "dev-44",
        ] {
            assert_eq!(view(name, false, false), None);
        }
        assert_eq!(view("development-44", false, true), None);
        assert_eq!(view("development-44", true, false), None);
    }
}
