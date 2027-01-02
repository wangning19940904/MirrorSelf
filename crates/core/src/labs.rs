//! Lab analytes for checkup reports (architecture §6–7): LOINC codes, the
//! names reports print them under (zh and en), UCUM units with conversion
//! factors, and plausibility bounds that catch OCR slips such as a lost
//! decimal point.
//!
//! One LOINC code per analyte keeps an analyte comparable across years; the
//! property-specific variants (mass vs. substance concentration) are listed
//! in `also` and resolve to the same analyte. Bounds are wide physiological
//! limits for catching extraction errors, not reference ranges: flags always
//! come from the report's own printed range (§7 health guardrails).
//!
//! Every lookup goes through a [`Dictionary`]: the built-in analytes plus
//! whatever the user's schema packs add ([`packs`], `<home>/schema/*.toml`).
//! A pack is data. It can add analytes and units; it cannot change or
//! replace a built-in, and nothing in it is ever executed.

pub mod packs;
pub mod presets;

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use anyhow::Result;
use rusqlite::{params, Connection};
use serde::Serialize;

use crate::collections::{self, Collection};
use crate::crypto::sha256_hex;
use crate::error::invalid;

pub use packs::Pack;

/// Prefix of the code of an analyte that has no LOINC code.
pub const LOCAL_PREFIX: &str = "local:";

/// `observations.code_system` for a lab code: `local` or `loinc`.
pub fn code_system(code: &str) -> &'static str {
    if code.starts_with(LOCAL_PREFIX) {
        "local"
    } else {
        "loinc"
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Analyte {
    /// A LOINC code, or `local:<slug>` for an analyte a schema pack defines
    /// without one.
    pub code: String,
    /// Other codes that mean the same analyte (e.g. the mmol/L variant).
    pub also: Vec<String>,
    pub display: String,
    pub display_zh: Option<String>,
    /// Printed names and abbreviations, zh and en.
    pub aliases: Vec<String>,
    /// Canonical unit (UCUM for the built-ins); empty for qualitative results.
    pub unit: String,
    /// Other accepted units and the factor that converts them to `unit`.
    pub alt_units: Vec<(String, f64)>,
    /// Wide plausibility bounds in the canonical unit. A pack may leave them
    /// out; then no value is implausible.
    pub plausible: Option<(f64, f64)>,
    pub qualitative: bool,
    /// Matched only in a urinalysis section (or with an explicit 尿/urine prefix).
    pub urine: bool,
    /// The schema pack that defines the analyte; `None` for a built-in.
    pub pack: Option<String>,
}

/// A built-in analyte as the table below spells it.
struct Builtin {
    loinc: &'static str,
    also: &'static [&'static str],
    display: &'static str,
    display_zh: &'static str,
    aliases: &'static [&'static str],
    unit: &'static str,
    alt_units: &'static [(&'static str, f64)],
    plausible: (f64, f64),
    qualitative: bool,
    urine: bool,
}

impl Builtin {
    fn analyte(&self) -> Analyte {
        Analyte {
            code: self.loinc.to_string(),
            also: self.also.iter().map(|c| c.to_string()).collect(),
            display: self.display.to_string(),
            display_zh: Some(self.display_zh.to_string()),
            aliases: self.aliases.iter().map(|a| a.to_string()).collect(),
            unit: self.unit.to_string(),
            alt_units: self.alt_units.iter().map(|(u, f)| (u.to_string(), *f)).collect(),
            plausible: (!self.qualitative).then_some(self.plausible),
            qualitative: self.qualitative,
            urine: self.urine,
            pack: None,
        }
    }
}

#[allow(clippy::too_many_arguments)]
const fn a(
    loinc: &'static str,
    also: &'static [&'static str],
    display: &'static str,
    display_zh: &'static str,
    aliases: &'static [&'static str],
    unit: &'static str,
    alt_units: &'static [(&'static str, f64)],
    plausible: (f64, f64),
) -> Builtin {
    Builtin { loinc, also, display, display_zh, aliases, unit, alt_units, plausible, qualitative: false, urine: false }
}

