//! Schema packs: data files that teach the lab dictionary new analytes, and
//! the index new kinds of record, without a rebuild.
//!
//! A pack is a TOML file in `<home>/schema/`. It holds `[[analyte]]` entries,
//! `[[collection]]` entries ([`crate::collections`]), or both:
//!
//! ```toml
//! name = "hormones"
//! version = "1.0.0"
//!
//! [[analyte]]
//! code = "2986-8"                      # LOINC, or local:<slug>
//! display = "Testosterone"
//! display_zh = "睾酮"
//! aliases = ["睾酮", "TESTO"]           # as reports print it
//! unit = "nmol/L"                      # results are stored in this unit
//! other_units = { "ng/dL" = 0.0347 }   # value × factor = value in `unit`
//! plausible = [0.1, 150]               # optional, in `unit`
//!
//! [[collection]]
//! id = "book"                          # records are read as `v_c_book`
//! display = "Book"
//! category = "culture"
//! key = ["isbn"]                       # optional: what identifies a record
//! time = "finished_on"                 # optional: when it happened
//! title = "name"
//!
//! [[collection.field]]
//! id = "name"
//! type = "text"                        # integer, number, money, date, datetime, boolean
//! display = "Title"
//! required = true
//! ```
//!
//! A pack is read as data and nothing else: it has no expressions, no
//! includes and no code, and unknown keys are an error rather than ignored.
//! Its names are checked on load ([`Pack::parse`] for one entry at a time,
//! [`super::Dictionary::with_packs`] against the built-ins and the other
//! packs) with the checks the built-in table is tested with, and a pack that
//! fails any of them stops the run with a message naming the file and the
//! entry. `examples/schema/` has a commented example.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use serde::Deserialize;

use super::{loinc_is_valid, name_key, Analyte, PackInfo, LOCAL_PREFIX};
use crate::collections::{Collection, CollectionEntry, MAX_COLLECTIONS};
use crate::crypto::sha256_hex;
use crate::error::invalid;

/// The pack format this build reads (`format = 1`, the default).
pub const FORMAT: u32 = 1;
/// Largest pack file read.
pub const MAX_BYTES: usize = 1 << 20;
/// Longest printed name the extractor reads as a lab row's name; a longer
/// alias could never match.
pub const MAX_ALIAS: usize = 48;
/// Longest display name.
pub const MAX_DISPLAY: usize = 80;
/// Longest slug after `local:`.
pub const MAX_SLUG: usize = 48;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    format: Option<u32>,
    name: String,
    version: String,
    description: Option<String>,
    #[serde(default, rename = "analyte")]
    analytes: Vec<Entry>,
    #[serde(default, rename = "collection")]
    collections: Vec<CollectionEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    code: String,
    #[serde(default)]
    also: Vec<String>,
    display: String,
    display_zh: Option<String>,
    #[serde(default)]
    aliases: Vec<String>,
    unit: Option<String>,
    #[serde(default)]
    other_units: BTreeMap<String, f64>,
    plausible: Option<(f64, f64)>,
    #[serde(default)]
    qualitative: bool,
    specimen: Option<String>,
}

/// One parsed pack: its identity, its analytes and its collections, each
/// valid on its own. Whether they fit the rest of the dictionary is decided
/// when it is built.
#[derive(Debug, Clone)]
pub struct Pack {
    pub info: PackInfo,
    pub analytes: Vec<Analyte>,
    pub collections: Vec<Collection>,
}

