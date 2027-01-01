//! Human-readable output. `--json` bypasses all of this.

use std::fmt::Write;

use serde_json::Value;

/// How a command hands back its result: the JSON value, plus the function
/// that renders it for a terminal when `--json` is off.
pub type Out<'a> = &'a dyn Fn(Value, fn(&Value) -> String);

fn s(v: &Value) -> String {
    match v {
        Value::Null => "–".into(),
        Value::String(t) => t.clone(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

/// Text from outside, safe to print: characters that a terminal acts on,
/// that reorder text or that do not show are written as `\u{…}`, line breaks
/// included.
pub fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_control() || is_invisible(c) {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

/// [`plain`] for text of several lines, such as an error that quotes a file.
pub fn plain_lines(s: &str) -> String {
    s.split('\n').map(plain).collect::<Vec<_>>().join("\n")
}

/// JSON for `--json`, which people also read in a terminal. What `plain`
/// escapes is written as `\uXXXX`, so a parser reads the same value.
pub fn json(v: &Value) -> String {
    let text = serde_json::to_string_pretty(v).expect("JSON values serialize");
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c != '\n' && (c.is_control() || is_invisible(c)) {
            for unit in c.encode_utf16(&mut [0; 2]) {
                let _ = write!(out, "\\u{unit:04x}");
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Format characters (Unicode category Cf), line and paragraph separators,
/// variation selectors, and letters that are drawn as nothing.
fn is_invisible(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}' | '\u{890}'..='\u{891}' | '\u{8e2}'
        | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}'
        | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
        | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{110bd}' | '\u{110cd}' | '\u{13430}'..='\u{1343f}' | '\u{1bca0}'..='\u{1bca3}'
        | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

pub fn pretty(v: &Value) -> String {
    format!("{}\n", serde_json::to_string_pretty(v).unwrap_or_default())
}

pub fn init(v: &Value) -> String {
    format!(
        "Initialized MirrorSelf at {}\n  storage:   {}\n  vault key: {} (id {})\n  API token: {}\n\n\
         Back up the vault key somewhere safe: without it the vault cannot be decrypted.\n\
         Next: mirrorself import apple-health ~/Downloads/export.zip\n",
        s(&v["home"]),
        s(&v["storage"]),
        s(&v["key_file"]),
        s(&v["key_id"]),
        s(&v["token_file"])
    )
}

pub fn synth(v: &Value) -> String {
    format!(
        "Wrote {} ({} days, {} records, {} bytes of synthetic data)\n",
        s(&v["path"]),
        s(&v["days"]),
        s(&v["records"]),
        s(&v["bytes"])
    )
}

pub fn import(v: &Value) -> String {
    let mut out = if v["created"].as_bool() == Some(true) {
        format!("Stored raw object {} ({} bytes)\n", s(&v["raw_id"]), s(&v["bytes"]))
    } else {
        format!("Already in the vault: {} (nothing new stored)\n", s(&v["raw_id"]))
    };
    if !v["process"].is_null() {
        out.push_str(&process(&v["process"]));
    }
    out
}

pub fn process(v: &Value) -> String {
    let mut out = String::new();
    if v["rebuilt"].as_bool() == Some(true) {
        out.push_str("Rebuilt the index from the vault.\n");
    }
    let registered = v["registered_from_vault"].as_u64().unwrap_or(0);
    if registered > 0 {
        let _ = writeln!(out, "Registered {registered} raw object(s) found in the vault.");
    }
    let runs = v["runs"].as_array().cloned().unwrap_or_default();
    if runs.is_empty() {
        out.push_str("Nothing to process; the index is up to date.\n");
    }
    for r in runs {
        let target = r["raw_id"].as_str().map(|id| format!(" {}", &id[..12.min(id.len())])).unwrap_or_default();
        let _ = write!(out, "  {:<24} {:<6}{} {:>6} ms", s(&r["processor"]), s(&r["status"]), target, s(&r["elapsed_ms"]));
        if let Some(e) = r["error"].as_str() {
            let _ = write!(out, "  {e}");
        } else if let Some(o) = r["outputs"].as_object() {
            let summary: Vec<String> = o
                .iter()
                .filter(|(_, v)| v.is_number())
                .map(|(k, v)| format!("{k}={v}"))
                .collect();
            let _ = write!(out, "  {}", summary.join(" "));
            // An uploaded PDF or image that was looked at and left alone.
            if o.get("read") == Some(&Value::Bool(false)) {
                let why = o.get("error").and_then(Value::as_str).map(|e| format!(": {e}")).unwrap_or_default();
                let _ = write!(out, "not read as a report ({}{why})", s(&o["reason"]));
            } else if o.get("recognised") == Some(&Value::Bool(false)) && o.get("reason").and_then(Value::as_str) == Some("not_a_report") {
                out.push_str("not a report: stays a plain file");
            } else if o.get("recognised") == Some(&Value::Bool(true)) {
                out.push_str(" recognised as a report by its content");
            }
        }
        out.push('\n');
    }
    let _ = writeln!(out, "Done in {} ms.", s(&v["elapsed_ms"]));
    out
}

pub fn overview(v: &Value) -> String {
    let mut out = String::new();
    let raw = &v["raw_objects"];
    let _ = writeln!(out, "Raw objects: {} (last import {})", s(&raw["count"]), s(&raw["last_received"]));
    out.push_str("\nCoverage\n");
    for c in v["coverage"].as_array().into_iter().flatten() {
        let _ = writeln!(
            out,
            "  {:<28} {:<10} {} → {}  {:>5} days {:>8} samples",
            s(&c["code"]),
            s(&c["category"]),
            s(&c["first_date"]),
            s(&c["last_date"]),
            s(&c["days_with_data"]),
            s(&c["samples"])
        );
    }
    out.push_str("\nSources\n");
    for src in v["sources"].as_array().into_iter().flatten() {
        let _ = writeln!(
            out,
            "  {:<24} {:<6} {:>8} samples ({} duplicates skipped)",
            s(&src["source"]),
            s(&src["kind"]),
            s(&src["samples"]),
            s(&src["duplicates_skipped"])
        );
    }
    out.push_str("\nEvents\n");
    for e in v["events"].as_array().into_iter().flatten() {
        let _ = writeln!(out, "  {:<10} {:>6}  {} → {}", s(&e["type"]), s(&e["count"]), s(&e["first_date"]), s(&e["last_date"]));
    }
    out.push_str("\nLatest\n");
    for l in v["latest"].as_array().into_iter().flatten() {
        let _ = writeln!(
            out,
            "  {:<30} {:>9} {:<12} on {}  (28-day baseline {}, z {})",
            s(&l["display"]),
            s(&l["value"]),
            s(&l["unit"]),
            s(&l["date"]),
            s(&l["baseline_28d"]),
            s(&l["z"])
        );
    }
    out
}

pub fn timeline(v: &Value) -> String {
    let mut out = String::new();
    for i in v["items"].as_array().into_iter().flatten() {
        let _ = writeln!(out, "{}  {:<16} {}  [{}]", s(&i["local_date"]), s(&i["type"]), s(&i["title"]), s(&i["id"]));
    }
    if out.is_empty() {
        out.push_str("No events in this range.\n");
    }
    out
}

pub fn series(v: &Value) -> String {
    let mut out = format!(
        "{} ({}, {} {}), {} → {}\n",
        s(&v["display"]),
        s(&v["metric"]),
        s(&v["stat"]),
        s(&v["unit"]),
        s(&v["from"]),
        s(&v["to"])
    );
    for p in v["points"].as_array().into_iter().flatten() {
        let _ = writeln!(
            out,
            "  {}  {:>10}   baseline {:>8}   z {:>6}",
            s(&p["period"]),
            s(&p["value"]),
            s(&p["baseline_28d"]),
            s(&p["z"])
        );
    }
    let sm = &v["summary"];
    if sm.is_null() {
        out.push_str("No data in this range.\n");
    } else {
        let _ = writeln!(
            out,
            "\n{} days, mean {} (sd {}); first 7 days {} → last 7 days {} (change {}); slope {} per 30 days",
            s(&sm["n_days"]),
            s(&sm["mean"]),
            s(&sm["sd"]),
            s(&sm["first_7_days_mean"]),
            s(&sm["last_7_days_mean"]),
            s(&sm["change_first_to_last_7_days"]),
            s(&sm["slope_per_30_days"])
        );
    }
    out
}

pub fn compare(v: &Value) -> String {
    let (a, b) = (&v["period_a"], &v["period_b"]);
    format!(
        "{} ({}, {})\n  A {} → {}: mean {} over {} days\n  B {} → {}: mean {} over {} days\n  \
         change {} ({}%), effect size {} ({})\n{}\n",
        s(&v["display"]),
        s(&v["stat"]),
        s(&v["unit"]),
        s(&a["from"]),
        s(&a["to"]),
        s(&a["mean"]),
        s(&a["n_days"]),
        s(&b["from"]),
        s(&b["to"]),
        s(&b["mean"]),
        s(&b["n_days"]),
        s(&v["delta"]),
        s(&v["delta_pct"]),
        s(&v["effect_size"]),
        s(&v["effect_size_label"]),
        s(&v["note"])
    )
}

pub fn search(v: &Value) -> String {
    let mut out = String::new();
    for r in v["results"].as_array().into_iter().flatten() {
        let _ = writeln!(out, "{:<7} {:<12} {}  [{}]", s(&r["kind"]), s(&r["local_date"]), s(&r["title"]), s(&r["id"]));
    }
    if out.is_empty() {
        out.push_str("No matches.\n");
    }
    out
}

pub fn sql(v: &Value) -> String {
    let mut out = String::new();
    let cols: Vec<String> = v["columns"].as_array().into_iter().flatten().map(s).collect();
    let _ = writeln!(out, "{}", cols.join("\t"));
    for row in v["rows"].as_array().into_iter().flatten() {
        let cells: Vec<String> = row.as_array().into_iter().flatten().map(s).collect();
        let _ = writeln!(out, "{}", cells.join("\t"));
    }
    if v["truncated"].as_bool() == Some(true) {
        let _ = writeln!(out, "(truncated at {} rows)", s(&v["row_cap"]));
    }
    out
}

pub fn codes(v: &Value) -> String {
    let mut out = String::new();
    for c in v["items"].as_array().into_iter().flatten() {
        let _ = writeln!(
            out,
            "{:<30} {:<32} {:<12} {:<10} {:>5} days",
            s(&c["code"]),
            s(&c["display"]),
            s(&c["unit"]),
            s(&c["category"]),
            s(&c["days_with_data"])
        );
    }
    out
}

pub fn schema(v: &Value) -> String {
    let mut out = String::new();
    let packs: Vec<&Value> = v["packs"].as_array().into_iter().flatten().collect();
    let _ = writeln!(out, "{} built-in lab analytes; {} schema pack(s) in {}", s(&v["built_in_analytes"]), packs.len(), s(&v["dir"]));
    for p in packs {
        let analytes: Vec<&Value> = p["analytes"].as_array().into_iter().flatten().collect();
        let _ = writeln!(out, "\n{} {}  ({} analytes, {})", s(&p["name"]), s(&p["version"]), analytes.len(), s(&p["file"]));
        for a in analytes {
            let unit = if a["qualitative"] == true { "qualitative".to_string() } else { s(&a["unit"]) };
            let _ = writeln!(out, "  {:<28} {:<32} {:<14} {}", s(&a["code"]), s(&a["display"]), unit, s(&a["display_zh"]));
        }
    }
    if v["packs"].as_array().is_some_and(Vec::is_empty) {
        let _ = writeln!(out, "Put a pack there to add analytes (examples/schema/ has one to start from).");
    }
    out
}

pub fn audit(v: &Value) -> String {
    let mut out = String::new();
    for a in v["items"].as_array().into_iter().flatten() {
        let _ = writeln!(
            out,
            "{}  {:<10} {:<20} {:<18} {:<16} {:<6} {:>6} rows",
            s(&a["ts"]),
            s(&a["actor"]),
            s(&a["client_id"]),
            s(&a["action"]),
            s(&a["scope"]),
            s(&a["outcome"]),
            s(&a["rows"])
        );
    }
    if out.is_empty() {
        out.push_str("No access recorded yet.\n");
    }
    out
}

pub fn raw_list(v: &Value) -> String {
    let mut out = String::new();
    for r in v["items"].as_array().into_iter().flatten() {
        let _ = writeln!(
            out,
            "{}  {:<20} {:>12} bytes  {}  {}",
            s(&r["id"]),
            s(&r["kind"]),
            s(&r["bytes"]),
            s(&r["received_at"]),
            s(&r["name"])
        );
    }
    if out.is_empty() {
        out.push_str("The vault is empty.\n");
    }
    out
}

fn value_text(v: &Value) -> String {
    let mut out = match (&v["value"], &v["value_text"]) {
        (Value::Number(n), _) => n.to_string(),
        (_, Value::String(t)) => t.clone(),
        _ => "?".into(),
    };
    if let Some(u) = v["unit"].as_str() {
        out.push(' ');
        out.push_str(u);
    }
    out
}

fn page_ref(v: &Value) -> String {
    let src = &v["source"];
    format!("{} p{}", short(src["document_id"].as_str().unwrap_or("?")), s(&src["page"]))
}

fn short(id: &str) -> &str {
    &id[..id.len().min(16)]
}

pub fn import_report(v: &Value) -> String {
    let mut out = import(v);
    let d = &v["document"];
    if d.is_object() {
        let _ = writeln!(
            out,
            "\nDocument {}: {} · {} page(s) · {} result(s), {} waiting for review",
            s(&d["id"]),
            s(&d["title"]),
            s(&d["pages"]),
            s(&d["results"]),
            s(&d["pending_review"])
        );
        let details = &d["details"];
        let what = match details["kind"].as_str() {
            Some("imaging_study") => "an imaging study (no lab values)",
            Some("lab_report") => "lab results",
            _ => "nothing it can read as lab results or an imaging study",
        };
        let capture = if details["capture"] == "screenshot" { ", from a screenshot" } else { "" };
        let _ = writeln!(out, "Recognised as {what}{capture}; dated {}", d["issued_at"].as_str().unwrap_or("(no date found)"));
        let panels: Vec<&str> = details["panels"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        if !panels.is_empty() {
            let _ = writeln!(out, "Panels: {}", panels.join("; "));
        }
        let blank: Vec<&str> =
            details["rows_without_value"].as_array().into_iter().flatten().filter_map(|r| r["analyte_name"].as_str()).collect();
        if !blank.is_empty() {
            let _ = writeln!(out, "{} row(s) are listed without a value in the source: {}", blank.len(), blank.join(", "));
        }
        if d["pending_review"].as_i64().unwrap_or(0) > 0 {
            out.push_str("Next: mirrorself review list\n");
        }
    }
    out
}

pub fn labs(v: &Value) -> String {
    let mut out = String::new();
    for r in v["results"].as_array().into_iter().flatten() {
        let _ = writeln!(
            out,
            "{}  {:<10} {:<28} {:<16} ref {:<12} {:<3} {:<8} {}",
            s(&r["local_date"]),
            s(&r["code"]),
            s(r.get("display").filter(|d| !d.is_null()).unwrap_or(&r["analyte_name_as_printed"])),
            value_text(r),
            s(&r["ref_text_as_printed"]),
            r["flag_as_printed"].as_str().unwrap_or(""),
            if r["verified"] == true { "verified" } else { "auto" },
            page_ref(r)
        );
    }
    if v["count"] == 0 {
        out.push_str("No lab results.\n");
    }
    if let Some(n) = v["pending_review"].as_i64().filter(|n| *n > 0) {
        let _ = writeln!(out, "{n} value(s) are waiting for review: mirrorself review list");
    }
    out
}

pub fn lab_comparison(v: &Value) -> String {
    let mut out = String::new();
    for a in v["analytes"].as_array().into_iter().flatten() {
        let _ = writeln!(out, "{} {} ({}){}", s(&a["code"]), s(&a["display"]), s(&a["display_zh"]),
            if a["units_differ"] == true { "  [units differ between reports]" } else { "" });
        for p in a["points"].as_array().into_iter().flatten() {
            let _ = writeln!(
                out,
                "  {}  {:<16} ref {:<12} {:<3} {:<8} {}",
                s(&p["date"]),
                value_text(p),
                s(&p["ref_text_as_printed"]),
                p["flag_as_printed"].as_str().unwrap_or(""),
                if p["verified"] == true { "verified" } else { "auto" },
                s(&p["provider"])
            );
        }
    }
    if v["count"] == 0 {
        out.push_str("No lab results to compare.\n");
    }
    out.push_str("Ranges and flags are as printed on each report.\n");
    out
}

pub fn review_list(v: &Value) -> String {
    let mut out = String::new();
    for i in v["items"].as_array().into_iter().flatten() {
        let reasons: Vec<&str> = i["reasons"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let _ = writeln!(
            out,
            "{}  {:<26} {:<16} ref {:<12} {:<3} conf {:<4} {:<14} {}",
            s(&i["id"]),
            s(&i["analyte_name_as_printed"]),
            value_text(i),
            s(&i["ref_text_as_printed"]),
            i["flag_as_printed"].as_str().unwrap_or(""),
            s(&i["confidence"]),
            page_ref(i),
            if reasons.is_empty() { "unverified".to_string() } else { reasons.join(",") }
        );
    }
    if v["count"] == 0 {
        out.push_str("Nothing to review.\n");
    } else {
        out.push_str("\nmirrorself review confirm <id>… | edit <id> --value … --unit … | reject <id>…\n");
    }
    out
}

pub fn review_done(v: &Value) -> String {
    let mut out = String::new();
    for i in v["items"].as_array().into_iter().flatten() {
        let _ = writeln!(out, "{} {}: {} {}", s(&v["decision"]), s(&i["id"]), s(&i["analyte_name_as_printed"]), value_text(i));
    }
    out
}

pub fn documents(v: &Value) -> String {
    let mut out = String::new();
    for d in v["items"].as_array().into_iter().flatten() {
        let _ = writeln!(
            out,
            "{}  {}  {:<40} {:>3} results {:>3} to review  {} page(s)  {}",
            s(&d["id"]),
            s(&d["issued_at"]),
            s(&d["provider"]),
            s(&d["results"]),
            s(&d["pending_review"]),
            s(&d["pages"]),
            s(&d["title"])
        );
    }
    if v["count"] == 0 {
        out.push_str("No documents. Import one with `mirrorself import report <file>`.\n");
    }
    out
}

pub fn eval(v: &Value) -> String {
    let mut out = String::new();
    for d in v["documents"].as_array().into_iter().flatten() {
        let _ = writeln!(
            out,
            "{:<34} {:>3}/{:<3} correct  {:>3} to review  {:>2} unflagged errors{}",
            s(&d["file"]),
            s(&d["correct"]),
            s(&d["expected"]),
            s(&d["pending"]),
            s(&d["unflagged_errors"]),
            if d["date_correct"] == true { "" } else { "  date wrong" }
        );
        for e in d["errors"].as_array().into_iter().flatten() {
            let _ = writeln!(out, "    error: {}", s(e));
        }
        for e in d["missing"].as_array().into_iter().flatten() {
            let _ = writeln!(out, "    missing: {}", s(e));
        }
        for e in d["review"].as_array().into_iter().flatten() {
            let _ = writeln!(out, "    review: {}", s(e));
        }
    }
    let t = &v["summary"];
    let _ = writeln!(
        out,
        "\n{} documents, {} values: {}% analyte+value+unit correct after extraction, {}% after review, \
         {} unflagged errors, {}% sent to review, {}/{} report dates correct",
        s(&t["documents"]),
        s(&t["expected"]),
        s(&t["accuracy"]),
        s(&t["accuracy_after_review"]),
        s(&t["unflagged_errors"]),
        s(&t["review_rate"]),
        s(&t["dates_correct"]),
        s(&t["documents"])
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_cannot_move_hide_or_reorder_anything() {
        // Erase the line, 8-bit CSI, carriage return, backspace, DEL.
        assert_eq!(plain("rm\u{1b}[2K\u{9b}1A\rls\u{8}\u{7f}"), "rm\\u{1b}[2K\\u{9b}1A\\u{d}ls\\u{8}\\u{7f}");
        // Right-to-left override, zero-width space, tag and filler letters.
        assert_eq!(plain("a\u{202e}b\u{200b}c\u{e0041}\u{3164}"), "a\\u{202e}b\\u{200b}c\\u{e0041}\\u{3164}");
        assert_eq!(plain("示例咖啡店 – café №1\u{3000}😀"), "示例咖啡店 – café №1\u{3000}😀");
    }
    #[test]
    fn json_output_hides_nothing_and_keeps_its_value() {
        let v = serde_json::json!({ "a": "x\u{9b}2K\u{7f}\u{202e}\u{e0041}\n", "b": [1, "示例"] });
        let text = json(&v);
        assert!(text.contains(r#""x\u009b2K\u007f\u202e\udb40\udc41\n""#), "{text}");
        assert!(text.contains("示例") && text.lines().count() == 7);
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), v);
    }
}