const fn urine_qualitative(loinc: &'static str, display: &'static str, display_zh: &'static str, aliases: &'static [&'static str]) -> Builtin {
    Builtin {
        loinc,
        also: &[],
        display,
        display_zh,
        aliases,
        unit: "",
        alt_units: &[],
        plausible: (0.0, 0.0),
        qualitative: true,
        urine: true,
    }
}

const MG_DL_CHOL: f64 = 1.0 / 38.67;

/// The unit of a ratio: reports print none, or a dash.
pub const RATIO: &str = "{ratio}";

/// The built-in analytes. Read them through [`Dictionary::builtin`].
const BUILTIN: &[Builtin] = &[
    // Complete blood count.
    a("6690-2", &[], "Leukocytes (WBC)", "白细胞计数", &["白细胞计数", "白细胞", "WBC", "White blood cell count", "White blood cells", "Leukocytes", "WBC count"],
      "10*9/L", &[("10*3/uL", 1.0)], (0.1, 100.0)),
    a("789-8", &[], "Erythrocytes (RBC)", "红细胞计数", &["红细胞计数", "红细胞", "RBC", "Red blood cell count", "Red blood cells", "Erythrocytes", "RBC count"],
      "10*12/L", &[("10*6/uL", 1.0)], (0.5, 9.0)),
    a("718-7", &[], "Hemoglobin", "血红蛋白", &["血红蛋白", "血红蛋白浓度", "HGB", "Hb", "Hemoglobin", "Haemoglobin"],
      "g/L", &[("g/dL", 10.0)], (20.0, 250.0)),
    a("4544-3", &[], "Hematocrit", "红细胞压积", &["红细胞压积", "红细胞比容", "HCT", "Hematocrit", "Haematocrit"],
      "%", &[("L/L", 100.0)], (5.0, 75.0)),
    a("787-2", &[], "MCV", "平均红细胞体积", &["平均红细胞体积", "MCV", "Mean corpuscular volume"],
      "fL", &[], (40.0, 150.0)),
    a("785-6", &[], "MCH", "平均红细胞血红蛋白量", &["平均红细胞血红蛋白量", "平均红细胞血红蛋白含量", "MCH", "Mean corpuscular hemoglobin"],
      "pg", &[], (10.0, 50.0)),
    a("786-4", &[], "MCHC", "平均红细胞血红蛋白浓度", &["平均红细胞血红蛋白浓度", "MCHC", "Mean corpuscular hemoglobin concentration"],
      "g/L", &[("g/dL", 10.0)], (200.0, 450.0)),
    a("777-3", &[], "Platelets", "血小板计数", &["血小板计数", "血小板", "PLT", "Platelets", "Platelet count"],
      "10*9/L", &[("10*3/uL", 1.0)], (1.0, 2000.0)),
    a("770-8", &[], "Neutrophils %", "中性粒细胞百分比", &["中性粒细胞百分比", "中性粒细胞百分数", "中性粒细胞%", "NEUT%", "NE%", "Neutrophils %", "Neutrophils"],
      "%", &[], (0.0, 100.0)),
    a("736-9", &[], "Lymphocytes %", "淋巴细胞百分比", &["淋巴细胞百分比", "淋巴细胞百分数", "淋巴细胞%", "LYMPH%", "LY%", "Lymphocytes %", "Lymphocytes"],
      "%", &[], (0.0, 100.0)),
    a("5905-5", &[], "Monocytes %", "单核细胞百分比", &["单核细胞百分比", "单核细胞百分数", "单核细胞比率", "单核细胞%", "MONO%", "Monocytes %"],
      "%", &[], (0.0, 100.0)),
    a("713-8", &[], "Eosinophils %", "嗜酸性粒细胞百分比", &["嗜酸性粒细胞百分比", "嗜酸性粒细胞百分数", "嗜酸性粒细胞比率", "嗜酸性粒细胞%", "EO%", "EOS%", "Eosinophils %"],
      "%", &[], (0.0, 100.0)),
    a("706-2", &[], "Basophils %", "嗜碱性粒细胞百分比", &["嗜碱性粒细胞百分比", "嗜碱性粒细胞百分数", "嗜碱性粒细胞比率", "嗜碱性粒细胞%", "BASO%", "Basophils %"],
      "%", &[], (0.0, 100.0)),
    // Absolute differential counts. `#` is part of the printed name: `NEUT#`
    // is a count, `NEUT%` a percentage.
    a("751-8", &[], "Neutrophils #", "中性粒细胞计数", &["中性粒细胞计数", "中性粒细胞数", "中性粒细胞绝对值", "NEUT#", "NE#", "Neutrophils #", "Neutrophil count"],
      "10*9/L", &[("10*3/uL", 1.0)], (0.0, 100.0)),
    a("731-0", &[], "Lymphocytes #", "淋巴细胞计数", &["淋巴细胞计数", "淋巴细胞数", "淋巴细胞绝对值", "LYMPH#", "LY#", "Lymphocytes #", "Lymphocyte count"],
      "10*9/L", &[("10*3/uL", 1.0)], (0.0, 100.0)),
    a("742-7", &[], "Monocytes #", "单核细胞计数", &["单核细胞计数", "单核细胞数", "单核细胞绝对值", "MONO#", "Monocytes #", "Monocyte count"],
      "10*9/L", &[("10*3/uL", 1.0)], (0.0, 50.0)),
    a("711-2", &[], "Eosinophils #", "嗜酸性粒细胞计数", &["嗜酸性粒细胞计数", "嗜酸性粒细胞数", "嗜酸性粒细胞绝对值", "EO#", "EOS#", "Eosinophils #", "Eosinophil count"],
      "10*9/L", &[("10*3/uL", 1.0)], (0.0, 50.0)),
    a("704-7", &[], "Basophils #", "嗜碱性粒细胞计数", &["嗜碱性粒细胞计数", "嗜碱性粒细胞数", "嗜碱性粒细胞绝对值", "BASO#", "Basophils #", "Basophil count"],
      "10*9/L", &[("10*3/uL", 1.0)], (0.0, 20.0)),
    a("788-0", &[], "RDW-CV", "红细胞分布宽度变异系数", &["红细胞分布宽度变异系数", "红细胞分布宽度CV", "RDW-CV", "RDW-C", "RDW"],
      "%", &[], (5.0, 40.0)),
    a("32623-1", &[], "Mean platelet volume", "平均血小板体积", &["平均血小板体积", "MPV", "Mean platelet volume"],
      "fL", &[], (3.0, 30.0)),
    a("32207-3", &[], "Platelet distribution width", "血小板分布宽度", &["血小板分布宽度", "PDW", "Platelet distribution width"],
      "fL", &[], (3.0, 40.0)),
    // Lipids.
    a("2093-3", &["14647-2"], "Total cholesterol", "总胆固醇", &["总胆固醇", "胆固醇", "TC", "CHOL", "Total cholesterol", "Cholesterol", "Cholesterol, total"],
      "mmol/L", &[("mg/dL", MG_DL_CHOL)], (0.5, 25.0)),
    a("2571-8", &["14927-8"], "Triglycerides", "甘油三酯", &["甘油三酯", "三酰甘油", "TG", "TRIG", "Triglycerides", "Triglyceride"],
      "mmol/L", &[("mg/dL", 1.0 / 88.57)], (0.05, 60.0)),
    a("2085-9", &["14646-4"], "HDL cholesterol", "高密度脂蛋白胆固醇", &["高密度脂蛋白胆固醇", "高密度脂蛋白", "HDL-C", "HDL", "HDL cholesterol"],
      "mmol/L", &[("mg/dL", MG_DL_CHOL)], (0.1, 6.0)),
    a("13457-7", &["2089-1", "22748-8", "39469-2"], "LDL cholesterol", "低密度脂蛋白胆固醇",
      &["低密度脂蛋白胆固醇", "低密度脂蛋白", "LDL-C", "LDL", "LDL cholesterol", "LDL cholesterol (calc)", "LDL cholesterol, calculated"],
      "mmol/L", &[("mg/dL", MG_DL_CHOL)], (0.1, 15.0)),
    // Glucose.
    a("1558-6", &["14771-0", "2345-7", "14749-6"], "Fasting glucose", "空腹血糖",
      &["空腹血糖", "空腹血葡萄糖", "血糖", "葡萄糖", "GLU", "FPG", "Glucose", "Fasting glucose", "Glucose, fasting"],
      "mmol/L", &[("mg/dL", 1.0 / 18.016)], (0.5, 40.0)),
    a("4548-4", &[], "Hemoglobin A1c", "糖化血红蛋白", &["糖化血红蛋白", "糖化血红蛋白A1c", "HbA1c", "Hemoglobin A1c", "A1C", "Glycated hemoglobin"],
      "%", &[], (2.0, 20.0)),
    // Liver.
    a("1742-6", &[], "ALT", "丙氨酸氨基转移酶", &["丙氨酸氨基转移酶", "谷丙转氨酶", "ALT", "GPT", "SGPT", "Alanine aminotransferase"],
      "U/L", &[], (0.0, 5000.0)),
    a("1920-8", &[], "AST", "天门冬氨酸氨基转移酶", &["天门冬氨酸氨基转移酶", "天冬氨酸氨基转移酶", "谷草转氨酶", "AST", "GOT", "SGOT", "Aspartate aminotransferase"],
      "U/L", &[], (0.0, 5000.0)),
    a("2324-2", &[], "GGT", "γ-谷氨酰转移酶",
      &["γ-谷氨酰转移酶", "γ-谷氨酰基转移酶", "谷氨酰转肽酶", "γ-谷氨酰转肽酶", "r-谷氨酰转肽酶", "r-谷氨酰转移酶", "GGT", "γ-GT", "r-GT", "Gamma-glutamyl transferase"],
      "U/L", &[], (0.0, 5000.0)),
    a("6768-6", &[], "Alkaline phosphatase", "碱性磷酸酶", &["碱性磷酸酶", "ALP", "AKP", "Alkaline phosphatase"],
      "U/L", &[], (5.0, 3000.0)),
    a("1975-2", &["14631-6"], "Total bilirubin", "总胆红素", &["总胆红素", "TBIL", "T-BIL", "Total bilirubin", "Bilirubin, total"],
      "umol/L", &[("mg/dL", 17.1)], (0.5, 800.0)),
    a("1968-7", &["14629-0"], "Direct bilirubin", "直接胆红素", &["直接胆红素", "结合胆红素", "DBIL", "D-BIL", "Direct bilirubin", "Bilirubin, direct"],
      "umol/L", &[("mg/dL", 17.1)], (0.0, 600.0)),
    a("1971-1", &["14630-8"], "Indirect bilirubin", "间接胆红素", &["间接胆红素", "非结合胆红素", "IBIL", "I-BIL", "Indirect bilirubin", "Bilirubin, indirect"],
      "umol/L", &[("mg/dL", 17.1)], (0.0, 600.0)),
    a("1751-7", &[], "Albumin", "白蛋白", &["白蛋白", "清蛋白", "ALB", "Albumin"],
      "g/L", &[("g/dL", 10.0)], (5.0, 70.0)),
    a("10834-0", &[], "Globulin", "球蛋白", &["球蛋白", "GLB", "GLOB", "Globulin"],
      "g/L", &[("g/dL", 10.0)], (5.0, 90.0)),
    a("1759-0", &[], "Albumin/globulin ratio", "白蛋白/球蛋白比值", &["白蛋白/球蛋白比值", "白球比", "白球比例", "白蛋白/球蛋白", "A/G", "Albumin/globulin ratio", "A/G ratio"],
      RATIO, &[], (0.1, 10.0)),
    a("2532-0", &[], "Lactate dehydrogenase", "乳酸脱氢酶", &["乳酸脱氢酶", "LDH", "LD", "Lactate dehydrogenase"],
      "U/L", &[], (5.0, 20000.0)),
    a("14628-2", &[], "Total bile acids", "总胆汁酸", &["总胆汁酸", "TBA", "Total bile acids", "Bile acids, total"],
      "umol/L", &[], (0.0, 1000.0)),
    a("2885-2", &[], "Total protein", "总蛋白", &["总蛋白", "TP", "Total protein", "Protein, total"],
      "g/L", &[("g/dL", 10.0)], (20.0, 130.0)),
    // Kidney.
    a("2160-0", &["14682-9"], "Creatinine", "肌酐", &["肌酐", "血肌酐", "CREA", "Cr", "SCr", "Creatinine"],
      "umol/L", &[("mg/dL", 88.42)], (5.0, 3000.0)),
    a("22664-7", &["3091-6"], "Urea", "尿素", &["尿素", "UREA", "Urea"],
      "mmol/L", &[], (0.3, 80.0)),
    a("3094-0", &[], "Urea nitrogen (BUN)", "尿素氮", &["尿素氮", "BUN", "Urea nitrogen", "Blood urea nitrogen"],
      "mg/dL", &[("mmol/L", 2.8)], (1.0, 250.0)),
    a("3084-1", &["14933-6"], "Uric acid", "尿酸", &["尿酸", "血尿酸", "UA", "URIC", "Uric acid"],
      "umol/L", &[("mg/dL", 59.48)], (20.0, 1500.0)),
    a("62238-1", &["33914-3"], "eGFR", "估算肾小球滤过率", &["估算肾小球滤过率", "肾小球滤过率", "eGFR", "Estimated GFR", "eGFR (CKD-EPI)"],
      "mL/min/{1.73_m2}", &[], (1.0, 200.0)),
    // Thyroid and other common checkup analytes.
    a("3016-3", &[], "TSH", "促甲状腺激素", &["促甲状腺激素", "促甲状腺素", "TSH", "Thyroid stimulating hormone", "Thyrotropin"],
      "m[IU]/L", &[("u[IU]/mL", 1.0)], (0.001, 200.0)),
    a("3024-7", &["14920-3"], "Free T4", "游离甲状腺素", &["游离甲状腺素", "游离T4", "FT4", "Free T4", "Free thyroxine", "Thyroxine, free"],
      "pmol/L", &[("ng/dL", 12.87)], (0.5, 150.0)),
    a("3051-0", &["14928-6"], "Free T3", "游离三碘甲状腺原氨酸", &["游离三碘甲状腺原氨酸", "游离T3", "FT3", "Free T3", "Free triiodothyronine", "Triiodothyronine, free"],
      "pg/mL", &[("pmol/L", 0.651)], (0.2, 50.0)),
    a("13965-9", &[], "Homocysteine", "同型半胱氨酸", &["同型半胱氨酸", "同型半胱氨酸测定", "HCY", "Homocysteine"],
      "umol/L", &[], (0.5, 500.0)),
    a("30522-7", &[], "hs-CRP", "超敏C反应蛋白", &["超敏C反应蛋白", "超敏C-反应蛋白", "hs-CRP", "hsCRP", "High-sensitivity CRP", "C-reactive protein, high sensitivity"],
      "mg/L", &[("mg/dL", 10.0)], (0.0, 500.0)),
    a("1989-3", &[], "25-hydroxyvitamin D", "25-羟基维生素D", &["25-羟基维生素D", "25羟基维生素D", "维生素D", "25(OH)D", "25-OH Vitamin D", "Vitamin D, 25-hydroxy"],
      "ng/mL", &[("nmol/L", 1.0 / 2.496)], (1.0, 250.0)),
    a("2276-4", &[], "Ferritin", "铁蛋白", &["铁蛋白", "FER", "Ferritin"],
      "ng/mL", &[("ug/L", 1.0)], (0.5, 10000.0)),
    // Urinalysis (dipstick, qualitative).
    urine_qualitative("20454-5", "Urine protein", "尿蛋白", &["尿蛋白", "尿蛋白质", "尿PRO", "PRO", "Urine protein", "Protein, urine", "Urine Protein"]),
    urine_qualitative("25428-4", "Urine glucose", "尿糖", &["尿糖", "尿葡萄糖", "尿GLU", "Urine glucose", "Glucose, urine"]),
];

/// Qualitative results and ranges as reports print them.
pub const QUALITATIVE: &[&str] = &[
    "阴性", "阳性", "弱阳性", "-", "+", "++", "+++", "±", "(-)", "(+)", "negative", "positive", "neg", "pos", "trace",
    "阴性(-)", "阳性(+)",
];

pub fn is_qualitative_text(s: &str) -> bool {
    let k = fold(s).trim().to_lowercase();
    QUALITATIVE.contains(&k.as_str())
}

impl Analyte {
    /// All units this analyte may be printed in, canonical first.
    pub fn units(&self) -> impl Iterator<Item = &str> + '_ {
        std::iter::once(self.unit.as_str()).chain(self.alt_units.iter().map(|(u, _)| u.as_str()))
    }

    /// True for a ratio, which reports print without a unit.
    pub fn unitless(&self) -> bool {
        self.unit == RATIO
    }

    /// Factor converting a value in `unit` to the canonical unit.
    pub fn factor(&self, unit: &str) -> Option<f64> {
        if unit == self.unit {
            return Some(1.0);
        }
        self.alt_units.iter().find(|(u, _)| u == unit).map(|(_, f)| *f)
    }

    pub fn codes(&self) -> impl Iterator<Item = &str> + '_ {
        std::iter::once(self.code.as_str()).chain(self.also.iter().map(String::as_str))
    }

    /// `loinc` or `local`.
    pub fn code_system(&self) -> &'static str {
        code_system(&self.code)
    }

    /// Every name the analyte is matched by: its aliases and display names.
    pub fn names(&self) -> impl Iterator<Item = &str> + '_ {
        self.aliases.iter().map(String::as_str).chain([self.display.as_str()]).chain(self.display_zh.as_deref())
    }

    /// `the built-in analyte 1558-6 (Fasting glucose)`, for messages.
    fn described(&self) -> String {
        match &self.pack {
            None => format!("the built-in analyte {} ({})", self.code, self.display),
            Some(pack) => format!("analyte {} ({}) of pack '{pack}'", self.code, self.display),
        }
    }
}