impl Pack {
    /// Parses a pack from its bytes; `file` names it in messages.
    pub fn parse(file: &str, bytes: &[u8]) -> Result<Pack> {
        let fail = |problem: String| invalid(format!("schema pack {file}: {problem}"));
        if bytes.len() > MAX_BYTES {
            return Err(fail(format!("larger than {} KiB", MAX_BYTES >> 10)));
        }
        let text = std::str::from_utf8(bytes).map_err(|_| fail("not UTF-8 text".into()))?;
        let parsed: File = toml::from_str(text).map_err(|e| fail(e.to_string().trim_end().to_string()))?;
        if parsed.format.is_some_and(|f| f != FORMAT) {
            return Err(fail(format!("format {} is not supported by this build (it reads format {FORMAT})", parsed.format.unwrap_or_default())));
        }
        let name = parsed.name.trim().to_string();
        if !is_slug(&name, 40) {
            return Err(fail(format!("name '{}' must be 1 to 40 of a-z, 0-9, '.', '_' and '-', starting with a letter or digit", parsed.name)));
        }
        let version = parsed.version.trim().to_string();
        if version.is_empty() || version.chars().count() > 40 || version.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(fail(format!("version '{}' must be 1 to 40 characters without spaces", parsed.version)));
        }
        let mut analytes = Vec::with_capacity(parsed.analytes.len());
        for (i, entry) in parsed.analytes.into_iter().enumerate() {
            let label = format!("analyte {} ({})", i + 1, entry.code.trim());
            analytes.push(entry.check(&name).map_err(|problem| fail(format!("{label}: {problem}")))?);
        }
        if parsed.collections.len() > MAX_COLLECTIONS {
            return Err(fail(format!("defines {} collections; at most {MAX_COLLECTIONS} are allowed", parsed.collections.len())));
        }
        let mut collections = Vec::with_capacity(parsed.collections.len());
        for (i, entry) in parsed.collections.into_iter().enumerate() {
            let label = format!("collection {} ({})", i + 1, entry.id);
            collections.push(entry.check(&name).map_err(|problem| fail(format!("{label}: {problem}")))?);
        }
        let info = PackInfo {
            name,
            version,
            sha256: sha256_hex(bytes),
            file: file.to_string(),
            description: parsed.description.map(|d| d.trim().to_string()).filter(|d| !d.is_empty()),
            analytes: analytes.len(),
            collections: collections.len(),
        };
        Ok(Pack { info, analytes, collections })
    }

    pub fn read(path: &Path) -> Result<Pack> {
        let bytes = std::fs::read(path).with_context(|| format!("reading schema pack {}", path.display()))?;
        Self::parse(&path.display().to_string(), &bytes)
    }
}

/// Every pack in `dir`: its `*.toml` files, not hidden ones and not those in
/// subdirectories. A directory that does not exist holds no packs.
pub fn read_dir(dir: &Path) -> Result<Vec<Pack>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("reading schema packs in {}", dir.display())),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let path = entry.with_context(|| format!("reading schema packs in {}", dir.display()))?.path();
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if name.ends_with(".toml") && !name.starts_with('.') && path.is_file() {
            paths.push(path);
        }
    }
    paths.sort();
    paths.iter().map(|p| Pack::read(p)).collect()
}

/// Checks the text of a pack that is not in `dir` yet, as it would load there
/// as `<pack name>.toml` (`info.file` of the result): on its own, and against
/// the built-ins and the other packs. A file of that name counts as replaced.
/// Writes nothing.
pub fn check_candidate(dir: &Path, text: &str) -> Result<PackInfo> {
    let mut candidate = Pack::parse("(proposed)", text.as_bytes())?;
    candidate.info.file = format!("{}.toml", candidate.info.name);
    let info = candidate.info.clone();
    let target = dir.join(&info.file);
    let mut packs = read_dir(dir)?;
    packs.retain(|p| Path::new(&p.info.file) != target);
    packs.push(candidate);
    super::Dictionary::with_packs(packs)?;
    Ok(info)
}

fn is_slug(s: &str, max: usize) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && s.len() <= max
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
}

/// A LOINC code with a correct check digit, or `local:<slug>`.
pub fn check_code(code: &str) -> Result<(), String> {
    match code.strip_prefix(LOCAL_PREFIX) {
        Some(slug) if is_slug(slug, MAX_SLUG) => Ok(()),
        Some(_) => Err(format!(
            "'{code}' is not a local code: after `local:` use 1 to {MAX_SLUG} of a-z, 0-9, '.', '_' and '-', starting with a letter or digit"
        )),
        None if loinc_is_valid(code) => Ok(()),
        None => Err(format!("'{code}' is neither a LOINC code with a correct check digit (like 13457-7) nor a `local:<slug>` code")),
    }
}

/// One line of text a person would print: not empty, not too long, and
/// nothing that is not text.
fn check_text(what: &str, text: &str, max: usize) -> Result<(), String> {
    if text.is_empty() {
        return Err(format!("{what} is empty"));
    }
    if text.chars().count() > max {
        return Err(format!("{what} '{text}' is longer than {max} characters"));
    }
    if text.chars().any(char::is_control) {
        return Err(format!("{what} contains a line break or another control character"));
    }
    Ok(())
}

/// A name a row can be matched by: text with at least one letter in it.
fn check_name(what: &str, name: &str, max: usize) -> Result<(), String> {
    check_text(what, name, max)?;
    if !name_key(name).chars().any(char::is_alphabetic) {
        return Err(format!("{what} '{name}' has no letters to match a printed name by"));
    }
    Ok(())
}

