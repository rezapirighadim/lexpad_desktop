//! Words from a photo in the Reader, read on this Mac by Apple's own text
//! reader (Vision's `VNRecognizeTextRequest`), the same reader the iPhone app
//! uses (lexpad_ios `App/Plugins/LexpadText/Kit/TextReader.swift`). The page
//! reaches it as its "system" reader (lexpad_front
//! `lib/textRecognition/desktop.ts`), and every answer has the iPhone
//! plugin's shape, so the page reads both the same way:
//!
//! | Command | Takes | Answers |
//! | --- | --- | --- |
//! | `text_languages` | | `{ languages: [Lexpad's codes], pageEdges }` |
//! | `text_read` | the picture's bytes; header `lexpad-languages: en,de` | `{ width, height, lines: [{ text, quad, confidence, words: [{ text, quad }] }] }` |
//! | `text_find_page` | the picture's bytes | `{ width, height, quad? }` |
//!
//! A `quad` is eight numbers: x and y of the top left, top right, bottom
//! right and bottom left corners, in pixels of the upright picture (its EXIF
//! turn applied, no larger than `MAX_SIDE`) from its top left corner. A
//! refusal is `{ code, message }`, `code` one of the page's
//! `TextRecognitionFailure` words.
//!
//! Nothing leaves the Mac: no network, no file. The picture's bytes come in
//! the call and are dropped after it. Needs no entitlement, so the Mac App
//! Store's sandboxed copy reads exactly as the dmg does. Windows has no reader
//! here: the core does not say `textReader` in the page's configuration
//! (`main_window::config_script`), so the page shows no photos there, and
//! each command refuses `failed`.
//!
//! Vision does not read every language Lexpad has (Persian, for one). Those
//! are simply not listed, and the page says it cannot read that language, as
//! it does on the iPhone.

// The corner and language helpers serve only the Mac's reader (and the
// tests); off the Mac the commands answer that there is none.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use serde::Serialize;
use serde_json::{json, Value};

/// Longest side a picture is read at, as on the iPhone: a camera photo is 12
/// to 48 megapixels and the reader gains nothing past this.
pub const MAX_SIDE: usize = 4096;
/// The largest picture file taken. The page sends its own kept copy (a JPEG
/// no larger than its kept edge, a few megabytes); anything far bigger is not
/// a picture the Reader made.
pub const MAX_BYTES: usize = 64 * 1024 * 1024;
/// The header that names the languages to read in, Lexpad's codes, first first.
pub const LANGUAGES_HEADER: &str = "lexpad-languages";
/// At most this many asked languages are passed on (the page asks the
/// notebook's language and a few others).
const MAX_LANGUAGES: usize = 8;

/// Whether this build has a reader the page can use (the configuration's `textReader`).
pub const AVAILABLE: bool = cfg!(target_os = "macos");