/// A schema pack that was loaded: what identifies it and its content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PackInfo {
    pub name: String,
    pub version: String,
    /// SHA-256 (hex) of the pack file's bytes.
    pub sha256: String,
    /// Where it was read from. Not part of what a document records: the
    /// same pack in another home is the same pack.
    #[serde(skip)]
    pub file: String,
    #[serde(skip)]
    pub description: Option<String>,
    #[serde(skip)]
    pub analytes: usize,
    #[serde(skip)]
    pub collections: usize,
}

/// The lab dictionary: the built-in analytes plus the loaded schema packs.
/// Names, codes and units are looked up here and nowhere else. It also
/// carries the collections the packs define, for [`crate::collections`].
#[derive(Debug, Clone)]
pub struct Dictionary {
    analytes: Vec<Analyte>,
    /// Every code (an analyte's own and its `also` codes) → analyte.
    codes: HashMap<String, usize>,
    /// [`name_key`] of every name → the analytes printed under it.
    names: HashMap<String, Vec<usize>>,
    /// Units the packs add to the built-in table: [`unit_key`] → spelling.
    units: HashMap<String, String>,
    /// The packs that add analytes, in name order.
    packs: Vec<PackInfo>,
    /// Every pack, in name order.
    all_packs: Vec<PackInfo>,
    /// In pack order, each pack's in file order.
    collections: Vec<Collection>,
}