impl Entry {
    /// The entry as an analyte, or what is wrong with it. Units stay as
    /// written here; the dictionary resolves them when the pack is added.
    fn check(self, pack: &str) -> Result<Analyte, String> {
        let code = self.code.trim().to_string();
        check_code(&code)?;
        let also: Vec<String> = self.also.iter().map(|c| c.trim().to_string()).collect();
        for c in &also {
            check_code(c)?;
        }
        let display = self.display.trim().to_string();
        check_name("display", &display, MAX_DISPLAY)?;
        let display_zh = self.display_zh.map(|d| d.trim().to_string());
        if let Some(d) = &display_zh {
            check_name("display_zh", d, MAX_DISPLAY)?;
        }
        let aliases: Vec<String> = self.aliases.iter().map(|a| a.trim().to_string()).collect();
        for alias in &aliases {
            check_name("alias", alias, MAX_ALIAS)?;
        }
        let urine = match self.specimen.as_deref().map(str::trim) {
            None | Some("blood") => false,
            Some("urine") => true,
            Some(other) => return Err(format!("specimen '{other}' must be blood or urine")),
        };
        if self.qualitative {
            if self.unit.is_some() || !self.other_units.is_empty() || self.plausible.is_some() {
                return Err("a qualitative analyte has no unit, other_units or plausible limits".into());
            }
        } else if self.unit.as_deref().is_none_or(|u| u.trim().is_empty()) {
            return Err("needs a `unit` (\"{ratio}\" for a ratio printed without one) or `qualitative = true`".into());
        }
        if let Some((low, high)) = self.plausible {
            if !(low.is_finite() && high.is_finite() && low < high) {
                return Err(format!("plausible = [{low}, {high}] must be two numbers, the lower one first"));
            }
        }
        Ok(Analyte {
            code,
            also,
            display,
            display_zh,
            aliases,
            unit: self.unit.map(|u| u.trim().to_string()).unwrap_or_default(),
            alt_units: self.other_units.into_iter().collect(),
            plausible: self.plausible,
            qualitative: self.qualitative,
            urine,
            pack: Some(pack.to_string()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::Dictionary;
    use super::*;

    const HEAD: &str = "name = \"test\"\nversion = \"1\"\n";

    fn pack(body: &str) -> Result<Dictionary> {
        Dictionary::with_packs(vec![Pack::parse("test.toml", format!("{HEAD}{body}").as_bytes())?])
    }

    fn analyte(fields: &str) -> Result<Dictionary> {
        pack(&format!("[[analyte]]\n{fields}\n"))
    }

    /// The message a bad pack fails with.
    fn error(result: Result<Dictionary>) -> String {
        let err = result.expect_err("the pack should be refused");
        assert!(matches!(crate::error::user_error(&err), Some(crate::UserError::Invalid(_))), "{err:#}");
        err.to_string()
    }

    const ZORVEX: &str = "code = \"local:zorvex\"\ndisplay = \"Zorvex factor\"\ndisplay_zh = \"佐维因子\"\naliases = [\"佐维因子\", \"ZVX\"]\nunit = \"nmol/L\"\nother_units = { \"ng/mL\" = 2.5, \"zu/L\" = 0.1 }\nplausible = [0.5, 900]";

    #[test]
    fn a_pack_adds_analytes_codes_names_and_units() {
        let d = analyte(ZORVEX).unwrap();
        let a = d.by_code("local:zorvex").unwrap();
        assert_eq!((a.code_system(), a.display.as_str(), a.pack.as_deref()), ("local", "Zorvex factor", Some("test")));
        assert_eq!(d.match_name("佐维因子(ZVX)", false).map(|(a, _)| a.code.as_str()), Some("local:zorvex"));
        assert_eq!(d.resolve("zvx").map(|a| a.code.as_str()), Some("local:zorvex"));
        // A unit the engine knows keeps its UCUM spelling; a new one is
        // stored as the pack writes it and read in the usual print variants.
        assert_eq!(a.factor("ng/mL"), Some(2.5));
        assert_eq!(d.normalize_unit("ZU / L"), Some("zu/L"));
        let (number, unit) = d.split_number_unit("41.50zu/L").unwrap();
        assert_eq!((number.value, number.text.as_str(), unit.as_str()), (41.5, "41.50", "zu/L"));
        assert_eq!(a.factor("zu/L"), Some(0.1));
        // The built-in dictionary is untouched.
        assert_eq!(Dictionary::builtin().normalize_unit("zu/L"), None);
        assert!(Dictionary::builtin().by_code("local:zorvex").is_none());
        assert_eq!(d.analytes().len(), Dictionary::builtin().analytes().len() + 1);

        let info = &d.packs()[0];
        assert_eq!((info.name.as_str(), info.version.as_str(), info.analytes, info.sha256.len()), ("test", "1", 1, 64));
        assert_eq!(serde_json::to_value(info).unwrap().as_object().unwrap().keys().collect::<Vec<_>>(), ["name", "sha256", "version"]);
    }

    #[test]
    fn a_loinc_code_qualitative_results_and_urine_names() {
        let d = pack(
            "[[analyte]]\ncode = \"2986-8\"\nalso = [\"14913-8\"]\ndisplay = \"Testosterone\"\nunit = \"nmol/L\"\n\n\
             [[analyte]]\ncode = \"local:urine-zorvex\"\ndisplay = \"Urine zorvex\"\naliases = [\"尿佐维\", \"葡萄糖\"]\nqualitative = true\nspecimen = \"urine\"\n",
        )
        .unwrap();
        let t = d.by_code("14913-8").unwrap();
        assert_eq!((t.code.as_str(), t.code_system(), t.display_zh.as_deref(), t.plausible), ("2986-8", "loinc", None, None));
        // A urine name may repeat a blood analyte's: the section decides.
        assert_eq!(d.match_name("葡萄糖", false).map(|(a, _)| a.code.as_str()), Some("1558-6"));
        assert_eq!(d.match_name("尿佐维", false).map(|(a, _)| a.code.as_str()), Some("local:urine-zorvex"));
    }

    #[test]
    fn the_file_itself_must_be_a_pack() {
        assert!(error(Pack::parse("p.toml", b"\xff\xfe").map(|_| unreachable!())).contains("schema pack p.toml: not UTF-8 text"));
        let e = error(Pack::parse("p.toml", b"name = \"x\"\n[[analyte]\n").map(|_| unreachable!()));
        assert!(e.starts_with("schema pack p.toml: TOML parse error at line 2"), "{e}");
        let e = error(Pack::parse("p.toml", b"name = \"x\"\n").map(|_| unreachable!()));
        assert!(e.contains("missing field `version`"), "{e}");
        // A key it does not know is refused, not ignored.
        let e = error(pack("script = \"rm -rf\"\n"));
        assert!(e.contains("unknown field `script`"), "{e}");
        let e = error(analyte(&format!("{ZORVEX}\nrange = [1, 2]")));
        assert!(e.contains("unknown field `range`"), "{e}");
        let e = error(Pack::parse("p.toml", b"name = \"My Pack\"\nversion = \"1\"\n").map(|_| unreachable!()));
        assert!(e.contains("name 'My Pack' must be"), "{e}");
        let e = error(Pack::parse("p.toml", b"format = 2\nname = \"x\"\nversion = \"1\"\n").map(|_| unreachable!()));
        assert!(e.contains("format 2 is not supported"), "{e}");
        let big = format!("{HEAD}# {}\n", "x".repeat(MAX_BYTES));
        assert!(error(Pack::parse("p.toml", big.as_bytes()).map(|_| unreachable!())).contains("larger than 1024 KiB"));
    }

    #[test]
    fn a_bad_entry_names_the_file_and_the_entry() {
        let with = |from: &str, to: &str| analyte(&ZORVEX.replace(from, to));
        // A LOINC check digit, as for the built-ins.
        let e = error(with("local:zorvex", "13457-8"));
        assert_eq!(
            e,
            "schema pack test.toml: analyte 1 (13457-8): '13457-8' is neither a LOINC code with a correct check digit (like 13457-7) nor a `local:<slug>` code"
        );
        assert!(error(with("local:zorvex", "local:Zorvex Factor")).contains("is not a local code"));
        assert!(error(with("local:zorvex\"", "local:zorvex\"\nalso = [\"1-1\"]")).contains("'1-1' is neither"));
        assert!(error(with("Zorvex factor", " ")).contains("display is empty"));
        assert!(error(with("\"ZVX\"", "\"12.5\"")).contains("alias '12.5' has no letters"));
        assert!(error(with("\"ZVX\"", &format!("\"{}\"", "长".repeat(49)))).contains("is longer than 48 characters"));
        assert!(error(with("佐维因子\"\n", "佐维\\n因子\"\n")).contains("display_zh contains a line break"));
        // Unit factors.
        assert!(error(with("2.5", "0")).contains("the factor for 'ng/mL' must be a positive number, not 0"));
        assert!(error(with("2.5", "-2.5")).contains("must be a positive number"));
        assert!(error(with("\"zu/L\" = 0.1", "\"nmol/l\" = 1")).contains("unit 'nmol/L' is listed twice"));
        assert!(error(with("\"zu/L\"", "\"3.5\"")).contains("'3.5' cannot be a unit: use 1 to 24 characters"));
        assert!(error(with("\"zu/L\"", "\"H\"")).contains("'H' cannot be a unit: it reads as a value, a flag or a range"));
        assert!(error(with("\"zu/L\"", "\"per litre\"")).contains("cannot be a unit"));
        assert!(error(with("unit = \"nmol/L\"\n", "")).contains("needs a `unit`"));
        assert!(error(with("plausible = [0.5, 900]", "plausible = [900, 0.5]")).contains("the lower one first"));
        assert!(error(with("plausible = [0.5, 900]", "qualitative = true")).contains("a qualitative analyte has no unit"));
        assert!(error(with("plausible = [0.5, 900]", "specimen = \"saliva\"")).contains("specimen 'saliva' must be blood or urine"));
        // The second entry is named as the second.
        let e = error(pack(&format!("[[analyte]]\n{ZORVEX}\n\n[[analyte]]\ncode = \"local:other\"\ndisplay = \"Other\"\n")));
        assert!(e.starts_with("schema pack test.toml: analyte 2 (local:other): needs a `unit`"), "{e}");
    }

    #[test]
    fn a_clash_is_an_error_never_an_override() {
        let with = |from: &str, to: &str| analyte(&ZORVEX.replace(from, to));
        // With a built-in: its code, one of its other codes, one of its names.
        assert_eq!(
            error(with("local:zorvex", "13457-7")),
            "schema pack test.toml: analyte 1 (13457-7): code 13457-7 is already the built-in analyte 13457-7 (LDL cholesterol)"
        );
        assert!(error(with("local:zorvex", "22748-8")).contains("code 22748-8 is already the built-in analyte 13457-7"));
        assert!(error(with("\"ZVX\"", "\"ldl-c\"")).contains("the name 'ldl-c' already means the built-in analyte 13457-7 (LDL cholesterol)"));
        assert!(error(with("Zorvex factor", "Ferritin")).contains("the name 'Ferritin' already means the built-in analyte 2276-4"));
        assert!(error(with("local:zorvex\"", "local:zorvex\"\nalso = [\"local:zorvex\"]")).contains("code local:zorvex is listed twice"));
        // Within a pack.
        let twice = format!("[[analyte]]\n{ZORVEX}\n\n[[analyte]]\n{}\n", ZORVEX.replace("local:zorvex", "local:zorvex-2"));
        let e = error(pack(&twice));
        assert!(e.contains("analyte 2 (local:zorvex-2): the name '佐维因子' already means analyte local:zorvex (Zorvex factor) of pack 'test'"), "{e}");

        // Across packs, whatever their files are called: `a` is applied first.
        let other = |name: &str, file: &str, body: &str| Pack::parse(file, format!("name = \"{name}\"\nversion = \"1\"\n[[analyte]]\n{body}\n").as_bytes()).unwrap();
        let same_code = "code = \"local:zorvex\"\ndisplay = \"Another thing\"\nunit = \"g/L\"";
        let e = error(Dictionary::with_packs(vec![other("b", "1.toml", same_code), other("a", "2.toml", ZORVEX)]));
        assert_eq!(e, "schema pack 1.toml: analyte 1 (local:zorvex): code local:zorvex is already analyte local:zorvex (Zorvex factor) of pack 'a'");
        // One spelling per unit.
        let respelled = "code = \"local:other\"\ndisplay = \"Other\"\nunit = \"ZU/l\"";
        let e = error(Dictionary::with_packs(vec![other("a", "a.toml", ZORVEX), other("b", "b.toml", respelled)]));
        assert!(e.contains("unit 'ZU/l' is written 'zu/L' by an earlier entry"), "{e}");
        let e = error(Dictionary::with_packs(vec![other("a", "a.toml", ZORVEX), other("a", "copy.toml", respelled)]));
        assert_eq!(e, "schema pack copy.toml: the pack name 'a' is already used by a.toml");
    }

    const TRIP: &str = "id = \"trip\"\ndisplay = \"Trip\"\ndisplay_zh = \"旅行\"\ncategory = \"travel\"\nkey = [\"name\", \"day\"]\ntime = \"day\"\ntitle = \"name\"\n\
        [[collection.field]]\nid = \"name\"\ntype = \"text\"\ndisplay = \"Name\"\nrequired = true\n\
        [[collection.field]]\nid = \"day\"\ntype = \"date\"\ndisplay = \"Day\"\n\
        [[collection.field]]\nid = \"cost\"\ntype = \"money\"\ndisplay = \"Cost\"\ndisplay_zh = \"花费\"\ncurrency = \"eur\"\n\
        [[collection.field]]\nid = \"how\"\ntype = \"text\"\ndisplay = \"How\"\nchoices = [\"rail\", \"road\"]\n";

    #[test]
    fn a_pack_defines_collections_with_or_without_analytes() {
        let d = pack(&format!("[[collection]]\n{TRIP}")).unwrap();
        let c = d.collection("trip").unwrap();
        assert_eq!((c.display.as_str(), c.display_zh.as_deref(), c.category.as_str(), c.pack.as_str()), ("Trip", Some("旅行"), "travel", "test"));
        assert_eq!((c.key.join(" "), c.time.as_deref(), c.title.as_str()), ("name day".to_string(), Some("day"), "name"));
        let fields: Vec<_> = c.fields.iter().map(|f| (f.id.as_str(), f.kind.as_str(), f.required, f.currency.as_deref(), f.choices.len())).collect();
        assert_eq!(fields, [("name", "text", true, None, 0), ("day", "date", false, None, 0), ("cost", "money", false, Some("EUR"), 0), ("how", "text", false, None, 2)]);
        assert_eq!(
            c.view_sql(),
            "CREATE VIEW v_c_trip AS\nSELECT\n  r.id AS record_id,\n  r.local_date,\n  \
             CAST(json_extract(r.cells, '$.name') AS TEXT) AS name,\n  \
             CAST(json_extract(r.cells, '$.day') AS TEXT) AS day,\n  \
             CAST(json_extract(r.cells, '$.cost') AS REAL) AS cost,\n  \
             CAST(json_extract(r.cells, '$.cost_minor') AS INTEGER) AS cost_minor,\n  \
             CAST(json_extract(r.cells, '$.cost_text') AS TEXT) AS cost_text,\n  \
             CAST(json_extract(r.cells, '$.cost_currency') AS TEXT) AS cost_currency,\n  \
             CAST(json_extract(r.cells, '$.how') AS TEXT) AS how,\n  \
             r.origin AS record_origin, r.problems AS record_problems, r.item_id, r.raw_id\n\
             FROM records r WHERE r.collection = 'trip'"
        );
        assert_eq!((d.all_packs()[0].analytes, d.all_packs()[0].collections), (0, 1));

        // Labs are extracted with the packs that add analytes and no others.
        assert_eq!((d.packs().len(), d.signature()), (0, None));
        let formats = d.collections_signature().unwrap();
        assert!(formats.starts_with("formats.") && formats.len() == 20, "{formats}");
        // Both kinds of entry in one pack; what it says about a collection
        // is the same wherever it is written.
        let both = pack(&format!("[[analyte]]\n{ZORVEX}\n\n[[collection]]\n{TRIP}")).unwrap();
        assert_eq!((both.packs()[0].analytes, both.packs()[0].collections), (1, 1));
        assert!(both.signature().unwrap().starts_with("packs."));
        assert_eq!(both.collections_signature(), Some(formats.clone()));
        let edited = pack(&format!("[[collection]]\n{}", TRIP.replace("\"road\"", "\"road\", \"sea\""))).unwrap();
        assert_ne!(edited.collections_signature(), Some(formats));
    }

    #[test]
    fn a_bad_collection_names_the_file_the_entry_and_the_field() {
        let with = |from: &str, to: &str| {
            assert!(TRIP.contains(from), "{from}");
            error(pack(&format!("[[collection]]\n{}", TRIP.replacen(from, to, 1))))
        };
        assert_eq!(
            with("id = \"trip\"", "id = \"Trip; DROP TABLE items\""),
            "schema pack test.toml: collection 1 (Trip; DROP TABLE items): id 'Trip; DROP TABLE items' must be 1 to 40 of a-z, 0-9 and '_', starting with a letter"
        );
        for id in ["", "1trip", "my-trip", "trip\\\"", "旅行", &"a".repeat(41)] {
            assert!(with("id = \"trip\"", &format!("id = \"{id}\"")).contains("must be 1 to 40 of a-z"), "{id}");
        }
        // Keys it does not know, in the collection and in a field.
        assert!(with("key = ", "view = \"x\"\nkey = ").contains("unknown field `view`"));
        assert!(with("required = true", "required = true\nsql = \"x\"").contains("unknown field `sql`"));
        assert!(with("type = \"date\"", "type = \"blob\"").contains("unknown variant `blob`"));
        // Names and descriptions.
        assert!(with("display = \"Trip\"", "display = \" \"").ends_with("collection 1 (trip): display is empty"));
        assert!(with("display = \"Trip\"", "display = \"Trip\\nto\"").ends_with("display contains a line break or another control character"));
        assert!(with("display = \"Trip\"", &format!("display = \"{}\"", "长".repeat(81))).ends_with("display is longer than 80 characters"));
        assert!(with("category", &format!("description = \"{}\"\ncategory", "x".repeat(301))).ends_with("description is longer than 300 characters"));
        assert!(with("\"travel\"", "\"trips\"").contains("category 'trips' must be one of sleep, activity"));
        // Key, time and title name fields of the right type.
        assert!(with("[\"name\", \"day\"]", "[\"name\", \"date\"]").ends_with("key names 'date', which is not one of its fields"));
        assert!(with("[\"name\", \"day\"]", "[\"name\", \"name\"]").ends_with("key names 'name' twice"));
        assert!(with("[\"name\", \"day\"]", "[\"a\", \"b\", \"c\", \"d\", \"e\"]").ends_with("key names 5 fields; at most 4 are allowed"));
        assert!(with("time = \"day\"", "time = \"name\"").ends_with("time names 'name', which is not a date or datetime field"));
        assert!(with("time = \"day\"", "time = \"when_\"").ends_with("time names 'when_', which is not one of its fields"));
        assert!(with("title = \"name\"", "title = \"cost\"").ends_with("title names 'cost', which is not a text field"));
        assert!(with("title = \"name\"\n", "").contains("missing field `title`"));
        // Fields.
        assert_eq!(
            with("id = \"how\"", "id = \"order\""),
            "schema pack test.toml: collection 1 (trip): field 4 (order): 'order' is a word SQL reserves; choose another id, such as 'order_value'"
        );
        assert!(with("id = \"how\"", "id = \"current_date\"").contains("is a word SQL reserves"));
        assert!(with("id = \"how\"", "id = \"How\"").contains("field 4 (How): id 'How' must be 1 to 40"));
        assert!(with("id = \"how\"", "id = \"day\"").ends_with("field 4 (day): the id 'day' is used twice"));
        assert!(with("id = \"how\"", "id = \"cost_minor\"").ends_with("field 4 (cost_minor): its column 'cost_minor' is already a column of field 'cost'"));
        for id in ["record_id", "record_anything", "local_date", "item_id", "raw_id"] {
            assert!(with("id = \"how\"", &format!("id = \"{id}\"")).ends_with(&format!("'{id}' is a column every collection has; choose another id")), "{id}");
        }
        assert!(with("\"eur\"", "\"euro\"").ends_with("field 3 (cost): currency 'euro' must be a three-letter code such as CNY"));
        assert!(with("type = \"money\"", "type = \"number\"").ends_with("only a money field has a currency"));
        assert!(with("type = \"date\"\n", "type = \"date\"\nchoices = [\"x\"]\n").ends_with("only a text field has choices"));
        assert!(with("\"road\"", "\"rail\"").ends_with("the choice 'rail' is listed twice"));
        assert!(with("\"road\"", "\"\"").ends_with("a choice is empty"));
        let many: Vec<String> = (0..51).map(|i| format!("\"c{i}\"")).collect();
        assert!(with("\"rail\", \"road\"", &many.join(", ")).ends_with("has 51 choices; at most 50 are allowed"));
        assert!(error(pack("[[collection]]\nid = \"trip\"\ndisplay = \"Trip\"\ncategory = \"travel\"\ntitle = \"name\"\n")).contains("has no fields"));
        let fields: String = (0..65).map(|i| format!("[[collection.field]]\nid = \"f{i}\"\ntype = \"text\"\ndisplay = \"F\"\n")).collect();
        let e = error(pack(&format!("[[collection]]\nid = \"trip\"\ndisplay = \"Trip\"\ncategory = \"travel\"\ntitle = \"f0\"\n{fields}")));
        assert!(e.ends_with("has 65 fields; at most 64 are allowed"), "{e}");
        let kinds: String = (0..65).map(|i| format!("[[collection]]\n{}", TRIP.replace("\"trip\"", &format!("\"trip{i}\"")))).collect();
        assert!(error(pack(&kinds)).ends_with("defines 65 collections; at most 64 are allowed"));
    }

    #[test]
    fn two_packs_cannot_define_the_same_collection() {
        let named = |name: &str, file: &str| Pack::parse(file, format!("name = \"{name}\"\nversion = \"1\"\n[[collection]]\n{TRIP}").as_bytes()).unwrap();
        let e = error(Dictionary::with_packs(vec![named("b", "1.toml"), named("a", "2.toml")]));
        assert_eq!(e, "schema pack 1.toml: collection 1 (trip): the collection 'trip' is already defined by pack 'a'");
        let e = error(pack(&format!("[[collection]]\n{TRIP}[[collection]]\n{TRIP}")));
        assert_eq!(e, "schema pack test.toml: collection 2 (trip): the collection 'trip' is already defined by an earlier entry of this pack");
    }

    /// The pack shipped as an example loads as it is, next to the built-ins.
    #[test]
    fn the_example_pack_loads() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/schema");
        let d = Dictionary::load(&dir).unwrap();
        // The packs next to it that hold only collections add no analytes.
        assert_eq!(d.packs().iter().map(|p| (p.name.as_str(), p.analytes)).collect::<Vec<_>>(), [("specialist-tests", 9)]);
        let cortisol = d.match_name("皮质醇(COR)", false).unwrap().0;
        assert_eq!((cortisol.code.as_str(), cortisol.code_system()), ("2143-6", "loinc"));
        // ug/dL is a unit only the pack knows; 10 ug/dL is 275.9 nmol/L.
        assert_eq!(d.normalize_unit("μg/dL").and_then(|u| cortisol.factor(u)), Some(27.59));
        assert_eq!(d.resolve("14675-3").map(|a| a.code.as_str()), Some("2143-6"));
        assert!(d.by_code("5195-3").unwrap().qualitative);
        assert!(d.by_code("local:clinic-wellness-index").unwrap().unitless());
    }

    #[test]
    fn a_candidate_is_checked_against_the_packs_it_would_join() {
        let dir = tempfile::tempdir().unwrap();
        let schema = dir.path().join("schema");
        let text = |name: &str, body: &str| format!("name = \"{name}\"\nversion = \"1\"\n[[analyte]]\n{body}\n");
        let info = check_candidate(&schema, &text("mine", ZORVEX)).unwrap();
        assert_eq!((info.file.as_str(), info.analytes), ("mine.toml", 1));
        assert!(!schema.exists(), "nothing is written");

        std::fs::create_dir(&schema).unwrap();
        std::fs::write(schema.join("mine.toml"), text("mine", ZORVEX)).unwrap();
        // The same pack again replaces its own file; another one clashes with it.
        check_candidate(&schema, &text("mine", ZORVEX)).unwrap();
        let e = check_candidate(&schema, &text("yours", ZORVEX)).unwrap_err().to_string();
        assert!(e.contains("code local:zorvex is already analyte local:zorvex"), "{e}");
        let e = check_candidate(&schema, "name = \"x\"\nversion = \"1\"\nrun = \"rm\"\n").unwrap_err().to_string();
        assert!(e.starts_with("schema pack (proposed): ") && e.contains("unknown field `run`"), "{e}");
    }

    #[test]
    fn packs_come_from_the_toml_files_of_one_directory() {
        let dir = tempfile::tempdir().unwrap();
        let schema = dir.path().join("schema");
        assert!(Dictionary::load(&schema).unwrap().packs().is_empty(), "no directory, no packs");
        std::fs::create_dir_all(schema.join("drafts")).unwrap();
        let write = |name: &str, pack: &str, body: &str| {
            std::fs::write(schema.join(name), format!("name = \"{pack}\"\nversion = \"2.1\"\n[[analyte]]\n{body}\n")).unwrap();
        };
        write("zz.toml", "alpha", ZORVEX);
        write("aa.toml", "beta", "code = \"local:other\"\ndisplay = \"Other\"\nunit = \"g/L\"");
        write(".hidden.toml", "hidden", "code = \"bad\"");
        write("notes.txt", "notes", "code = \"bad\"");
        write("drafts/draft.toml", "draft", "code = \"bad\"");
        let d = Dictionary::load(&schema).unwrap();
        assert_eq!(d.packs().iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["alpha", "beta"]);
        assert!(d.packs()[0].file.ends_with("zz.toml"));

        // The signature follows the packs' content, not their file names.
        let signature = d.signature().unwrap();
        assert!(signature.starts_with("packs.") && signature.len() == 18, "{signature}");
        assert_eq!(Dictionary::builtin().signature(), None);
        std::fs::rename(schema.join("zz.toml"), schema.join("renamed.toml")).unwrap();
        assert_eq!(Dictionary::load(&schema).unwrap().signature().unwrap(), signature);
        write("aa.toml", "beta", "code = \"local:other\"\ndisplay = \"Other\"\nunit = \"g/L\"\nplausible = [0, 10]");
        assert_ne!(Dictionary::load(&schema).unwrap().signature().unwrap(), signature);

        // A bad file stops the load and is named in full.
        write("broken.toml", "broken", "code = \"13457-8\"\ndisplay = \"X\"\nunit = \"g/L\"");
        let e = error(Dictionary::load(&schema));
        assert!(e.starts_with(&format!("schema pack {}: analyte 1 (13457-8)", schema.join("broken.toml").display())), "{e}");
    }
}
