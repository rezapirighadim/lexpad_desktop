//! A film's name as the Player shows it, for the "minutes left" notification:
//! the Rust copy of `src/lib/videoTitle.ts` (`parseTitle` + `episodeShort`),
//! which is itself lexpad_front's `features/player/model/title.ts`. The core
//! writes the notification while no page may be open, so it needs its own
//! copy. Keep the three identical: `fixtures/video-titles.json` holds the
//! cases both this file's tests and `src/lib/videoTitle.shared.test.ts` read.

use std::sync::OnceLock;

use regex::Regex;

/// What a video is called, read from its file name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VideoTitle {
    pub title: String,
    pub season: Option<u32>,
    pub episode: Option<u32>,
}

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("valid pattern"))
}

/// Tags release files carry that are not part of a title (videoTitle.ts `NOISE`).
fn noise() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(
        &R,
        r"(?i)^(?:\d{3,4}p|[0-9]{3,4}x[0-9]{3,4}|x26[45]|h\.?26[45]|hevc|avc|av1|vp9|xvid|divx|aac(?:2\.0)?|ac3|eac3|dts(?:-hd)?|truehd|atmos|ddp?5\.1|5\.1|7\.1|2\.0|10bit|8bit|hdr|hdr10|dv|sdr|bluray|blu-ray|bdrip|brrip|web-?dl|webrip|web|hdtv|dvdrip|dvd|remux|proper|repack|extended|unrated|imax|internal|multi|subbed|dubbed|nf|amzn|dsnp|hmax|atvp)$",
    )
}

fn words(text: &str) -> Vec<String> {
    static SEP: OnceLock<Regex> = OnceLock::new();
    re(&SEP, r"[._]+")
        .replace_all(text, " ")
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}

/// Drops release tags, bracketed groups and a trailing year from a run of words.
fn clean(parts: &[String]) -> String {
    static YEAR: OnceLock<Regex> = OnceLock::new();
    static DASH: OnceLock<Regex> = OnceLock::new();
    let kept: Vec<&str> = parts
        .iter()
        .take_while(|w| !noise().is_match(w))
        .map(String::as_str)
        .collect();
    let joined = kept.join(" ");
    let out = re(&YEAR, r"\s*[(\[]?(?:19|20)\d{2}[)\]]?$").replace(&joined, "");
    re(&DASH, r"\s*-\s*$").replace(&out, "").trim().to_owned()
}

pub fn parse_title(file_name: &str) -> VideoTitle {
    static EXT: OnceLock<Regex> = OnceLock::new();
    static GROUPS: OnceLock<Regex> = OnceLock::new();
    static SERIES: OnceLock<Vec<Regex>> = OnceLock::new();
    static EP: OnceLock<Regex> = OnceLock::new();
    let base = re(&EXT, r"(?i)\.[a-z0-9]{2,4}$").replace(file_name, "");
    let base = re(&GROUPS, r"\[[^\]]*\]|\{[^}]*\}").replace_all(&base, " ");
    let base = base.trim();
    let series = SERIES.get_or_init(|| {
        [
            r"(?i)^(.*?)[\s._-]+s(\d{1,2})[\s._-]*e(\d{1,3})(?:[\s._-]*e\d{1,3})?(.*)$",
            r"(?i)^(.*?)[\s._-]+(\d{1,2})x(\d{1,3})(.*)$",
            r"(?i)^(.*?)[\s._-]+season[\s._-]*(\d{1,2})[\s._-]+episode[\s._-]*(\d{1,3})(.*)$",
        ]
        .iter()
        .map(|p| Regex::new(p).expect("valid pattern"))
        .collect()
    });
    for p in series {
        if let Some(m) = p.captures(base) {
            let title = clean(&words(m.get(1).map_or("", |g| g.as_str())));
            return VideoTitle {
                title: if title.is_empty() {
                    clean(&words(base))
                } else {
                    title
                },
                season: m.get(2).and_then(|g| g.as_str().parse().ok()),
                episode: m.get(3).and_then(|g| g.as_str().parse().ok()),
            };
        }
    }
    let ep = re(
        &EP,
        r"(?i)^(.*?)[\s._-]+(?:episode|ep)[\s._-]*(\d{1,3})(.*)$",
    );
    if let Some(m) = ep.captures(base) {
        return VideoTitle {
            title: clean(&words(m.get(1).map_or("", |g| g.as_str()))),
            season: None,
            episode: m.get(2).and_then(|g| g.as_str().parse().ok()),
        };
    }
    let title = clean(&words(base));
    VideoTitle {
        title: if title.is_empty() {
            file_name.to_owned()
        } else {
            title
        },
        season: None,
        episode: None,
    }
}

/// "Dark S1 E4" for an episode, "Tears of Steel" for a film (videoTitle.ts
/// `episodeShort` after the title).
pub fn short_name(file_name: &str) -> String {
    let t = parse_title(file_name);
    match (t.season, t.episode) {
        (Some(s), Some(e)) => format!("{} S{s} E{e}", t.title),
        (None, Some(e)) => format!("{} E{e}", t.title),
        _ => t.title,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shared_case_reads_as_the_player_names_it() {
        let cases: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("../../fixtures/video-titles.json")).unwrap();
        assert!(cases.len() >= 10);
        for c in cases {
            let file = c["file"].as_str().unwrap();
            assert_eq!(short_name(file), c["name"].as_str().unwrap(), "{file}");
        }
    }

    #[test]
    fn series_parts_are_numbers() {
        let t = parse_title("The.Terrace.S01E03.Ephemeral.1080p.WEB-DL.x264.mkv");
        assert_eq!(
            t,
            VideoTitle {
                title: "The Terrace".into(),
                season: Some(1),
                episode: Some(3)
            }
        );
    }
}