/// Longest unit a pack may define, in characters.
const MAX_UNIT: usize = 24;

impl Dictionary {
    /// The built-in analytes alone: what a home without packs uses.
    pub fn builtin() -> &'static Dictionary {
        Self::builtin_arc()
    }

    /// [`Dictionary::builtin`] for a holder that shares its dictionary.
    pub fn shared_builtin() -> Arc<Dictionary> {
        Self::builtin_arc().clone()
    }

    fn empty() -> Dictionary {
        Dictionary {
            analytes: Vec::new(),
            codes: HashMap::new(),
            names: HashMap::new(),
            units: HashMap::new(),
            packs: Vec::new(),
            all_packs: Vec::new(),
            collections: Vec::new(),
        }
    }

    fn builtin_arc() -> &'static Arc<Dictionary> {
        static BUILT_IN: OnceLock<Arc<Dictionary>> = OnceLock::new();
        BUILT_IN.get_or_init(|| {
            let mut d = Dictionary::empty();
            for b in BUILTIN {
                d.insert(b.analyte());
            }
            Arc::new(d)
        })
    }

    /// The built-ins plus every pack in `dir` (`*.toml`; a missing directory
    /// is no packs). A pack that does not parse or validate is an error that
    /// names the file and the entry.
    pub fn load(dir: &Path) -> Result<Dictionary> {
        Self::with_packs(packs::read_dir(dir)?)
    }

    /// The built-ins plus `packs`. Packs are applied in name order, so the
    /// result does not depend on what their files are called.
    pub fn with_packs(mut packs: Vec<Pack>) -> Result<Dictionary> {
        let mut d = Self::builtin().clone();
        packs.sort_by(|a, b| a.info.name.cmp(&b.info.name));
        for pair in packs.windows(2) {
            if pair[0].info.name == pair[1].info.name {
                return Err(invalid(format!(
                    "schema pack {}: the pack name '{}' is already used by {}",
                    pair[1].info.file, pair[1].info.name, pair[0].info.file
                )));
            }
        }
        for pack in packs {
            for (i, analyte) in pack.analytes.into_iter().enumerate() {
                let label = format!("analyte {} ({})", i + 1, analyte.code);
                d.add(analyte).map_err(|problem| invalid(format!("schema pack {}: {label}: {problem}", pack.info.file)))?;
            }
            for (i, c) in pack.collections.into_iter().enumerate() {
                if let Some(other) = d.collection(&c.id) {
                    let whose = if other.pack == pack.info.name { "an earlier entry of this pack".into() } else { format!("pack '{}'", other.pack) };
                    return Err(invalid(format!(
                        "schema pack {}: collection {} ({}): the collection '{}' is already defined by {whose}",
                        pack.info.file, i + 1, c.id, c.id
                    )));
                }
                d.collections.push(c);
            }
            if pack.info.analytes > 0 {
                d.packs.push(pack.info.clone());
            }
            d.all_packs.push(pack.info);
        }
        Ok(d)
    }

    pub fn analytes(&self) -> &[Analyte] {
        &self.analytes
    }

    /// The loaded packs that add analytes, in name order: what a report was
    /// read with. A pack that holds only collections is not one of them.
    pub fn packs(&self) -> &[PackInfo] {
        &self.packs
    }

    /// Every loaded pack, in name order.
    pub fn all_packs(&self) -> &[PackInfo] {
        &self.all_packs
    }

    /// The kinds of record the packs define.
    pub fn collections(&self) -> &[Collection] {
        &self.collections
    }

    pub fn collection(&self, id: &str) -> Option<&Collection> {
        self.collections.iter().find(|c| c.id == id)
    }

    /// A short, stable name for the collections (`formats.9b1f03c4d2aa`), or
    /// `None` without any. It follows what they say, not which pack or file
    /// they are in, and is what makes records be derived again.
    pub fn collections_signature(&self) -> Option<String> {
        if self.collections.is_empty() {
            return None;
        }
        let mut sorted: Vec<&Collection> = self.collections.iter().collect();
        sorted.sort_by(|a, b| a.id.cmp(&b.id));
        let text = serde_json::to_string(&sorted).expect("collections serialize");
        Some(format!("formats.{}", &sha256_hex(text.as_bytes())[..12]))
    }

    /// A short, stable name for the set of packs that add analytes
    /// (`packs.3f2a9c1d5e6b`), or `None` without any. It changes when such a
    /// pack is added, removed or edited, and is what makes extraction run
    /// again then. Packs that hold only collections do not count: see
    /// [`Dictionary::collections_signature`].
    pub fn signature(&self) -> Option<String> {
        if self.packs.is_empty() {
            return None;
        }
        let mut text = String::new();
        for p in &self.packs {
            text.push_str(&format!("{}\0{}\0{}\n", p.name, p.version, p.sha256));
        }
        Some(format!("packs.{}", &sha256_hex(text.as_bytes())[..12]))
    }

    fn insert(&mut self, analyte: Analyte) {
        let i = self.analytes.len();
        for code in analyte.codes() {
            self.codes.insert(code.to_string(), i);
        }
        for name in analyte.names() {
            let entry = self.names.entry(name_key(name)).or_default();
            if !entry.contains(&i) {
                entry.push(i);
            }
        }
        self.analytes.push(analyte);
    }

    /// Adds a pack's analyte after checking it against everything already
    /// here. A clash with a built-in or another pack is an error, never an
    /// override. Returns what is wrong, for the caller to put a file name on.
    fn add(&mut self, mut analyte: Analyte) -> Result<(), String> {
        if !analyte.qualitative {
            analyte.unit = self.pack_unit(&analyte.unit)?;
            let mut seen = vec![analyte.unit.clone()];
            for (unit, factor) in &mut analyte.alt_units {
                if !(factor.is_finite() && *factor > 0.0) {
                    return Err(format!("the factor for '{unit}' must be a positive number, not {factor}"));
                }
                *unit = self.pack_unit(unit)?;
                if seen.contains(unit) {
                    return Err(format!("unit '{unit}' is listed twice"));
                }
                seen.push(unit.clone());
            }
        }
        let mut own: Vec<&str> = Vec::new();
        for code in analyte.codes() {
            if let Some(other) = self.by_code(code) {
                return Err(format!("code {code} is already {}", other.described()));
            }
            if own.contains(&code) {
                return Err(format!("code {code} is listed twice"));
            }
            own.push(code);
        }
        for name in analyte.names() {
            let same_specimen = |i: &&usize| self.analytes[**i].urine == analyte.urine;
            if let Some(other) = self.names.get(&name_key(name)).and_then(|found| found.iter().find(same_specimen)) {
                return Err(format!("the name '{name}' already means {}", self.analytes[*other].described()));
            }
        }
        self.insert(analyte);
        Ok(())
    }

    /// A unit as a pack writes it, in the spelling stored with results: the
    /// UCUM form of a unit the engine knows, otherwise the pack's own
    /// spelling, which the dictionary then also reads from reports.
    fn pack_unit(&mut self, written: &str) -> Result<String, String> {
        let w = written.trim();
        if let Some(known) = builtin_unit(&unit_key(w)) {
            return Ok(known.to_string());
        }
        let key = unit_key(w);
        let readable = !w.is_empty()
            && w.chars().count() <= MAX_UNIT
            && !w.chars().any(|c| c.is_whitespace() || c.is_control())
            && w.chars().any(|c| c.is_alphabetic() || c == '%')
            && !key.is_empty();
        if !readable {
            return Err(format!("'{written}' cannot be a unit: use 1 to {MAX_UNIT} characters without spaces, with at least one letter or %"));
        }
        // A unit must not read as something else a row can hold.
        if parse_number(w).is_some() || is_qualitative_text(w) || is_flag(w) || parse_range(w).is_some() {
            return Err(format!("'{written}' cannot be a unit: it reads as a value, a flag or a range"));
        }
        match self.units.get(&key) {
            Some(spelling) if spelling == w => {}
            Some(spelling) => return Err(format!("unit '{w}' is written '{spelling}' by an earlier entry; use one spelling")),
            None => {
                self.units.insert(key, w.to_string());
            }
        }
        Ok(w.to_string())
    }

    /// The analyte a code means: its own code or one of its `also` codes.
    pub fn by_code(&self, code: &str) -> Option<&Analyte> {
        self.codes.get(code.trim()).map(|i| &self.analytes[*i])
    }
}

