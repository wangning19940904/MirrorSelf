//! Model providers (architecture §5 stage 5b, §12): OCR and structured lab
//! extraction behind one [`ModelProvider`] trait, so each host can use what
//! it has.
//!
//! - `apple-vision` (macOS): PDF text layers via PDFKit, scans and photos via
//!   Apple Vision, through a small Swift helper compiled on first use.
//! - `recorded:<dir>` (any host): replays OCR saved with
//!   `mirrorself dev ocr --record`. CI and the eval set use it, since Linux
//!   runners have no Vision.
//!
//! Extraction defaults to [`rules::extract`], a deterministic layout parser
//! that fills the §5 lab schema. An LLM provider (Ollama, Apple Foundation
//! Models, an opt-in cloud API) would override [`ModelProvider::extract`] and
//! return the same schema; the pipeline validates every provider's output
//! the same way ([`validate`]).

pub mod apple;
pub mod recorded;
pub mod rules;
mod validate;

use std::path::PathBuf;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::config::OcrConfig;
use crate::error::invalid;
use crate::labs::Dictionary;

pub use validate::{validate, Context as ValidateContext, Reason, Validated};

/// Version of the built-in extractor; part of `report.extract`'s outputs.
pub const RULES_VERSION: &str = "1.3.0";

#[derive(Debug, Clone, Copy)]
pub struct DocumentInput<'a> {
    pub mime: &'a str,
    pub bytes: &'a [u8],
    /// `zh` or `en`, from `import report --lang`.
    pub lang: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OcrWord {
    pub text: String,
    /// `[x0, y0, x1, y1]`, top-left origin: PDF points or image pixels.
    pub bbox: [f64; 4],
    pub confidence: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OcrLine {
    pub text: String,
    pub bbox: [f64; 4],
    pub confidence: f64,
    #[serde(default)]
    pub words: Vec<OcrWord>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OcrPage {
    pub page: u32,
    pub width: f64,
    pub height: f64,
    /// `text_layer` (exact text from a PDF) or `ocr`.
    pub source: String,
    pub lines: Vec<OcrLine>,
    /// A second recognition pass over the same image, used to confirm
    /// numbers, units and ranges.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt_lines: Option<Vec<OcrLine>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OcrDocument {
    pub engine: String,
    pub engine_version: String,
    pub pages: Vec<OcrPage>,
}

impl OcrDocument {
    /// Page text in reading order, one line per OCR line: top to bottom,
    /// and left to right among lines at the same height.
    pub fn page_text(page: &OcrPage) -> String {
        let middle = |l: &OcrLine| (l.bbox[1] + l.bbox[3]) / 2.0;
        let mut lines: Vec<&OcrLine> = page.lines.iter().collect();
        lines.sort_by(|a, b| middle(a).total_cmp(&middle(b)));
        // "At the same height" is not transitive, so it cannot be a sort
        // order: walk down the page and start a new row when a line sits
        // clearly below the row's first one.
        let mut rows: Vec<Vec<&OcrLine>> = Vec::new();
        for line in lines {
            let same_row = rows.last().and_then(|r| r.first()).is_some_and(|first| {
                let h = (first.bbox[3] - first.bbox[1]).max(line.bbox[3] - line.bbox[1]).max(1.0);
                middle(line) - middle(first) < h * 0.5
            });
            match rows.last_mut() {
                Some(row) if same_row => row.push(line),
                _ => rows.push(vec![line]),
            }
        }
        for row in &mut rows {
            row.sort_by(|a, b| a.bbox[0].total_cmp(&b.bbox[0]));
        }
        rows.iter().flatten().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n")
    }
}

/// The lab extraction output schema (§5), shared by every provider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LabExtraction {
    pub report: ReportInfo,
    pub results: Vec<LabResult>,
    /// Rows the source shows without a value (an app listing a panel whose
    /// results it does not display). They are not results; the document
    /// only records that they were there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blank: Vec<BlankRow>,
}

/// A lab row with a name, and perhaps a range, but no value in the source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlankRow {
    /// The analyte exactly as printed (untrusted document text).
    pub analyte_name: String,
    pub loinc: Option<String>,
    pub page: u32,
    pub panel: Option<String>,
}