/// Corners as the page reads them (`geometry.ts` `quadOf`).
pub type Quad = [f64; 8];

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Word {
    pub text: String,
    pub quad: Quad,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Line {
    pub text: String,
    pub quad: Quad,
    pub confidence: f64,
    pub words: Vec<Word>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Page {
    pub width: usize,
    pub height: usize,
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Languages {
    pub languages: Vec<String>,
    #[serde(rename = "pageEdges")]
    pub page_edges: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FoundPage {
    pub width: usize,
    pub height: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quad: Option<Quad>,
}

/// Why a read did not happen, as the page's `TextRecognitionFailure`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadError {
    /// None of the asked languages is one the reader knows.
    UnsupportedLanguage,
    /// The bytes are not a picture that opens.
    Unreadable,
    /// The reader failed, or there is none on this system.
    Failed(String),
}

impl ReadError {
    pub fn code(&self) -> &'static str {
        match self {
            ReadError::UnsupportedLanguage => "unsupported_language",
            ReadError::Unreadable => "unreadable",
            ReadError::Failed(_) => "failed",
        }
    }

    /// The refusal the page reads (`native.ts` `failure`: `{ code }`).
    pub fn to_value(&self) -> Value {
        let message = match self {
            ReadError::Failed(m) => m.as_str(),
            _ => self.code(),
        };
        json!({ "code": self.code(), "message": message })
    }
}

/* ------------------------------------------------------------ languages */

/// The language part of a tag, lower case: `zh-Hans` → `zh`, `pt_BR` → `pt`.
pub fn base(tag: &str) -> String {
    tag.split(['-', '_'])
        .next()
        .unwrap_or(tag)
        .to_ascii_lowercase()
}

/// The reader's tags for one asked language, in the reader's own order.
/// Norwegian is asked as `no` and listed as `nb` or `nn`; Chinese is one
/// language here and several tags there (Mandarin before Cantonese,
/// simplified before traditional). The iPhone's `TextLanguages.tags`.
pub fn tags_for(language: &str, supported: &[String]) -> Vec<String> {
    let wanted = base(language);
    let same: &[&str] = match wanted.as_str() {
        "no" => &["no", "nb", "nn"],
        "zh" => &["zh", "yue"],
        _ => &[],
    };
    let fits = |tag: &String| {
        let b = base(tag);
        if same.is_empty() {
            b == wanted
        } else {
            same.contains(&b.as_str())
        }
    };
    let mut found: Vec<(usize, String)> = supported
        .iter()
        .filter(|t| fits(t))
        .cloned()
        .enumerate()
        .collect();
    if wanted == "zh" {
        let rank = |tag: &str| {
            (if base(tag) == "zh" { 0 } else { 2 }) + usize::from(!tag.contains("Hans"))
        };
        found.sort_by_key(|(i, t)| (rank(t), *i));
    }
    found.into_iter().map(|(_, t)| t).collect()
}

/// The reader's tags for all asked languages, first asked first, each once.
pub fn tags_for_all(languages: &[String], supported: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for language in languages {
        for tag in tags_for(language, supported) {
            if !out.contains(&tag) {
                out.push(tag);
            }
        }
    }
    out
}

/// The codes the reader's list covers, as the page asks for them: one per
/// language part, in the reader's order (`nb`/`nn` → `no`, `yue` → `zh`).
pub fn bases(supported: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tag in supported {
        let b = base(tag);
        let code = match b.as_str() {
            "nb" | "nn" => "no".to_owned(),
            "yue" => "zh".to_owned(),
            _ => b,
        };
        if !out.contains(&code) {
            out.push(code);
        }
    }
    out
}

/// The asked languages from the header: comma separated codes, each two to
/// eight letters (a region after `-` kept), at most `MAX_LANGUAGES`; anything
/// else is left out, never guessed.
pub fn parse_languages(header: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in header.split(',') {
        let code = part.trim();
        let mut pieces = code.split('-');
        let ok = pieces.next().is_some_and(|p| {
            (2..=8).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphabetic())
        }) && pieces
            .all(|p| (1..=8).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphanumeric()));
        if ok && !out.iter().any(|c| c == code) {
            out.push(code.to_owned());
        }
        if out.len() == MAX_LANGUAGES {
            break;
        }
    }
    out
}

/// A corner from the reader (a share of the picture, 0 to 1, from its bottom
/// left) in the picture's pixels from its top left.
pub fn to_pixels(unit: (f64, f64), width: usize, height: usize) -> (f64, f64) {
    (unit.0 * width as f64, (1.0 - unit.1) * height as f64)
}

/// Four corners from the reader (top left, top right, bottom right, bottom
/// left, each a share from the bottom left) as the page's eight numbers.
pub fn quad_of(corners: [(f64, f64); 4], width: usize, height: usize) -> Quad {
    let mut out = [0.0; 8];
    for (i, corner) in corners.into_iter().enumerate() {
        let (x, y) = to_pixels(corner, width, height);
        out[i * 2] = x;
        out[i * 2 + 1] = y;
    }
    out
}

/// The area of four corners (shoelace formula), in the reader's shares.
pub fn unit_area(corners: &[(f64, f64); 4]) -> f64 {
    let mut sum = 0.0;
    for i in 0..4 {
        let (ax, ay) = corners[i];
        let (bx, by) = corners[(i + 1) % 4];
        sum += ax * by - bx * ay;
    }
    sum.abs() / 2.0
}

/// A rectangle must have sides of at least this share of the picture's
/// shorter side to be looked at (the iPhone's `minPageShare`).
pub const MIN_PAGE_SHARE: f32 = 0.25;
/// A page fills at least this share of the picture (the iPhone's
/// `minPageArea`): anything smaller is a table on the page or a label.
pub const MIN_PAGE_AREA: f64 = 0.3;