/// LOINC codes carry a mod-10 (Luhn) check digit: `13457-7`.
pub fn loinc_is_valid(code: &str) -> bool {
    let Some((body, check)) = code.trim().split_once('-') else { return false };
    if body.is_empty() || body.len() > 7 || check.len() != 1 || !body.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let Some(check) = check.chars().next().and_then(|c| c.to_digit(10)) else { return false };
    let sum: u32 = body
        .bytes()
        .rev()
        .enumerate()
        .map(|(i, b)| {
            let d = u32::from(b - b'0');
            if i % 2 == 0 {
                let x = d * 2;
                x / 10 + x % 10
            } else {
                d
            }
        })
        .sum();
    (10 - sum % 10) % 10 == check
}

/// Full-width ASCII to ASCII, typographic dashes to `-`, and the ideographic
/// space to a space; everything else unchanged.
pub fn fold(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            '\u{3000}' => ' ',
            '–' | '—' | '−' | '‒' | '―' => '-',
            '〜' => '~',
            _ => c,
        })
        .collect()
}

/// Matching key for printed names: folded, lowercase, without spaces and
/// punctuation; γ and its OCR look-alikes collapse to `y`. `#` stays: it
/// tells a count (`NEUT#`) from a percentage (`NEUT%`).
pub fn name_key(s: &str) -> String {
    fold(s)
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            'γ' => Some('y'),
            c if c.is_whitespace() => None,
            '-' | '_' | '·' | '・' | '.' | ',' | ':' | ';' | '(' | ')' | '[' | ']' | '【' | '】' | '/' | '%' | '*'
            | '\'' | '"' | '、' | '，' | '。' | '：' => None,
            c => Some(c),
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameMatch {
    /// The printed name (or its abbreviation) is a known alias.
    Exact,
    /// One character off a known alias, typically an OCR slip.
    Fuzzy,
}

impl Dictionary {
    fn lookup(&self, key: &str, urine: bool) -> Option<&Analyte> {
        let found = self.names.get(key)?;
        found.iter().find(|i| self.analytes[**i].urine == urine).or(found.first()).map(|i| &self.analytes[*i])
    }

    /// Maps a printed analyte name to an analyte. `urine` is true inside a
    /// urinalysis section, where `葡萄糖 GLU` means urine glucose.
    pub fn match_name(&self, printed: &str, urine: bool) -> Option<(&Analyte, NameMatch)> {
        let folded = fold(printed);
        let (outside, inside) = split_parens(&folded);
        let mut keys = vec![name_key(&folded), name_key(&outside)];
        keys.extend(inside.iter().map(|s| name_key(s)));
        keys.retain(|k| !k.is_empty());

        if urine {
            for k in &keys {
                for prefix in ["尿", "urine"] {
                    if let Some(a) = self.lookup(&format!("{prefix}{k}"), true) {
                        return Some((a, NameMatch::Exact));
                    }
                }
            }
        }
        for k in &keys {
            if let Some(a) = self.lookup(k, urine) {
                if a.urine && !urine && !k.starts_with('尿') && !k.starts_with("urine") {
                    continue;
                }
                return Some((a, NameMatch::Exact));
            }
        }
        // One edit away from exactly one alias: an OCR slip in a long name.
        for k in keys.iter().take(2) {
            if !fuzzy_candidate(k) {
                continue;
            }
            let first = k.chars().next();
            let short = k.chars().count() == 4;
            let mut best: Vec<usize> = Vec::new();
            for (alias, analytes) in &self.names {
                if alias.chars().count() >= 4 && (!short || alias.chars().next() == first) && edit_distance_at_most_one(k, alias) {
                    for i in analytes {
                        if !best.contains(i) {
                            best.push(*i);
                        }
                    }
                }
            }
            if best.len() == 1 && (urine || !self.analytes[best[0]].urine) {
                return Some((&self.analytes[best[0]], NameMatch::Fuzzy));
            }
        }
        None
    }

    /// Resolves `LOINC:13457-7`, `13457-7`, a pack's `local:` code, `LDL-C`
    /// or `低密度脂蛋白胆固醇`.
    pub fn resolve(&self, input: &str) -> Option<&Analyte> {
        let t = input.trim();
        let code = t.strip_prefix("LOINC:").or_else(|| t.strip_prefix("loinc:")).unwrap_or(t);
        self.by_code(code)
            .or_else(|| self.match_name(t, false).map(|(a, _)| a))
            .or_else(|| self.match_name(t, true).map(|(a, _)| a))
    }

    /// A printed unit in the spelling results are stored with: UCUM for the
    /// units the engine knows, tolerating the usual print and OCR variants
    /// (`×10⁹/L`, `x109/L`, `μmol/L`, `mmoI/L`), or a pack's own spelling
    /// for a unit it added. `None` when unrecognized.
    pub fn normalize_unit(&self, printed: &str) -> Option<&str> {
        let key = unit_key(printed);
        builtin_unit(&key).or_else(|| self.units.get(&key).map(String::as_str))
    }

    /// A value printed with its unit and no space, as phone apps do:
    /// `3.86mmol/l` → (`3.86`, `mmol/l`). `None` unless what follows the number is
    /// a known unit, so `109/L` (10⁹/L without its superscript) stays a unit.
    pub fn split_number_unit(&self, s: &str) -> Option<(PrintedNumber, String)> {
        let t = fold(s);
        let t = t.trim();
        let end = t.char_indices().find(|(_, c)| !(c.is_ascii_digit() || matches!(c, '.' | ','))).map(|(i, _)| i)?;
        let (number, unit) = (&t[..end], t[end..].trim());
        let number = printed_number(number)?;
        self.normalize_unit(unit)?;
        Some((number, unit.to_string()))
    }

    /// Keeps the index in step with the dictionary: in the `codes` table
    /// every analyte is there and one a removed pack defined is not, and each
    /// collection has its view.
    pub fn seed(&self, conn: &Connection) -> Result<()> {
        let tx = conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO codes (code, code_system, display, display_zh, category_id, unit, aggregation, minmax, notable)
                 VALUES (?1, ?2, ?3, ?4, 'labs', ?5, 'mean', 0, 0)
                 ON CONFLICT(code) DO UPDATE SET code_system = excluded.code_system, display = excluded.display,
                   display_zh = excluded.display_zh, category_id = 'labs', unit = excluded.unit",
            )?;
            for an in &self.analytes {
                stmt.execute(params![an.code, an.code_system(), an.display, an.display_zh, an.unit])?;
            }
        }
        let known: Vec<&str> = self.analytes.iter().map(|a| a.code.as_str()).collect();
        tx.execute(
            "DELETE FROM codes WHERE category_id = 'labs' AND code NOT IN (SELECT value FROM json_each(?1))",
            [serde_json::to_string(&known)?],
        )?;
        collections::sync_views(&tx, &self.collections)?;
        tx.commit()?;
        Ok(())
    }
}

