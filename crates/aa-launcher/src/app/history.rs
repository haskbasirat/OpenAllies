//! What came with each version, as on the website. The newest entry may be
//! older than this program: a page then shows what it knows.
use std::sync::OnceLock;

#[derive(serde::Deserialize)]
pub(super) struct Version {
    pub build: u32,
    pub date: String,
    pub title: String,
    pub notes: Vec<String>,
}

pub(super) fn all() -> &'static [Version] {
    static ALL: OnceLock<Vec<Version>> = OnceLock::new();
    ALL.get_or_init(|| {
        serde_json::from_str(include_str!("../../assets/history.json")).unwrap_or_default()
    })
}

pub(super) fn version(build: u32) -> Option<&'static Version> {
    all().iter().find(|v| v.build == build)
}

/// 2026-12-25 as "25 December 2026".
pub(super) fn date(iso: &str) -> String {
    iso.get(..10)
        .and_then(|d| d.parse::<jiff::civil::Date>().ok())
        .map_or_else(|| iso.to_owned(), |d| d.strftime("%-d %B %Y").to_string())
}

#[test]
fn versions_are_listed_newest_first_with_their_notes() {
    let all = all();
    assert!(!all.is_empty());
    assert!(all.is_sorted_by(|a, b| a.build > b.build));
    for v in all {
        assert!(!v.title.is_empty() && !v.notes.is_empty(), "{}", v.build);
        assert_ne!(date(&v.date), v.date, "{}", v.build);
    }
    assert_eq!(date("2026-12-05T10:00:00Z"), "5 December 2026");
    assert_eq!(date("soon"), "soon");
}