/* -------------------------------------------------------------- reading */

/// Every language the reader knows here, as the page asks for them.
pub fn languages() -> Result<Languages, ReadError> {
    imp::supported().map(|tags| Languages {
        languages: bases(&tags),
        page_edges: AVAILABLE,
    })
}

/// The lines and words on a picture. `languages`: Lexpad's codes, the
/// notebook's first; none lets the reader find the language itself.
pub fn read(bytes: &[u8], languages: &[String]) -> Result<Page, ReadError> {
    if bytes.is_empty() || bytes.len() > MAX_BYTES {
        return Err(ReadError::Unreadable);
    }
    imp::read(bytes, languages)
}

/// The paper's corners on a picture, when the reader sees a page in it.
pub fn find_page(bytes: &[u8]) -> Result<FoundPage, ReadError> {
    if bytes.is_empty() || bytes.len() > MAX_BYTES {
        return Err(ReadError::Unreadable);
    }
    imp::find_page(bytes)
}

/* ------------------------------------------------------------- commands */

/// The picture's bytes a call carries (the page sends them as the call's raw body).
fn body_of(request: &tauri::ipc::Request<'_>) -> Result<Vec<u8>, Value> {
    match request.body() {
        tauri::ipc::InvokeBody::Raw(bytes) => Ok(bytes.clone()),
        tauri::ipc::InvokeBody::Json(_) => Err(ReadError::Unreadable.to_value()),
    }
}

async fn off_main<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ReadError> + Send + 'static,
) -> Result<T, Value> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|_| ReadError::Failed("The reader stopped.".into()).to_value())?
        .map_err(|e| e.to_value())
}

/// The languages this Mac reads.
#[tauri::command]
pub async fn text_languages() -> Result<Languages, Value> {
    off_main(languages).await
}