/// Whether a name key is long enough to be matched one edit away. In an
/// abbreviation a single letter is the whole difference between two analytes
/// (`DBIL`/`TBIL`, `VLDL-C`/`LDL-C`), so Latin keys need six characters. A
/// four-character Chinese name must keep its first character, which is the
/// part that tells 总胆红素 from 尿胆红素; 血糖 never becomes 尿糖.
fn fuzzy_candidate(key: &str) -> bool {
    let n = key.chars().count();
    if key.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c)) {
        n >= 4
    } else {
        n >= 6
    }
}

/// `低密度脂蛋白胆固醇(LDL-C)` → (`低密度脂蛋白胆固醇`, [`LDL-C`]).
fn split_parens(s: &str) -> (String, Vec<String>) {
    let mut outside = String::new();
    let mut inside = Vec::new();
    let mut depth = 0;
    let mut cur = String::new();
    for c in s.chars() {
        match c {
            '(' | '（' | '[' => {
                depth += 1;
                if depth == 1 {
                    cur.clear();
                    continue;
                }
            }
            ')' | '）' | ']' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    inside.push(cur.trim().to_string());
                    continue;
                }
            }
            _ => {}
        }
        if depth > 0 {
            cur.push(c);
        } else {
            outside.push(c);
        }
    }
    (outside.trim().to_string(), inside)
}

fn edit_distance_at_most_one(a: &str, b: &str) -> bool {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let (mut i, mut j, mut edits) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            i += 1;
            j += 1;
            continue;
        }
        edits += 1;
        if edits > 1 {
            return false;
        }
        match a.len().cmp(&b.len()) {
            std::cmp::Ordering::Greater => i += 1,
            std::cmp::Ordering::Less => j += 1,
            std::cmp::Ordering::Equal => {
                i += 1;
                j += 1;
            }
        }
    }
    edits + (a.len() - i) + (b.len() - j) <= 1
}

/// The matching key of a printed unit: folded, lowercase, without spaces,
/// with the usual print and OCR variants undone (`×10⁹/L`, `x109/L`,
/// `μmol/L`, `mmoI/L`).
fn unit_key(printed: &str) -> String {
    // `UL` is how OCR reads `U/L`; checked before lowercasing, since `uL` is a volume.
    if fold(printed).trim() == "UL" {
        return "u/l".into();
    }
    let mut k: String = fold(printed)
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            'μ' | 'µ' => 'u',
            '⁰' => '0',
            '¹' => '1',
            '²' => '2',
            '³' => '3',
            '⁶' => '6',
            '⁹' => '9',
            '㎡' => '2',
            c => c,
        })
        .collect::<String>()
        .to_lowercase();
    for prefix in ["×", "x", "*"] {
        if let Some(rest) = k.strip_prefix(prefix) {
            if rest.starts_with("10") {
                k = rest.to_string();
            }
        }
    }
    // Print variants and unambiguous OCR confusions (`wmol/L` for `μmol/L`).
    for (from, to) in [
        ("10^", "10*"), ("10e", "10*"), ("10°", "10*9"), ("moi/", "mol/"), ("mo1/", "mol/"), ("m0l/", "mol/"),
        ("wmol/", "umol/"), ("mlu/", "miu/"), ("ulu/", "uiu/"), ("1.73mz", "1.73m2"),
    ] {
        k = k.replace(from, to);
    }
    if matches!(k.as_str(), "uil" | "u1l" | "u/i" | "ul/l") {
        k = "u/l".into();
    }
    if k.ends_with("/1") {
        k.replace_range(k.len() - 1.., "l");
    }
    // Superscripts lost in OCR: 10⁹/L read as 109/L.
    for (from, to) in [
        ("109/l", "10*9/l"), ("1019/l", "10*9/l"), ("1012/l", "10*12/l"), ("103/ul", "10*3/ul"), ("106/ul", "10*6/ul"),
    ] {
        if k == from {
            k = to.to_string();
        }
    }
    k
}