/// What an imaging viewer's overlay says about a study, as printed
/// (untrusted document text). The date is the report's `issued_at`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ImagingStudy {
    pub accession: Option<String>,
    /// `HH:MM:SS`, local to wherever the study was done.
    pub time: Option<String>,
    pub facility: Option<String>,
    pub device_maker: Option<String>,
    pub device_model: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ReportInfo {
    /// `YYYY-MM-DD` as printed on the report.
    pub issued_at: Option<String>,
    pub provider: Option<String>,
    /// `zh` or `en`.
    pub language: Option<String>,
    /// What the document turned out to be: `lab_report` (it has lab rows)
    /// or `imaging_study` (a viewer's screen); `None` when neither.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// `screenshot` when the image is a phone's screen (it has a status
    /// bar). The clock on it is when it was captured, not a result's date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture: Option<String>,
    /// Titles of the panels the rows sit under, in document order
    /// (untrusted document text).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub panels: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub study: Option<ImagingStudy>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LabResult {
    /// The analyte exactly as printed (untrusted document text).
    pub analyte_name: String,
    /// The analyte's code in the lab dictionary: a LOINC code, or the
    /// `local:` code of an analyte a schema pack defines.
    pub loinc: Option<String>,
    pub value: Option<f64>,
    /// Qualitative results (`阴性`, `negative`) or values that did not parse.
    pub value_text: Option<String>,
    /// The value as printed, without its flag and unit: `4.20` where `value`
    /// is 4.2, or the same words as `value_text` (untrusted document text).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_as_printed: Option<String>,
    /// Unit as printed.
    pub unit: Option<String>,
    pub ref_low: Option<f64>,
    pub ref_high: Option<f64>,
    pub flag_as_printed: Option<String>,
    /// 1-based page of the source document.
    pub page: u32,
    pub bbox: [f64; 4],
    pub confidence: f64,
    /// The printed reference range text (`0-3.40`, `<5.20`, `阴性`).
    #[serde(default)]
    pub ref_text: Option<String>,
    /// The title the row sits under (`血脂二号`), as printed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel: Option<String>,
    /// `urine` or `other` (stool, …) when the section says the row is not a
    /// blood test; `None` for blood or unknown. A name alone is then not
    /// enough to map it: stool `红细胞` is not a red cell count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub specimen: Option<String>,
}

pub trait ModelProvider: Send + Sync {
    /// Stable name recorded with every document it read, e.g. `apple-vision`.
    fn name(&self) -> String;

    fn ocr(&self, input: &DocumentInput<'_>) -> Result<OcrDocument>;

    /// False when this host has no OCR at all. Files nobody declared to be
    /// reports (uploads) are then left alone instead of failing one by one;
    /// an explicit `import report` still runs and reports why it cannot.
    fn available(&self) -> bool {
        true
    }

    /// Fills the §5 schema from OCR output. The default is the deterministic
    /// layout parser; LLM providers override this. `dict` is the home's lab
    /// dictionary (built-ins plus schema packs): the names and units a row
    /// can be matched to, and the codes `loinc` may carry.
    fn extract(&self, ocr: &OcrDocument, lang: Option<&str>, dict: &Dictionary) -> Result<LabExtraction> {
        Ok(rules::extract(ocr, lang, dict))
    }

    /// Name and version of the extractor, recorded with each extraction.
    fn extractor(&self) -> String {
        format!("layout-rules@{RULES_VERSION}")
    }
}

/// Used where no OCR is available; importing still stores the file.
pub struct Unavailable(pub String);

impl ModelProvider for Unavailable {
    fn name(&self) -> String {
        "none".into()
    }

    fn ocr(&self, _input: &DocumentInput<'_>) -> Result<OcrDocument> {
        Err(invalid(self.0.clone()))
    }

    fn available(&self) -> bool {
        false
    }
}

/// The provider named in `[ocr] provider` (default: `apple-vision` on
/// macOS, none elsewhere).
pub fn from_config(cfg: &OcrConfig) -> Result<Box<dyn ModelProvider>> {
    let name = cfg.provider.clone().unwrap_or_else(|| {
        if cfg!(target_os = "macos") { "apple-vision" } else { "none" }.to_string()
    });
    match name.split_once(':') {
        Some(("recorded", dir)) => Ok(Box::new(recorded::Recorded::open(PathBuf::from(dir))?)),
        _ if name == "apple-vision" => Ok(Box::new(apple::AppleVision::new(cfg.helper.clone()))),
        _ if name == "none" => Ok(Box::new(Unavailable(
            "no OCR provider on this host: set [ocr] provider in mirrorself.toml \
             (apple-vision on macOS, or recorded:<dir> to replay saved OCR)"
                .into(),
        ))),
        _ => Err(invalid(format!(
            "unknown model provider '{name}' (expected apple-vision, recorded:<dir> or none)"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, x: f64, y: f64) -> OcrLine {
        OcrLine { text: text.into(), bbox: [x, y, x + 40.0, y + 10.0], confidence: 1.0, words: Vec::new() }
    }

    #[test]
    fn page_text_reads_rows_top_down_and_left_to_right() {
        let page = |lines| OcrPage { page: 1, width: 600.0, height: 800.0, source: "ocr".into(), lines, alt_lines: None };
        let p = page(vec![line("value", 300.0, 101.0), line("below", 50.0, 130.0), line("name", 50.0, 100.0)]);
        assert_eq!(OcrDocument::page_text(&p), "name\nvalue\nbelow");
        // Lines a few points apart, each "level" with the next but not with
        // the one after: no order of pairs exists, and none is needed.
        let stairs: Vec<OcrLine> = (0..60).map(|i| line(&i.to_string(), 500.0 - 7.0 * f64::from(i), 4.0 * f64::from(i))).collect();
        let text = OcrDocument::page_text(&page(stairs));
        assert_eq!(text.lines().count(), 60);
        assert_eq!(text.lines().next(), Some("1"), "0 and 1 share a row; 1 is further left");
    }
}