/// The words on the picture in the call's body.
#[tauri::command]
pub async fn text_read(request: tauri::ipc::Request<'_>) -> Result<Page, Value> {
    let bytes = body_of(&request)?;
    let asked = request
        .headers()
        .get(LANGUAGES_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(parse_languages)
        .unwrap_or_default();
    off_main(move || read(&bytes, &asked)).await
}

/// The paper's corners on the picture in the call's body.
#[tauri::command]
pub async fn text_find_page(request: tauri::ipc::Request<'_>) -> Result<FoundPage, Value> {
    let bytes = body_of(&request)?;
    off_main(move || find_page(&bytes)).await
}

/* --------------------------------------------------------------- Vision */

#[cfg(target_os = "macos")]
mod imp {
    use std::cell::RefCell;
    use std::ptr::NonNull;
    use std::rc::Rc;

    use block2::RcBlock;
    use objc2::rc::{autoreleasepool, Retained};
    use objc2::runtime::Bool;
    use objc2::{available, msg_send, AllocAnyThread};
    use objc2_core_foundation::{
        CFBoolean, CFData, CFDictionary, CFNumber, CFRetained, CFString, CFType, CGPoint,
    };
    use objc2_core_graphics::CGImage;
    use objc2_foundation::{
        NSArray, NSDictionary, NSError, NSRange, NSString, NSStringEnumerationOptions,
    };
    use objc2_image_io::{
        kCGImageSourceCreateThumbnailFromImageAlways, kCGImageSourceCreateThumbnailWithTransform,
        kCGImageSourceThumbnailMaxPixelSize, CGImageSource,
    };
    use objc2_vision::{
        VNDetectRectanglesRequest, VNImageRequestHandler, VNRecognizeTextRequest, VNRecognizedText,
        VNRectangleObservation, VNRequest, VNRequestTextRecognitionLevel,
    };

    use super::{
        quad_of, tags_for_all, unit_area, FoundPage, Line, Page, ReadError, Word, MAX_SIDE,
        MIN_PAGE_AREA, MIN_PAGE_SHARE,
    };

    /// `VNRecognizeTextRequestRevision2`, the newest revision on macOS 11
    /// (the bindings mark the constant deprecated, with no replacement for that system).
    const REVISION_2: usize = 2;

    fn text_request() -> Retained<VNRecognizeTextRequest> {
        let request = VNRecognizeTextRequest::new();
        request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
        request
    }

    fn strings(list: &NSArray<NSString>) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    /// The reader's own tags at the accurate level, newest revision.
    fn supported_on(request: &VNRecognizeTextRequest) -> Result<Vec<String>, ReadError> {
        let list = if available!(macos = 12.0) {
            unsafe { request.supportedRecognitionLanguagesAndReturnError() }
        } else {
            // macOS 11: only the class method, for revision 2 (the newest there).
            #[allow(deprecated)]
            unsafe {
                VNRecognizeTextRequest::supportedRecognitionLanguagesForTextRecognitionLevel_revision_error(
                    VNRequestTextRecognitionLevel::Accurate,
                    REVISION_2,
                )
            }
        };
        list.map(|l| strings(&l))
            .map_err(|e| ReadError::Failed(e.localizedDescription().to_string()))
    }

    pub fn supported() -> Result<Vec<String>, ReadError> {
        autoreleasepool(|_| supported_on(&text_request()))
    }

    /// The picture, turned as its EXIF says, no larger than `MAX_SIDE`.
    fn load(bytes: &[u8]) -> Result<CFRetained<CGImage>, ReadError> {
        let data = CFData::from_bytes(bytes);
        let source =
            unsafe { CGImageSource::with_data(&data, None) }.ok_or(ReadError::Unreadable)?;
        let side = CFNumber::new_i64(MAX_SIDE as i64);
        let yes = CFBoolean::new(true);
        let keys: [&CFString; 3] = unsafe {
            [
                kCGImageSourceCreateThumbnailFromImageAlways,
                kCGImageSourceCreateThumbnailWithTransform,
                kCGImageSourceThumbnailMaxPixelSize,
            ]
        };
        let values: [&CFType; 3] = [yes, yes, &side];
        let options = CFDictionary::<CFString, CFType>::from_slices(&keys, &values);
        unsafe { source.thumbnail_at_index(0, Some(options.as_opaque())) }
            .ok_or(ReadError::Unreadable)
    }

    fn perform(image: &CGImage, request: &VNRequest) -> Result<(), ReadError> {
        let handler = unsafe {
            VNImageRequestHandler::initWithCGImage_options(
                VNImageRequestHandler::alloc(),
                image,
                &NSDictionary::new(),
            )
        };
        handler
            .performRequests_error(&NSArray::from_slice(&[request]))
            .map_err(|e| ReadError::Failed(e.localizedDescription().to_string()))
    }

    fn corners(r: &VNRectangleObservation) -> [(f64, f64); 4] {
        let p = |c: CGPoint| (c.x, c.y);
        unsafe {
            [
                p(r.topLeft()),
                p(r.topRight()),
                p(r.bottomRight()),
                p(r.bottomLeft()),
            ]
        }
    }

    /// The system's own word breaks of a line (they cut Chinese and Japanese
    /// into words, not single characters), each with its box.
    fn words_of(best: &VNRecognizedText, width: usize, height: usize) -> Vec<Word> {
        let text = best.string();
        let ranges: Rc<RefCell<Vec<NSRange>>> = Rc::default();
        let kept = Rc::clone(&ranges);
        let block = RcBlock::new(
            move |_: *mut NSString, range: NSRange, _: NSRange, _: NonNull<Bool>| {
                kept.borrow_mut().push(range);
            },
        );
        text.enumerateSubstringsInRange_options_usingBlock(
            NSRange::new(0, text.length()),
            NSStringEnumerationOptions::ByWords | NSStringEnumerationOptions::Localized,
            &block,
        );
        let found = ranges.borrow().clone();
        found
            .into_iter()
            .filter_map(|range| {
                let part = text.substringWithRange(range).to_string();
                // `boundingBoxForRange:error:` is not in the generated bindings.
                let box_: Result<Retained<VNRectangleObservation>, Retained<NSError>> =
                    unsafe { msg_send![best, boundingBoxForRange: range, error: _] };
                box_.ok().map(|b| Word {
                    text: part,
                    quad: quad_of(corners(&b), width, height),
                })
            })
            .collect()
    }

    pub fn read(bytes: &[u8], languages: &[String]) -> Result<Page, ReadError> {
        autoreleasepool(|_| {
            let image = load(bytes)?;
            let request = text_request();
            request.setUsesLanguageCorrection(true);
            let supported = supported_on(&request)?;
            let tags = tags_for_all(languages, &supported);
            if !languages.is_empty() && tags.is_empty() {
                return Err(ReadError::UnsupportedLanguage);
            }
            if !tags.is_empty() {
                let list: Vec<Retained<NSString>> =
                    tags.iter().map(|t| NSString::from_str(t)).collect();
                request.setRecognitionLanguages(&NSArray::from_retained_slice(&list));
            }
            if available!(macos = 13.0) {
                request.setAutomaticallyDetectsLanguage(tags.is_empty());
            }
            perform(&image, &request)?;
            let width = CGImage::width(Some(&image));
            let height = CGImage::height(Some(&image));
            let mut lines = Vec::new();
            for observation in request.results().map(|r| r.to_vec()).unwrap_or_default() {
                let Some(best) = observation.topCandidates(1).firstObject() else {
                    continue;
                };
                lines.push(Line {
                    text: best.string().to_string(),
                    quad: quad_of(corners(&observation), width, height),
                    confidence: f64::from(best.confidence()),
                    words: words_of(&best, width, height),
                });
            }
            Ok(Page {
                width,
                height,
                lines,
            })
        })
    }

    /// The largest four-sided shape that fills enough of the picture (the
    /// iPhone's `pageByRectangle`; its document finder missed real pages).
    pub fn find_page(bytes: &[u8]) -> Result<FoundPage, ReadError> {
        autoreleasepool(|_| {
            let image = load(bytes)?;
            let request = unsafe { VNDetectRectanglesRequest::new() };
            unsafe {
                request.setMaximumObservations(4);
                request.setMinimumSize(MIN_PAGE_SHARE);
                request.setMinimumAspectRatio(0.3);
                request.setQuadratureTolerance(35.0);
                request.setMinimumConfidence(0.5);
            }
            perform(&image, &request)?;
            let width = CGImage::width(Some(&image));
            let height = CGImage::height(Some(&image));
            let best = unsafe { request.results() }
                .map(|r| r.to_vec())
                .unwrap_or_default()
                .into_iter()
                .map(|r| corners(&r))
                .filter(|c| unit_area(c) >= MIN_PAGE_AREA)
                .max_by(|a, b| unit_area(a).total_cmp(&unit_area(b)));
            Ok(FoundPage {
                width,
                height,
                quad: best.map(|c| quad_of(c, width, height)),
            })
        })
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::{FoundPage, Page, ReadError};

    fn none() -> ReadError {
        ReadError::Failed("No text reader on this system.".into())
    }

    pub fn supported() -> Result<Vec<String>, ReadError> {
        Err(none())
    }

    pub fn read(_: &[u8], _: &[String]) -> Result<Page, ReadError> {
        Err(none())
    }

    pub fn find_page(_: &[u8]) -> Result<FoundPage, ReadError> {
        Err(none())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(list: &[&str]) -> Vec<String> {
        list.iter().map(|t| (*t).to_owned()).collect()
    }

    #[test]
    fn a_tag_is_matched_by_its_language_part() {
        let supported = s(&[
            "en-US", "fr-FR", "de-DE", "zh-Hant", "zh-Hans", "yue-Hant", "ja-JP", "nb-NO",
        ]);
        assert_eq!(tags_for("en", &supported), s(&["en-US"]));
        assert_eq!(tags_for("no", &supported), s(&["nb-NO"]));
        // Mandarin first, simplified before traditional, Cantonese last.
        assert_eq!(
            tags_for("zh", &supported),
            s(&["zh-Hans", "zh-Hant", "yue-Hant"])
        );
        assert!(tags_for("fa", &supported).is_empty());
        assert_eq!(
            tags_for_all(&s(&["de", "en", "de"]), &supported),
            s(&["de-DE", "en-US"])
        );
    }

    #[test]
    fn the_list_is_given_as_lexpads_codes() {
        let supported = s(&[
            "en-US", "en-GB", "zh-Hans", "yue-Hans", "nn-NO", "pt_BR", "ja-JP",
        ]);
        assert_eq!(bases(&supported), s(&["en", "zh", "no", "pt", "ja"]));
    }

    #[test]
    fn the_header_gives_plain_codes_only() {
        assert_eq!(parse_languages("en, de ,ja"), s(&["en", "de", "ja"]));
        assert_eq!(parse_languages("zh-Hans,en,en"), s(&["zh-Hans", "en"]));
        assert!(parse_languages("").is_empty());
        assert_eq!(parse_languages("e,<x>,fa;drop,../x,ko"), s(&["ko"]));
        assert_eq!(parse_languages(&"en,".repeat(40)), s(&["en"]));
        let many = (b'a'..=b'z')
            .map(|c| format!("{}{}", c as char, c as char))
            .collect::<Vec<_>>()
            .join(",");
        assert_eq!(parse_languages(&many).len(), MAX_LANGUAGES);
    }

    #[test]
    fn corners_turn_into_the_pictures_pixels_from_its_top_left() {
        // The reader's (0, 1) is the picture's top left.
        let quad = quad_of([(0.0, 1.0), (1.0, 1.0), (1.0, 0.0), (0.0, 0.0)], 200, 100);
        assert_eq!(quad, [0.0, 0.0, 200.0, 0.0, 200.0, 100.0, 0.0, 100.0]);
        assert!((unit_area(&[(0.0, 1.0), (0.5, 1.0), (0.5, 0.0), (0.0, 0.0)]) - 0.5).abs() < 1e-9);
    }

    #[test]
    fn a_refusal_carries_the_pages_failure_word() {
        assert_eq!(
            ReadError::UnsupportedLanguage.to_value()["code"],
            "unsupported_language"
        );
        assert_eq!(ReadError::Unreadable.to_value()["code"], "unreadable");
        assert_eq!(
            ReadError::Failed("x".into()).to_value(),
            json!({"code": "failed", "message": "x"})
        );
    }

    #[test]
    fn nothing_and_too_much_are_not_pictures() {
        assert_eq!(read(&[], &[]), Err(ReadError::Unreadable));
        assert_eq!(find_page(&[]), Err(ReadError::Unreadable));
        assert_eq!(
            read(&vec![0u8; MAX_BYTES + 1], &[]),
            Err(ReadError::Unreadable)
        );
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn windows_has_no_reader() {
        const { assert!(!AVAILABLE) };
        assert_eq!(languages().unwrap_err().code(), "failed");
    }

    /// The three test photos (`tests/fixtures/text`, made by `make.py`), read
    /// by Vision as the page will get them: text and corners in the upright
    /// picture's pixels, in the shape `native.ts` `rawPage` reads.
    #[cfg(target_os = "macos")]
    mod vision {
        use std::time::Instant;

        use super::super::*;

        fn fixture(name: &str) -> Vec<u8> {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/text")
                .join(name);
            std::fs::read(path).expect("the test photo")
        }

        fn words(page: &Page) -> Vec<String> {
            page.lines
                .iter()
                .flat_map(|l| l.words.iter().map(|w| w.text.clone()))
                .collect()
        }

        /// Every corner on the picture, every line and word with its box, and the JSON the page reads.
        fn check_shape(page: &Page) {
            assert!(!page.lines.is_empty());
            let inside = |q: &Quad| {
                q.chunks(2).all(|p| {
                    p[0] >= -2.0
                        && p[0] <= page.width as f64 + 2.0
                        && p[1] >= -2.0
                        && p[1] <= page.height as f64 + 2.0
                })
            };
            for line in &page.lines {
                assert!(inside(&line.quad), "{line:?}");
                assert!((0.0..=1.0).contains(&line.confidence));
                assert!(!line.words.is_empty(), "{line:?}");
                for word in &line.words {
                    assert!(inside(&word.quad), "{word:?}");
                    // The top edge is above the bottom edge: the picture's y runs down.
                    assert!(
                        word.quad[1] < word.quad[7] && word.quad[3] < word.quad[5],
                        "{word:?}"
                    );
                }
            }
            let v = serde_json::to_value(page).unwrap();
            assert!(v["width"].is_u64() && v["height"].is_u64());
            let line = &v["lines"][0];
            assert!(line["text"].is_string() && line["confidence"].is_number());
            assert_eq!(line["quad"].as_array().unwrap().len(), 8);
            assert!(line["words"][0]["text"].is_string());
            assert_eq!(line["words"][0]["quad"].as_array().unwrap().len(), 8);
        }

        fn timed(name: &str, languages: &[&str]) -> Page {
            let asked: Vec<String> = languages.iter().map(|l| (*l).to_owned()).collect();
            let bytes = fixture(name);
            let start = Instant::now();
            let page = read(&bytes, &asked).expect("read");
            println!(
                "{name}: {} lines in {} ms",
                page.lines.len(),
                start.elapsed().as_millis()
            );
            // `LEXPAD_TEXT_DUMP=1` prints the answer the page gets (status/DK6.md, the front's test).
            if std::env::var_os("LEXPAD_TEXT_DUMP").is_some() {
                println!("{}", serde_json::to_string(&page).unwrap());
            }
            page
        }

        #[test]
        fn the_mac_lists_its_languages_without_persian() {
            let list = languages().expect("languages").languages;
            for code in ["en", "de", "ja"] {
                assert!(list.iter().any(|c| c == code), "{code} in {list:?}");
            }
            assert!(!list.iter().any(|c| c == "fa"), "{list:?}");
            assert_eq!(
                read(&fixture("english.png"), &["fa".into()]),
                Err(ReadError::UnsupportedLanguage)
            );
        }

        #[test]
        fn english_on_a_turned_page() {
            let page = timed("english.png", &["en"]);
            // The first read of a run loads the reader's model; the next is the real cost.
            assert_eq!(timed("english.png", &["en"]), page);
            assert_eq!((page.width, page.height), (1240, 880));
            check_shape(&page);
            let all = words(&page).join(" ");
            for w in ["quick", "brown", "fox", "lazy", "river", "morning"] {
                assert!(all.contains(w), "{w} in {all}");
            }
            // The page is turned 3° to the left: a line's right end is higher than its left.
            let first = &page.lines[0];
            assert!(first.quad[3] < first.quad[1], "{:?}", first.quad);
            let fox = page
                .lines
                .iter()
                .flat_map(|l| &l.words)
                .find(|w| w.text == "fox")
                .unwrap();
            assert!(fox.quad[2] - fox.quad[0] > 40.0, "{fox:?}");
        }

        #[test]
        fn german_stored_sideways_is_read_upright() {
            let page = timed("german.jpg", &["de", "en"]);
            // Stored 880 × 1240 with EXIF turn 6: read upright.
            assert_eq!((page.width, page.height), (1240, 880));
            check_shape(&page);
            let all = words(&page).join(" ");
            for w in ["Zug", "fährt", "Kaffee", "Bahnhof", "Grüße", "München"] {
                assert!(all.contains(w), "{w} in {all}");
            }
            // Upright: lines run left to right, wider than tall.
            let line = &page.lines[0];
            assert!(
                line.quad[2] - line.quad[0] > 3.0 * (line.quad[7] - line.quad[1]),
                "{line:?}"
            );
        }

        #[test]
        fn japanese_is_cut_into_words() {
            let page = timed("japanese.png", &["ja"]);
            check_shape(&page);
            let text: String = page.lines.iter().map(|l| l.text.as_str()).collect();
            for w in ["天気", "友達", "日本語", "勉強"] {
                assert!(text.contains(w), "{w} in {text}");
            }
            // The system's word breaks, not one word per line or per character.
            let line = page.lines.iter().find(|l| l.text.contains("天気")).unwrap();
            assert!(line.words.len() >= 3, "{:?}", line.words);
            assert!(
                line.words.iter().any(|w| w.text.chars().count() >= 2),
                "{:?}",
                line.words
            );
        }

        #[test]
        fn a_page_on_a_desk_is_found() {
            let found = find_page(&fixture("japanese.png")).expect("find_page");
            assert_eq!((found.width, found.height), (1240, 880));
            let quad = found.quad.expect("the paper's corners");
            // The paper is at (120, 120) to (1120, 760).
            for (got, want) in quad
                .iter()
                .zip([120.0, 120.0, 1120.0, 120.0, 1120.0, 760.0, 120.0, 760.0])
            {
                assert!((got - want).abs() < 12.0, "{quad:?}");
            }
        }

        #[test]
        fn a_file_that_is_no_picture_is_unreadable() {
            assert_eq!(
                read(b"not a picture at all", &[]),
                Err(ReadError::Unreadable)
            );
        }
    }
}