/// The UCUM unit the engine knows under a [`unit_key`].
fn builtin_unit(key: &str) -> Option<&'static str> {
    Some(match key {
        "mmol/l" => "mmol/L",
        "umol/l" => "umol/L",
        "nmol/l" => "nmol/L",
        "pmol/l" => "pmol/L",
        "mmol/mol" => "mmol/mol",
        "g/l" => "g/L",
        "g/dl" => "g/dL",
        "mg/dl" => "mg/dL",
        "mg/l" => "mg/L",
        "ug/l" => "ug/L",
        "ng/ml" => "ng/mL",
        "pg/ml" => "pg/mL",
        "{ratio}" => RATIO,
        "u/ml" => "U/mL",
        "ng/dl" => "ng/dL",
        "u/l" | "iu/l" => "U/L",
        "10*9/l" => "10*9/L",
        "10*12/l" => "10*12/L",
        "10*3/ul" => "10*3/uL",
        "10*6/ul" => "10*6/uL",
        "%" => "%",
        "fl" => "fL",
        "pg" => "pg",
        "l/l" => "L/L",
        "miu/l" | "m[iu]/l" => "m[IU]/L",
        "uiu/ml" | "u[iu]/ml" => "u[IU]/mL",
        "ml/min/1.73m2" | "ml/min/1.73m^2" | "ml/min/{1.73_m2}" | "ml/min/1.73" => "mL/min/{1.73_m2}",
        _ => return None,
    })
}

/// A number as printed: decimal commas (`5,20`) and thousands separators
/// (`1,200`) are both handled.
pub fn parse_number(s: &str) -> Option<f64> {
    let t: String = fold(s).trim().chars().filter(|c| !c.is_whitespace()).collect();
    if t.is_empty() || !t.chars().next().is_some_and(|c| c.is_ascii_digit() || c == '.') {
        return None;
    }
    let t = match t.split_once(',') {
        Some((int, frac)) if !frac.contains(',') && frac.len() <= 2 && !int.contains('.') => format!("{int}.{frac}"),
        Some(_) if t.split(',').skip(1).all(|g| g.len() == 3) => t.replace(',', ""),
        Some(_) => return None,
        None => t,
    };
    if !t.chars().all(|c| c.is_ascii_digit() || c == '.') || t.matches('.').count() > 1 {
        return None;
    }
    t.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// A number and the text it was printed as, which the number alone cannot
/// give back: `4.20` and `4.2` are one value printed by two labs.
#[derive(Debug, Clone, PartialEq)]
pub struct PrintedNumber {
    pub value: f64,
    /// The digits and separators as printed (`4.20`, `5,20`, `1,200`), folded
    /// and without spaces.
    pub text: String,
}

/// [`parse_number`], keeping the text.
pub fn printed_number(s: &str) -> Option<PrintedNumber> {
    let value = parse_number(s)?;
    Some(PrintedNumber { value, text: fold(s).chars().filter(|c| !c.is_whitespace()).collect() })
}

/// Whether `printed` is how this result was printed: a number that reads as
/// `value`, or the words themselves. Once a person has changed the value it
/// no longer is. The value may have been through JSON since it was read,
/// which can change its last bit but never a printed digit.
pub fn is_printed_as(printed: &str, value: Option<f64>, value_text: Option<&str>) -> bool {
    match value {
        Some(v) => parse_number(printed).is_some_and(|p| (p - v).abs() <= 4.0 * f64::EPSILON * v.abs()),
        None => value_text == Some(printed),
    }
}

/// A reference range as printed.
#[derive(Debug, Clone, PartialEq)]
pub struct RefRange {
    pub low: Option<f64>,
    pub high: Option<f64>,
    pub text: String,
}

/// `(3.50-9.50)` → `3.50-9.50`: the text inside one pair of enclosing
/// parentheses, or the text itself.
pub fn strip_parens(s: &str) -> &str {
    let t = s.trim();
    t.strip_prefix('(').and_then(|r| r.strip_suffix(')')).filter(|r| !r.is_empty()).map_or(t, str::trim)
}

pub fn parse_range(s: &str) -> Option<RefRange> {
    let folded = fold(s);
    let mut text = strip_parens(&folded).to_string();
    let mut t: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if t.is_empty() {
        return None;
    }
    // `1.20-2.40-`: a range followed by the dash that stands for "no unit".
    let unitless = t
        .strip_suffix('-')
        .filter(|r| r.contains(['-', '~']) && r.ends_with(|c: char| c.is_ascii_digit()))
        .map(str::to_string);
    if let Some(rest) = unitless {
        t = rest;
        text = text.trim_end().trim_end_matches('-').trim_end().to_string();
    }
    if is_qualitative_text(&t) {
        return Some(RefRange { low: None, high: None, text });
    }
    // `3.5--9.5`: some reports print the dash of a range twice.
    if let Some((lo, hi)) = t.split_once("--") {
        if lo.ends_with(|c: char| c.is_ascii_digit()) && hi.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
            t = format!("{lo}-{hi}");
        }
    }
    for (prefix, upper) in [("<=", true), ("≤", true), ("≦", true), ("<", true), (">=", false), ("≥", false), ("≧", false), (">", false)] {
        if let Some(rest) = t.strip_prefix(prefix) {
            let v = parse_number(rest)?;
            return Some(if upper {
                RefRange { low: None, high: Some(v), text }
            } else {
                RefRange { low: Some(v), high: None, text }
            });
        }
    }
    let split = t.char_indices().skip(1).find(|(_, c)| matches!(c, '-' | '~'))?;
    let (lo, hi) = (&t[..split.0], &t[split.0 + split.1.len_utf8()..]);
    let (lo, hi) = (parse_number(lo)?, parse_number(hi)?);
    (lo <= hi).then_some(RefRange { low: Some(lo), high: Some(hi), text })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    High,
    Low,
}

/// What a printed flag says, if it says a direction (`↑`, `H`, `偏高`, …).
pub fn flag_direction(flag: &str) -> Option<Direction> {
    match strip_parens(&fold(flag)) {
        "↑" | "↑↑" | "H" | "HH" | "h" | "高" | "偏高" => Some(Direction::High),
        "↓" | "↓↓" | "L" | "LL" | "l" | "低" | "偏低" => Some(Direction::Low),
        _ => None,
    }
}

pub fn is_flag(s: &str) -> bool {
    flag_direction(s).is_some() || matches!(fold(s).trim(), "*" | "A" | "!")
}

/// Where a value falls against the printed range (bounds inclusive).
pub fn against_range(value: f64, low: Option<f64>, high: Option<f64>) -> Option<Direction> {
    if high.is_some_and(|h| value > h) {
        Some(Direction::High)
    } else if low.is_some_and(|l| value < l) {
        Some(Direction::Low)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn normalize_unit(printed: &str) -> Option<&'static str> {
        Dictionary::builtin().normalize_unit(printed)
    }

    #[test]
    fn every_code_has_a_valid_check_digit() {
        for an in Dictionary::builtin().analytes() {
            for code in an.codes() {
                assert!(loinc_is_valid(code), "{code} ({})", an.display);
            }
            assert!(an.qualitative || normalize_unit(&an.unit) == Some(an.unit.as_str()), "{}", an.unit);
        }
        assert!(!loinc_is_valid("13457-8"));
        assert!(!loinc_is_valid("abc"));
    }

    /// The built-in table passes the checks a schema pack is held to: the
    /// same code that refuses a bad pack accepts every built-in entry.
    #[test]
    fn the_built_ins_pass_the_checks_packs_are_held_to() {
        let mut d = Dictionary::empty();
        for b in BUILTIN {
            let analyte = b.analyte();
            for code in analyte.codes() {
                packs::check_code(code).unwrap();
            }
            d.add(analyte).unwrap_or_else(|problem| panic!("{}: {problem}", b.loinc));
        }
        assert!(d.units.is_empty(), "every built-in unit is in the engine's own table: {:?}", d.units);
        assert_eq!(d.analytes, Dictionary::builtin().analytes);
        assert_eq!(BUILTIN.len(), 54);
    }

    #[test]
    fn printed_names_map_to_analytes() {
        let d = Dictionary::builtin();
        let code = |s: &str, urine| d.match_name(s, urine).map(|(a, m)| (a.code.as_str(), m));
        assert_eq!(code("低密度脂蛋白胆固醇(LDL-C)", false), Some(("13457-7", NameMatch::Exact)));
        assert_eq!(code("LDL Cholesterol", false), Some(("13457-7", NameMatch::Exact)));
        assert_eq!(code("Y-谷氮酰转移酶（GGT）", false), Some(("2324-2", NameMatch::Exact)));
        assert_eq!(code("y-谷氨酰转移酶", false), Some(("2324-2", NameMatch::Exact)));
        assert_eq!(code("低密度脂蛋白胆固酵", false), Some(("13457-7", NameMatch::Fuzzy)));
        assert_eq!(code("葡萄糖(GLU)", false), Some(("1558-6", NameMatch::Exact)));
        assert_eq!(code("葡萄糖(GLU)", true), Some(("25428-4", NameMatch::Exact)));
        assert_eq!(code("尿蛋白(PRO)", false), Some(("20454-5", NameMatch::Exact)));
        assert_eq!(code("血糖", false), Some(("1558-6", NameMatch::Exact)));
        assert_eq!(code("年龄", false), None);
        // One letter apart is another analyte, not an OCR slip.
        assert_eq!(code("DBIL", false), Some(("1968-7", NameMatch::Exact)));
        assert_eq!(code("IBIL", false), Some(("1971-1", NameMatch::Exact)));
        assert_eq!(code("VLDL-C", false), None);
        assert_eq!(code("尿胆红素", false), None);
        assert_eq!(code("总胆红索", false), Some(("1975-2", NameMatch::Fuzzy)));
        // A count and a percentage differ only in `#` and `%`.
        assert_eq!(code("NEUT#", false), Some(("751-8", NameMatch::Exact)));
        assert_eq!(code("NEUT%", false), Some(("770-8", NameMatch::Exact)));
        assert_eq!(code("白蛋白/球蛋白比值", false), Some(("1759-0", NameMatch::Exact)));
        assert_eq!(d.resolve("LOINC:22748-8").unwrap().code, "13457-7");
    }

    #[test]
    fn units_numbers_and_ranges() {
        assert_eq!(normalize_unit("×10⁹/L"), Some("10*9/L"));
        assert_eq!(normalize_unit("x109/L"), Some("10*9/L"));
        assert_eq!(normalize_unit("x10°/L"), Some("10*9/L"));
        assert_eq!(normalize_unit("×10¹²/L"), Some("10*12/L"));
        assert_eq!(normalize_unit("μmol/L"), Some("umol/L"));
        assert_eq!(normalize_unit("mmoI/L"), Some("mmol/L"));
        assert_eq!(normalize_unit("wmol/L"), Some("umol/L"));
        assert_eq!(normalize_unit("mlU/L"), Some("m[IU]/L"));
        assert_eq!(normalize_unit("UIL"), Some("U/L"));
        assert_eq!(normalize_unit("UL"), Some("U/L"));
        assert_eq!(normalize_unit("uL"), None);
        assert_eq!(normalize_unit("x1019/L"), Some("10*9/L"));
        assert_eq!(normalize_unit("mL/min/1.73mz"), Some("mL/min/{1.73_m2}"));
        assert_eq!(normalize_unit("mL/min/1.73m²"), Some("mL/min/{1.73_m2}"));
        assert_eq!(normalize_unit("岁"), None);
        assert_eq!(parse_number("5,20"), Some(5.2));
        assert_eq!(parse_number("1,200"), Some(1200.0));
        assert_eq!(parse_number("3.6O"), None);
        for (printed, value, text) in [("4.20", 4.2, "4.20"), (" ５.１０ ", 5.1, "5.10"), ("5,20", 5.2, "5,20"), ("1,200", 1200.0, "1,200"), ("1 200", 1200.0, "1200")] {
            assert_eq!(printed_number(printed), Some(PrintedNumber { value, text: text.into() }));
            assert!(is_printed_as(text, Some(value), None));
        }
        assert!(!is_printed_as("4.20", Some(4.21), None) && !is_printed_as("4.20", None, Some("4.2")) && !is_printed_as("<4.20", Some(4.2), None));
        assert!(is_printed_as("阴性", None, Some("阴性")) && !is_printed_as("阴性", None, None));
        // One bit off is JSON's doing; the next printed digit is a correction.
        assert!(is_printed_as("1.66308243727598", Some(f64::from_bits(1.66308243727598_f64.to_bits() + 1)), None));
        assert!(!is_printed_as("1.66308243727598", Some(1.66308243727599), None));
        assert_eq!(parse_range("＜5,20").unwrap().high, Some(5.2));
        assert_eq!(parse_range("3.5-9.5").map(|r| (r.low, r.high)), Some((Some(3.5), Some(9.5))));
        assert_eq!(parse_range("0~3.40").map(|r| (r.low, r.high)), Some((Some(0.0), Some(3.4))));
        assert_eq!(parse_range("≥ 90").map(|r| r.low), Some(Some(90.0)));
        assert!(parse_range("阴性").is_some_and(|r| r.low.is_none() && r.high.is_none()));
        assert!(parse_range("2024-06-12").is_none());
        // As clinics print them: in parentheses, or with a dash for "no unit".
        assert_eq!(parse_range("(3.50-9.50)").map(|r| (r.low, r.high, r.text)), Some((Some(3.5), Some(9.5), "3.50-9.50".into())));
        assert_eq!(parse_range("(>1.00)").map(|r| (r.low, r.high)), Some((Some(1.0), None)));
        assert_eq!(parse_range("1.20-2.40-").map(|r| (r.low, r.high, r.text)), Some((Some(1.2), Some(2.4), "1.20-2.40".into())));
        assert!(parse_range("(阴性（-）)").is_some_and(|r| r.low.is_none() && r.text == "阴性(-)"));
        assert_eq!(flag_direction("(H)"), Some(Direction::High));
        let printed = |value, text: &str, unit: &str| Some((PrintedNumber { value, text: text.into() }, unit.to_string()));
        assert_eq!(Dictionary::builtin().split_number_unit("3.86mmol/l"), printed(3.86, "3.86", "mmol/l"));
        assert_eq!(Dictionary::builtin().split_number_unit("21.60U/L"), printed(21.6, "21.60", "U/L"));
        assert_eq!(Dictionary::builtin().split_number_unit("109/L"), None);
        assert_eq!(normalize_unit("pg/mL"), Some("pg/mL"));
        assert_eq!(flag_direction("↑"), Some(Direction::High));
        assert_eq!(against_range(3.6, Some(0.0), Some(3.4)), Some(Direction::High));
    }
}
