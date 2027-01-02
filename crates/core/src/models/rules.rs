//! The built-in extractor: a deterministic layout parser for tabular lab
//! reports that fills the §5 schema.
//!
//! Words are grouped into rows (correcting the small rotation of a phone
//! photo), each row is read as name, value, flag, unit and reference range
//! in whatever order the report prints them, and names map to codes through
//! the lab [`Dictionary`] (the built-ins plus the home's schema packs), which
//! also says what counts as a unit. Confidence is the weakest of the row's parts: a value
//! from a PDF text layer is exact; a value read by OCR is trusted when the
//! second, English-only recognition pass read the same number.
//!
//! Besides printed reports this reads what people actually have on their
//! phones: screenshots of a clinic's app. Those list the reference range
//! before the value, glue the unit to the number (`3.86mmol/l`), wrap long
//! names and ranges onto a second line, and sometimes show a row with no
//! value at all. A screenshot of an imaging viewer has no lab rows; its
//! overlay gives the study's date and where it was done.
//!
//! A checkup report may also set this visit's results beside an earlier
//! visit's (`上次（…） 本次（…）`). Only this visit's column is read there,
//! and only for what the report's own tables do not already show.

use chrono::NaiveDate;

use super::{BlankRow, ImagingStudy, LabExtraction, LabResult, OcrDocument, OcrLine, OcrPage, ReportInfo};
use crate::labs::{self, Analyte, Dictionary, NameMatch, PrintedNumber, RefRange};

#[derive(Debug, Clone)]
struct Cell {
    text: String,
    bbox: [f64; 4],
    conf: f64,
    /// Position in its row: the left edge, unless [`unwrap`] placed the cell
    /// after the line it continues.
    x: f64,
}

impl Cell {
    fn h(&self) -> f64 {
        (self.bbox[3] - self.bbox[1]).max(1.0)
    }
    fn cx(&self) -> f64 {
        (self.bbox[0] + self.bbox[2]) / 2.0
    }
    fn cy(&self) -> f64 {
        (self.bbox[1] + self.bbox[3]) / 2.0
    }
}

/// Longest printed name of a lab row (the longest alias is 41 characters);
/// longer text is a remark or an instruction, never a result.
const MAX_NAME: usize = 48;
/// Longest printed name accepted for an analyte without a LOINC mapping.
const MAX_UNKNOWN_NAME: usize = 32;

/// Longest panel title kept (it is untrusted document text).
const MAX_PANEL: usize = 80;

/// What the rows above say about the rows that follow.
#[derive(Debug, Default)]
struct Table {
    /// The header puts the reference range left of the value.
    ref_first: bool,
    specimen: Specimen,
    /// The title the rows sit under: `血脂二号（TG、TC、HDL、LDL）`.
    panel: Option<String>,
    /// The rows hold one result column per visit.
    visits: Option<Visits>,
}

/// Where the visits of a comparison table sit: the header
/// `上次（2025-03-04） 本次（2026-03-10）` stands over two pairs of result
/// and reference columns.
#[derive(Debug, Clone, PartialEq)]
struct Visits {
    /// Centre of the columns of the visit the report is about.
    current: f64,
    /// Centres of the columns of earlier visits.
    earlier: Vec<f64>,
    /// Left edge of the leftmost visit: a row's name starts before it.
    left: f64,
}

impl Visits {
    /// Whether a cell sits in the columns of the report's own visit.
    fn current(&self, cell: &Cell) -> bool {
        let d = (cell.cx() - self.current).abs();
        self.earlier.iter().all(|e| d < (cell.cx() - e).abs())
    }
}

/// Confidence of a value that a comparison table is the only source of.
/// Which column is this visit's rests on the header alone, so such a value
/// waits for review (the default threshold is 0.9).
const COMPARED_CONFIDENCE: f64 = 0.8;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Specimen {
    #[default]
    Blood,
    Urine,
    /// Stool and anything else whose `红细胞` is not a blood count.
    Other,
}

pub fn extract(ocr: &OcrDocument, lang: Option<&str>, dict: &Dictionary) -> LabExtraction {
    let mut results = Vec::new();
    // Rows without a value, each with its place among all rows read, and
    // the same place for every result: OCR may make something up for one
    // empty cell of a table that shows no values, and that row belongs
    // back between its neighbours.
    let mut blank: Vec<(usize, BlankRow)> = Vec::new();
    let mut result_order: Vec<usize> = Vec::new();
    // For every result, whether it was read from a comparison table.
    let mut compared: Vec<bool> = Vec::new();
    let mut panels: Vec<String> = Vec::new();
    let mut dates: Vec<(u8, NaiveDate)> = Vec::new();
    let mut provider = None;
    let mut table = Table::default();
    let mut viewer = Viewer::default();
    let mut screenshot = false;
    let mut cjk = 0usize;
    let mut latin = 0usize;

    for page in &ocr.pages {
        let exact = page.source == "text_layer";
        let alt = page.alt_lines.as_deref().map(cells).unwrap_or_default();
        if page.page == 1 {
            provider = find_provider(page);
        }
        screenshot |= !exact && ocr.pages.len() == 1 && has_status_bar(page);
        for line in &page.lines {
            viewer.read(&line.text);
        }
        // A title does not carry over a page break: the next page's rows
        // would sit under whatever was printed last on this one. Neither do
        // the columns of a comparison table, whose header every page repeats.
        table.panel = None;
        table.visits = None;
        let mut loose_title: Option<String> = None;
        for row in &group_rows(line_cells(&page.lines), dict) {
            let text = row.iter().map(|c| c.text.as_str()).collect::<Vec<_>>().join(" ");
            for ch in text.chars() {
                if is_cjk(ch) {
                    cjk += 1;
                } else if ch.is_ascii_alphabetic() {
                    latin += 1;
                }
            }
            let parsed = parse_row(row, &table, dict);
            // The header of a comparison table holds an earlier visit's date
            // too; only this visit's counts, as the day of the examination.
            match &parsed {
                Row::Visits(_, date) => dates.extend(date.map(|d| (1, d))),
                _ => dates.extend(labelled_date(&text)),
            }
            let above = loose_title.take();
            match parsed {
                Row::Visits(visits, _) => {
                    // The category column beside such a table wraps (`血常` /
                    // `规`): its pieces are not titles.
                    table = Table { visits: Some(visits), ..Table::default() };
                }
                Row::Header(ref_first) => {
                    // Under `上次 … 本次 …` the header names the result
                    // column once per visit; any other header starts an
                    // ordinary table.
                    if value_columns(row) < 2 {
                        table.visits = None;
                    }
                    table.ref_first = ref_first;
                    // `血脂二号 …        预览报告 〉` right above the header:
                    // a title with a link beside it.
                    if let (Some(title), None) = (above, &table.visits) {
                        table.specimen = specimen_of(&title);
                        table.panel = Some(title);
                    }
                }
                // Beside a comparison a short line is a piece of the wrapped
                // category, unless an ordinary table's header comes next.
                Row::Section(title) if table.visits.is_some() => loose_title = Some(title),
                Row::Section(title) => {
                    table.specimen = specimen_of(&title);
                    table.panel = Some(title);
                }
                Row::Result(r) => {
                    let built = build(&r, page, &alt, exact, &table, dict);
                    // A title counts as a panel once a known analyte sits
                    // under it; anything else may be a line of prose.
                    let known = match &built {
                        Some(Built::Result(res)) => res.loinc.is_some(),
                        Some(Built::Blank(b)) => b.loinc.is_some(),
                        None => false,
                    };
                    if let (true, Some(p)) = (known, &table.panel) {
                        if !panels.contains(p) {
                            panels.push(p.clone());
                        }
                    }
                    let place = result_order.len() + blank.len();
                    match built {
                        Some(Built::Result(res)) => {
                            result_order.push(place);
                            compared.push(r.compared);
                            results.push(*res);
                        }
                        Some(Built::Blank(b)) => blank.push((place, b)),
                        None => {}
                    }
                }
                Row::Other => loose_title = leading_title(row, dict),
            }
        }
    }
    dates.sort_by_key(|(priority, _)| *priority);
    // A comparison table repeats what the report's own tables show. Where a
    // result has a row of its own, that row stands and the copy goes.
    if compared.iter().any(|c| *c) {
        let key = |r: &LabResult| r.loinc.clone().unwrap_or_else(|| labs::name_key(&r.analyte_name));
        let own: Vec<String> = results.iter().zip(&compared).filter(|(_, c)| !**c).map(|(r, _)| key(r)).collect();
        let keep: Vec<bool> = results.iter().zip(&compared).map(|(r, c)| !*c || !own.contains(&key(r))).collect();
        let mut kept = keep.iter();
        results.retain(|_| *kept.next().expect("one flag per result"));
        let mut kept = keep.iter();
        result_order.retain(|_| *kept.next().expect("one flag per result"));
    }
    // A table that shows no value anywhere has none to misread: where OCR
    // made something up for an empty cell, the row is empty like the rest.
    if !blank.is_empty() && results.iter().all(|r: &LabResult| r.value.is_none() && r.confidence == 0.0) {
        let emptied = results.drain(..).map(|r| BlankRow { analyte_name: r.analyte_name, loinc: r.loinc, page: r.page, panel: r.panel });
        blank.extend(result_order.drain(..).zip(emptied));
        blank.sort_by_key(|(place, _)| *place);
    }
    let blank: Vec<BlankRow> = blank.into_iter().map(|(_, b)| b).collect();
    let language = lang
        .map(str::to_string)
        .or_else(|| Some(if cjk * 4 >= latin.max(1) { "zh" } else { "en" }.to_string()));
    let study = (results.is_empty() && blank.is_empty()).then(|| viewer.study()).flatten();
    let kind = if study.is_some() {
        Some("imaging_study")
    } else if !results.is_empty() || !blank.is_empty() {
        Some("lab_report")
    } else {
        None
    };
    if let Some(facility) = study.as_ref().and_then(|s| s.facility.clone()) {
        provider = Some(facility);
    }
    LabExtraction {
        report: ReportInfo {
            issued_at: dates.first().map(|(_, d)| d.to_string()),
            provider,
            language,
            kind: kind.map(str::to_string),
            capture: screenshot.then(|| "screenshot".to_string()),
            panels,
            study,
        },
        results,
        blank,
    }
}

fn is_cjk(c: char) -> bool {
    ('\u{4E00}'..='\u{9FFF}').contains(&c)
}

/// OCR lines → word cells per line, splitting lines that came without word
/// boxes.
fn line_cells(lines: &[OcrLine]) -> Vec<Vec<Cell>> {
    let mut out = Vec::new();
    for line in lines {
        let mut cells = Vec::new();
        if !line.words.is_empty() {
            cells.extend(line.words.iter().filter(|w| !w.text.trim().is_empty()).map(|w| Cell {
                text: w.text.trim().to_string(),
                bbox: w.bbox,
                conf: w.confidence,
                x: w.bbox[0],
            }));
        } else {
            let parts: Vec<&str> = line.text.split_whitespace().collect();
            let total: usize = parts.iter().map(|p| p.chars().count() + 1).sum();
            let width = line.bbox[2] - line.bbox[0];
            let mut x = line.bbox[0];
            for p in parts {
                let w = width * (p.chars().count() + 1) as f64 / total.max(1) as f64;
                cells.push(Cell { text: p.to_string(), bbox: [x, line.bbox[1], x + w, line.bbox[3]], conf: line.confidence, x });
                x += w;
            }
        }
        if !cells.is_empty() {
            out.push(cells);
        }
    }
    out
}

fn cells(lines: &[OcrLine]) -> Vec<Cell> {
    line_cells(lines).into_iter().flatten().collect()
}

fn union(a: &[f64; 4], b: &[f64; 4]) -> [f64; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

/// Puts table cells that wrap onto a second line back on one row.
///
/// In an app's result card a long name or range takes two lines while the
/// other cells sit centred beside them:
///
/// ```text
/// 低密度脂蛋白胆固
///                    0.00-3.37 mmol/l    3.05mmol/l
/// 醇 LDL-C
/// ```
///
/// Read line by line that is three rows and no result. The two stacked
/// lines are one cell when something sits level with the gap between them
/// (in another column), every line level with the upper one continues in a
/// line level with the lower one, and the two levels are not two complete
/// rows of their own (each with a value).
fn unwrap(lines: Vec<Vec<Cell>>, slope: f64, dict: &Dictionary) -> Vec<Cell> {
    struct Block {
        cells: Vec<Cell>,
        bbox: [f64; 4],
        cy: f64,
        valued: bool,
    }
    let blocks: Vec<Block> = lines
        .into_iter()
        .map(|cells| {
            let bbox = cells.iter().skip(1).fold(cells[0].bbox, |b, c| union(&b, &c.bbox));
            let cy = (bbox[1] + bbox[3]) / 2.0 - slope * (bbox[0] + bbox[2]) / 2.0;
            let valued = cells.iter().any(|c| matches!(classify(&c.text, dict), Tok::Num(_) | Tok::NumFlag(..) | Tok::NumUnit(..)));
            Block { cells, bbox, cy, valued }
        })
        .collect();
    let h = |b: &Block| (b.bbox[3] - b.bbox[1]).max(1.0);
    let w = |b: &Block| (b.bbox[2] - b.bbox[0]).max(1.0);
    let overlap = |a: &Block, b: &Block| a.bbox[2].min(b.bbox[2]) - a.bbox[0].max(b.bbox[0]);
    // `b` is the line right below `a` in the same column.
    let stacked = |a: &Block, b: &Block| {
        let (d, low) = (b.cy - a.cy, h(a).min(h(b)));
        let gap = d - (h(a) + h(b)) / 2.0;
        d > 0.0 && d < 1.8 * h(a).max(h(b)) && gap < 0.8 * low && gap > -0.3 * low && overlap(a, b) >= 0.6 * w(a).min(w(b))
    };

    /// One wrapped row: each upper line with the line that continues it,
    /// and the lines level with the gap between them.
    struct Wrapped {
        pairs: Vec<(usize, usize)>,
        middle: Vec<usize>,
    }
    let n = blocks.len();
    let mut taken = vec![false; n];
    let mut groups: Vec<Wrapped> = Vec::new();
    for a in 0..n {
        for b in 0..n {
            if a == b || taken[a] || taken[b] || !stacked(&blocks[a], &blocks[b]) {
                continue;
            }
            let d = blocks[b].cy - blocks[a].cy;
            let level = |of: usize| (0..n).filter(|&i| (blocks[i].cy - blocks[of].cy).abs() < 0.25 * h(&blocks[of])).collect::<Vec<_>>();
            let (upper, lower) = (level(a), level(b));
            let middle: Vec<usize> =
                (0..n).filter(|&i| blocks[i].cy > blocks[a].cy + 0.25 * d && blocks[i].cy < blocks[b].cy - 0.25 * d).collect();
            let mut pairs = Vec::new();
            let mut used = vec![false; lower.len()];
            for &u in &upper {
                let found = lower.iter().enumerate().find(|(k, &l)| !used[*k] && stacked(&blocks[u], &blocks[l]));
                if let Some((k, &l)) = found {
                    used[k] = true;
                    pairs.push((u, l));
                }
            }
            let wrapped = pairs.len() == upper.len()
                && pairs.len() == lower.len()
                && !middle.is_empty()
                && upper.iter().chain(&lower).chain(&middle).all(|&i| !taken[i])
                && middle.iter().all(|&m| upper.iter().chain(&lower).all(|&x| overlap(&blocks[m], &blocks[x]) <= 0.0))
                && !(upper.iter().any(|&i| blocks[i].valued) && lower.iter().any(|&i| blocks[i].valued));
            if wrapped {
                for &i in upper.iter().chain(&lower).chain(&middle) {
                    taken[i] = true;
                }
                groups.push(Wrapped { pairs, middle });
            }
        }
    }

    let mut out: Vec<Cell> = blocks.iter().enumerate().filter(|(i, _)| !taken[*i]).flat_map(|(_, b)| b.cells.clone()).collect();
    for Wrapped { pairs, middle } in groups {
        let all = pairs.iter().flat_map(|(u, l)| [*u, *l]).chain(middle.iter().copied());
        let bbox = all.map(|i| blocks[i].bbox).reduce(|a, b| union(&a, &b)).expect("a group has lines");
        for (u, l) in pairs {
            let (first, second) = (&blocks[u].cells, &blocks[l].cells);
            let mut joined: Vec<Cell> = first.clone();
            let mut rest = second.iter();
            // A word broken across the lines (`…胆固` / `醇 LDL-C`) is one word.
            let broken = first.last().and_then(|c| c.text.chars().last()).is_some_and(is_cjk)
                && second.first().and_then(|c| c.text.chars().next()).is_some_and(is_cjk);
            if broken {
                let (tail, head) = (joined.last_mut().expect("a line has cells"), rest.next().expect("a line has cells"));
                *tail = join(tail, head);
            }
            joined.extend(rest.cloned());
            let left = blocks[u].bbox[0].min(blocks[l].bbox[0]);
            for (k, mut c) in joined.into_iter().enumerate() {
                // The whole row's height, so the row groups around its middle.
                c.bbox = [c.bbox[0], bbox[1], c.bbox[2], bbox[3]];
                c.x = left + k as f64 * 1e-3;
                out.push(c);
            }
        }
        out.extend(middle.iter().flat_map(|&m| blocks[m].cells.clone()));
    }
    out
}

/// Median slope between horizontally adjacent words: the page's rotation.
fn skew(cells: &[Cell]) -> f64 {
    let mut slopes = Vec::new();
    for a in cells {
        let next = cells
            .iter()
            .filter(|b| b.bbox[0] > a.bbox[2] && (b.cy() - a.cy()).abs() < a.h() * 0.7)
            .min_by(|x, y| x.bbox[0].total_cmp(&y.bbox[0]));
        if let Some(b) = next {
            let dx = b.cx() - a.cx();
            if dx > a.h() * 2.0 {
                slopes.push((b.cy() - a.cy()) / dx);
            }
        }
    }
    if slopes.len() < 5 {
        return 0.0;
    }
    slopes.sort_by(f64::total_cmp);
    slopes[slopes.len() / 2].clamp(-0.1, 0.1)
}

fn group_rows(lines: Vec<Vec<Cell>>, dict: &Dictionary) -> Vec<Vec<Cell>> {
    let s = skew(&lines.iter().flatten().cloned().collect::<Vec<_>>());
    let mut cells = unwrap(lines, s, dict);
    let key = |c: &Cell| c.cy() - s * c.cx();
    cells.sort_by(|a, b| key(a).total_cmp(&key(b)));
    let mut rows: Vec<(f64, f64, Vec<Cell>)> = Vec::new();
    for c in cells {
        let (y, h) = (key(&c), c.h());
        if let Some((cy, ch, row)) = rows.last_mut() {
            if (y - *cy).abs() < 0.5 * ch.max(h) {
                *cy = (*cy * row.len() as f64 + y) / (row.len() + 1) as f64;
                *ch = ch.max(h);
                row.push(c);
                continue;
            }
        }
        rows.push((y, h, vec![c]));
    }
    rows.into_iter()
        .map(|(_, _, mut row)| {
            row.sort_by(|a, b| a.x.total_cmp(&b.x));
            merge_cells(row, dict)
        })
        .collect()
}

fn is_range_op(s: &str) -> bool {
    matches!(labs::fold(s).trim(), "<" | ">" | "≤" | "≥" | "<=" | ">=" | "≦" | "≧")
}

fn is_dash(s: &str) -> bool {
    matches!(labs::fold(s).trim(), "-" | "~")
}

fn join(a: &Cell, b: &Cell) -> Cell {
    Cell { text: format!("{}{}", a.text, b.text), bbox: union(&a.bbox, &b.bbox), conf: a.conf.min(b.conf), x: a.x.min(b.x) }
}

/// Re-joins ranges and units that OCR split into several words
/// (`3.5 - 9.5`, `< 5.20`, `×10⁹ /L`).
fn merge_cells(row: Vec<Cell>, dict: &Dictionary) -> Vec<Cell> {
    let mut out: Vec<Cell> = Vec::new();
    let close = |a: &Cell, b: &Cell| b.bbox[0] - a.bbox[2] < 1.5 * a.h().max(b.h());
    let mut i = 0;
    while i < row.len() {
        let c = &row[i];
        if let (Some(d), Some(e)) = (row.get(i + 1), row.get(i + 2)) {
            if labs::parse_number(&c.text).is_some() && is_dash(&d.text) && labs::parse_number(&e.text).is_some() && close(c, d) && close(d, e) {
                out.push(join(&join(c, d), e));
                i += 3;
                continue;
            }
        }
        if let Some(d) = row.get(i + 1) {
            let both = format!("{}{}", c.text, d.text);
            let range = close(c, d)
                && labs::parse_range(&both).is_some_and(|r| r.low.is_some() || r.high.is_some())
                && (is_range_op(&c.text) || c.text.ends_with(['-', '~']) || d.text.starts_with(['-', '~']));
            let unit = close(c, d)
                && dict.normalize_unit(&both).is_some()
                && (dict.normalize_unit(&c.text).is_none() || dict.normalize_unit(&d.text).is_none());
            if range || unit {
                out.push(join(c, d));
                i += 2;
                continue;
            }
        }
        out.push(c.clone());
        i += 1;
    }
    out
}

#[derive(Debug, Clone)]
enum Tok {
    Text,
    Num(PrintedNumber),
    NumFlag(PrintedNumber, String),
    /// A value with its unit attached, and sometimes its flag: `0.875mmol/l↓`.
    NumUnit(PrintedNumber, String, Option<String>),
    Flag(String),
    Unit,
    Range(RefRange),
    Qual,
    Garbled,
}

/// A number with its flag attached: `3.60↑`, `↓98`, `5.9H`, `2.71(H)`. OCR
/// often reads an attached `↑` as `个` or `T`; those count as `↑` (the
/// flag-range check in validation catches a wrong guess).
fn number_with_flag(t: &str) -> Option<(PrintedNumber, String)> {
    let t = labs::fold(t);
    let t = t.trim();
    if let Some((head, tail)) = t.rsplit_once('(') {
        let inner = tail.strip_suffix(')').unwrap_or_default().trim();
        if labs::flag_direction(inner).is_some() {
            return labs::printed_number(head).map(|n| (n, inner.to_string()));
        }
    }
    for (printed, flag) in [("个", "↑"), ("T", "↑")] {
        if let Some(rest) = t.strip_suffix(printed) {
            if let Some(n) = labs::printed_number(rest) {
                return Some((n, flag.to_string()));
            }
        }
    }
    for flag in ["↑↑", "↓↓", "↑", "↓", "*", "HH", "LL", "H", "L"] {
        if let Some(rest) = t.strip_suffix(flag) {
            if let Some(n) = labs::printed_number(rest) {
                return Some((n, flag.to_string()));
            }
        }
        if flag.chars().all(|c| !c.is_ascii_alphabetic()) {
            if let Some(rest) = t.strip_prefix(flag) {
                if let Some(n) = labs::printed_number(rest) {
                    return Some((n, flag.to_string()));
                }
            }
        }
    }
    None
}

/// `3.86mmol/l`, `0.875mmol/l↓`: value, unit as printed, attached flag.
fn number_unit(t: &str, dict: &Dictionary) -> Option<(PrintedNumber, String, Option<String>)> {
    let t = labs::fold(t);
    let t = t.trim();
    for flag in ["↑", "↓"] {
        if let Some(rest) = t.strip_suffix(flag) {
            return dict.split_number_unit(rest).map(|(n, u)| (n, u, Some(flag.to_string())));
        }
    }
    dict.split_number_unit(t).map(|(n, u)| (n, u, None))
}

/// `-mmol/l`: the unit of a range the report left empty.
fn dash_unit(t: &str, dict: &Dictionary) -> bool {
    labs::fold(t).trim().strip_prefix('-').is_some_and(|u| dict.normalize_unit(u).is_some())
}

/// `1.72-`: a number followed by the dash that stands for "no unit".
fn dash_number(t: &str) -> Option<PrintedNumber> {
    labs::fold(t).trim().strip_suffix('-').and_then(labs::printed_number)
}

/// Any printed form of a single value.
fn numeric(t: &str, dict: &Dictionary) -> Option<PrintedNumber> {
    labs::printed_number(t)
        .or_else(|| number_with_flag(t).map(|(n, _)| n))
        .or_else(|| number_unit(t, dict).map(|(n, _, _)| n))
        .or_else(|| dash_number(t))
}

/// Mostly digits but not a number: `3.6O`, `6.2l`.
fn garbled_number(t: &str) -> bool {
    let n = t.chars().count();
    let digits = t.chars().filter(|c| c.is_ascii_digit() || *c == '.' || *c == ',').count();
    t.chars().any(|c| c.is_ascii_digit()) && !t.chars().any(is_cjk) && digits * 10 >= n * 6
}

/// Half of a parenthesis: `(10` and `Items)` in `Urinalysis (10 Items)`.
fn half_parenthesis(t: &str) -> bool {
    (t.starts_with('(') && !t.contains(')')) || (t.ends_with(')') && !t.contains('('))
}

fn classify(text: &str, dict: &Dictionary) -> Tok {
    let t = labs::fold(text);
    let t = t.trim();
    if labs::is_qualitative_text(t) {
        Tok::Qual
    } else if labs::is_flag(t) {
        Tok::Flag(labs::strip_parens(t).to_string())
    } else if let Some(n) = labs::printed_number(t) {
        Tok::Num(n)
    } else if let Some((n, f)) = number_with_flag(t) {
        Tok::NumFlag(n, f)
    } else if dict.normalize_unit(t).is_some() || dash_unit(t, dict) {
        Tok::Unit
    } else if let Some(r) = labs::parse_range(t) {
        Tok::Range(r)
    } else if let Some((n, u, f)) = number_unit(t, dict) {
        Tok::NumUnit(n, u, f)
    } else if half_parenthesis(t) {
        Tok::Text
    } else if garbled_number(t) {
        Tok::Garbled
    } else {
        Tok::Text
    }
}

#[derive(Debug)]
enum Value {
    Num(PrintedNumber),
    /// Qualitative (`阴性`) or censored (`<0.10`).
    Text(String),
    Unreadable(String),
    /// The source shows the row without a value: only its unit, or a dash.
    Blank,
}

#[derive(Debug)]
struct ResultRow<'a> {
    name: String,
    value: Value,
    value_cell: Option<&'a Cell>,
    flag: Option<String>,
    unit: Option<&'a Cell>,
    /// The unit printed attached to the value (`mmol/l` of `3.86mmol/l`).
    glued_unit: Option<String>,
    range: Option<(RefRange, &'a Cell)>,
    /// The row reads reference range, then value.
    ref_first: bool,
    /// The row comes from a table with one result column per visit.
    compared: bool,
    cells: &'a [Cell],
}

enum Row<'a> {
    /// The header of a comparison table, with the date of the visit the
    /// report is about.
    Visits(Visits, Option<NaiveDate>),
    /// A table header; true when the reference range is left of the value.
    Header(bool),
    Section(String),
    Result(ResultRow<'a>),
    Other,
}

const HEADER_WORDS: &[&str] = &[
    "项目", "检验项目", "检查项目", "项目名称", "结果", "检验值", "提示", "单位", "参考范围", "参考值", "参考区间", "test",
    "result", "flag", "units", "unit", "reference", "range", "interval",
];
const VALUE_HEADERS: &[&str] = &["检验值", "检测值", "测定值", "结果", "result", "value"];
const RANGE_HEADERS: &[&str] = &["参考", "正常值", "reference", "ref.", "range", "interval"];

/// A header row names both the value and the reference column; which one
/// comes first tells how to read the rows below it.
fn header_layout(row: &[Cell]) -> Option<bool> {
    if row.len() > 8 || row.iter().any(|c| c.text.chars().any(|ch| ch.is_ascii_digit() || ch == ':' || ch == '：')) {
        return None;
    }
    let column = |words: &[&str]| {
        row.iter()
            .find(|c| {
                let t = labs::fold(&c.text).to_lowercase();
                t.chars().count() <= 16 && words.iter().any(|w| t.contains(w))
            })
            .map(Cell::cx)
    };
    let (value, range) = (column(VALUE_HEADERS)?, column(RANGE_HEADERS)?);
    Some(range < value)
}

/// How many cells of a header row name the result column.
fn value_columns(row: &[Cell]) -> usize {
    row.iter()
        .filter(|c| {
            let t = labs::fold(&c.text).to_lowercase();
            t.chars().count() <= 16 && VALUE_HEADERS.iter().any(|w| t.contains(w))
        })
        .count()
}

const CURRENT_VISIT: &[&str] = &["本次"];
const EARLIER_VISIT: &[&str] = &["上次", "前次", "上一次"];

/// `上次（2025-03-04） 本次（2026-03-10）`: the header of a table that puts
/// this visit's results beside an earlier visit's. Each visit is a short
/// cell of its own; a sentence that mentions both is one long cell.
fn visits_header(row: &[Cell]) -> Option<(Visits, Option<NaiveDate>)> {
    if row.len() > 6 || row.iter().any(|c| c.text.chars().count() > 24) {
        return None;
    }
    let named = |c: &Cell, words: &[&str]| words.iter().any(|w| c.text.contains(w));
    let mut current = row.iter().filter(|c| named(c, CURRENT_VISIT) && !named(c, EARLIER_VISIT));
    let (this, None) = (current.next()?, current.next()) else { return None };
    let earlier: Vec<&Cell> = row.iter().filter(|c| named(c, EARLIER_VISIT) && !named(c, CURRENT_VISIT)).collect();
    if earlier.is_empty() {
        return None;
    }
    let left = earlier.iter().fold(this.bbox[0], |x, c| x.min(c.bbox[0]));
    let visits = Visits { current: this.cx(), earlier: earlier.iter().map(|c| c.cx()).collect(), left };
    Some((visits, find_date(&labs::fold(&this.text))))
}

/// Whether the cells follow each other like the words of one line (rather
/// than sitting in separate columns).
fn contiguous(row: &[Cell]) -> bool {
    row.windows(2).all(|w| w[1].bbox[0] - w[0].bbox[2] < 1.2 * w[0].h().max(w[1].h()))
}

/// The row as a section or panel title, if it reads like one.
fn title(row: &[Cell]) -> Option<String> {
    let folded = labs::fold(&row.iter().map(|c| c.text.as_str()).collect::<Vec<_>>().join(" ")).trim().to_string();
    let is_header = row.iter().all(|c| HEADER_WORDS.contains(&labs::fold(&c.text).to_lowercase().trim()));
    if folded.contains(':') || is_header {
        return None;
    }
    // A title is not a sentence.
    if folded.ends_with(['.', '。', ',', '，', ';', '；']) {
        return None;
    }
    let chars = folded.chars().count();
    let short = row.len() <= 2 && chars <= 16;
    let one_line = contiguous(row) && row.len() <= 8 && chars <= MAX_PANEL;
    (short || one_line).then_some(folded)
}

/// The text a row starts with, when the row is not a title by itself:
/// `血脂二号（TG、TC、HDL、LDL）` with a `预览报告 〉` link at the far right.
fn leading_title(row: &[Cell], dict: &Dictionary) -> Option<String> {
    let run = row.windows(2).position(|w| !contiguous(w)).map_or(row.len(), |i| i + 1);
    let lead = &row[..run];
    (run < row.len() && lead.iter().all(|c| matches!(classify(&c.text, dict), Tok::Text))).then(|| title(lead)).flatten()
}

fn specimen_of(title: &str) -> Specimen {
    let t = title.to_lowercase();
    if (t.contains('尿') && (t.contains("常规") || t.contains("分析") || t.contains("检查"))) || t.contains("urin") {
        Specimen::Urine
    } else if t.contains('粪') || t.contains("大便") || t.contains("便常规") || t.contains("stool") || t.contains("fecal") || t.contains("faecal")
    {
        Specimen::Other
    } else {
        Specimen::Blood
    }
}

fn parse_row<'a>(row: &'a [Cell], table: &Table, dict: &Dictionary) -> Row<'a> {
    if let Some((visits, date)) = visits_header(row) {
        return Row::Visits(visits, date);
    }
    if let Some(ref_first) = header_layout(row) {
        return Row::Header(ref_first);
    }
    let toks: Vec<Tok> = row.iter().map(|c| classify(&c.text, dict)).collect();
    if let Some(visits) = &table.visits {
        return parse_compared(row, &toks, visits);
    }
    let mut i = 0;
    let mut name = Vec::new();
    while i < row.len() && matches!(toks[i], Tok::Text) {
        name.push(row[i].text.as_str());
        i += 1;
    }
    if name.is_empty() {
        return Row::Other;
    }
    let joined = name.join(" ");
    if i == row.len() {
        return title(row).map_or(Row::Other, Row::Section);
    }
    if reference_first(&toks[i..], &row[i..], table, dict) {
        return parse_reference_first(row, &toks, joined, i);
    }

    let mut flag = None;
    while i < row.len() {
        if let Tok::Flag(f) = &toks[i] {
            flag = Some(f.clone());
            i += 1;
        } else {
            break;
        }
    }
    let Some(tok) = toks.get(i) else { return Row::Other };
    let mut glued_unit = None;
    let (value, value_cell) = match tok {
        Tok::Num(n) => (Value::Num(n.clone()), Some(&row[i])),
        Tok::NumFlag(n, f) => {
            flag = Some(f.clone());
            (Value::Num(n.clone()), Some(&row[i]))
        }
        Tok::NumUnit(n, u, f) => {
            flag = f.clone().or(flag);
            glued_unit = Some(u.clone());
            (Value::Num(n.clone()), Some(&row[i]))
        }
        Tok::Qual => (Value::Text(labs::fold(&row[i].text).trim().to_string()), Some(&row[i])),
        Tok::Range(r) if r.low.is_none() || r.high.is_none() => (Value::Text(r.text.clone()), Some(&row[i])),
        Tok::Garbled => (Value::Unreadable(row[i].text.clone()), Some(&row[i])),
        // OCR dropped the value (a lone `6` often vanishes): keep the row
        // so a known analyte still reaches the review queue.
        Tok::Unit | Tok::Range(_) => (Value::Unreadable(String::new()), None),
        _ => return Row::Other,
    };
    if value_cell.is_some() {
        i += 1;
    }

    let mut unit = None;
    let mut range = None;
    for (tok, cell) in toks[i..].iter().zip(&row[i..]) {
        match tok {
            Tok::Flag(f) if flag.is_none() => flag = Some(f.clone()),
            Tok::Unit if unit.is_none() && glued_unit.is_none() => unit = Some(cell),
            Tok::Range(r) => range = Some((r.clone(), cell)),
            Tok::Qual if matches!(value, Value::Text(_)) => {
                range = labs::parse_range(&cell.text).map(|r| (r, cell));
            }
            _ => {}
        }
    }
    Row::Result(ResultRow { name: joined, value, value_cell, flag, unit, glued_unit, range, ref_first: false, compared: false, cells: row })
}

/// A dash that stands for "nothing here".
fn placeholder(t: &str) -> bool {
    let t = t.trim();
    !t.is_empty() && t.chars().all(|c| matches!(c, '-' | '—' | '–' | '－' | '‐' | '―' | '/'))
}

/// Reads a row of a comparison table: the value and reference range of the
/// visit the report is about, by where its columns sit. What an earlier
/// visit showed belongs to that visit's own report and is never taken; an
/// arrow in such a table says which way a value moved, not that it is
/// outside its range, so it is no flag.
///
/// ```text
/// 白细胞计数   5.63  3.5--9.5   6.08  3.5--9.5   10^9/L
/// 肌酸激酶—          —          141   40--200    U/L
/// ```
fn parse_compared<'a>(row: &'a [Cell], toks: &[Tok], visits: &Visits) -> Row<'a> {
    let dashes: &[char] = &['-', '—', '–', '－', '‐', '―'];
    let mut i = 0;
    let mut name = Vec::new();
    while i < row.len() && matches!(toks[i], Tok::Text) && row[i].bbox[0] < visits.left {
        // An earlier visit's empty cell may be glued to the name.
        name.push(row[i].text.trim_end_matches(dashes));
        i += 1;
    }
    let joined = name.join(" ").trim().to_string();
    if joined.is_empty() {
        return Row::Other;
    }
    if i == row.len() {
        return title(row).map_or(Row::Other, Row::Section);
    }
    // This visit's cells in reading order: its result, then its range.
    let mine: Vec<(&Tok, &Cell)> = toks[i..]
        .iter()
        .zip(&row[i..])
        .filter(|(tok, cell)| visits.current(cell) && (placeholder(&cell.text) || !matches!(tok, Tok::Unit | Tok::Flag(_) | Tok::Text)))
        .collect();
    let Some((tok, cell)) = mine.first().copied() else { return Row::Other };
    let mut flag = None;
    let mut glued_unit = None;
    let value = match tok {
        _ if placeholder(&cell.text) => return Row::Other,
        Tok::Num(n) => Value::Num(n.clone()),
        Tok::NumFlag(n, f) => {
            flag = Some(f.clone());
            Value::Num(n.clone())
        }
        Tok::NumUnit(n, u, f) => {
            flag = f.clone();
            glued_unit = Some(u.clone());
            Value::Num(n.clone())
        }
        Tok::Qual => Value::Text(labs::fold(&cell.text).trim().to_string()),
        // `<1.50` with its range after it is a censored value; alone it
        // may as well be the range of a result that is not there.
        Tok::Range(r) if mine.len() >= 2 && (r.low.is_none() || r.high.is_none()) => Value::Text(r.text.clone()),
        Tok::Garbled => Value::Unreadable(cell.text.clone()),
        _ => return Row::Other,
    };
    let range = mine[1..].iter().find_map(|(tok, cell)| match tok {
        Tok::Range(r) => Some((r.clone(), *cell)),
        Tok::Qual if matches!(value, Value::Text(_)) && !placeholder(&cell.text) => labs::parse_range(&cell.text).map(|r| (r, *cell)),
        _ => None,
    });
    let unit = if glued_unit.is_some() { None } else { toks[i..].iter().zip(&row[i..]).find(|(t, _)| matches!(t, Tok::Unit)).map(|(_, c)| c) };
    Row::Result(ResultRow { name: joined, value, value_cell: Some(cell), flag, unit, glued_unit, range, ref_first: false, compared: true, cells: row })
}

/// Whether the cells after the name read reference range, then value. The
/// header says so, or the row does: a range followed by a number, or a range
/// and two units with no number (a row shown without its value).
fn reference_first(toks: &[Tok], cells: &[Cell], table: &Table, dict: &Dictionary) -> bool {
    if table.ref_first {
        return true;
    }
    let one_sided = match &toks[0] {
        Tok::Range(r) => r.low.is_none() || r.high.is_none(),
        Tok::Unit if dash_unit(&cells[0].text, dict) => false,
        _ => return false,
    };
    let later = toks[1..].iter().zip(&cells[1..]);
    // `<0.05 IU/mL 0.05` is a censored value and its cut-off, so after a
    // one-sided range only a value with its own unit counts.
    let value_follows = later.clone().any(|(t, c)| match t {
        Tok::NumUnit(..) => true,
        Tok::Num(_) | Tok::NumFlag(..) => !one_sided,
        Tok::Garbled => !one_sided && dash_number(&c.text).is_some(),
        _ => false,
    });
    let no_value = !later.clone().any(|(t, _)| matches!(t, Tok::Num(_) | Tok::NumFlag(..) | Tok::NumUnit(..) | Tok::Garbled));
    value_follows || (no_value && toks.iter().filter(|t| matches!(t, Tok::Unit)).count() >= 2)
}

/// Reads `name | reference range and its unit | value, unit and flag`.
fn parse_reference_first<'a>(row: &'a [Cell], toks: &[Tok], name: String, start: usize) -> Row<'a> {
    let mut range: Option<(RefRange, &Cell)> = None;
    let mut censored: Option<(RefRange, &Cell)> = None;
    let mut value: Option<(PrintedNumber, &Cell)> = None;
    let mut glued_unit = None;
    let mut flag = None;
    let mut garbled: Option<&Cell> = None;
    let mut quals: Vec<&Cell> = Vec::new();
    // Units before the value belong to the range; one after it to the value.
    let (mut range_units, mut value_unit): (Vec<&Cell>, Option<&Cell>) = (Vec::new(), None);
    for (tok, cell) in toks[start..].iter().zip(&row[start..]) {
        match tok {
            Tok::Range(r) if range.is_none() && value.is_none() => range = Some((r.clone(), cell)),
            Tok::Range(r) if value.is_none() && (r.low.is_none() || r.high.is_none()) => censored = Some((r.clone(), cell)),
            Tok::Num(n) if value.is_none() => value = Some((n.clone(), cell)),
            Tok::NumFlag(n, f) if value.is_none() => {
                value = Some((n.clone(), cell));
                flag = Some(f.clone());
            }
            Tok::NumUnit(n, u, f) if value.is_none() => {
                value = Some((n.clone(), cell));
                glued_unit = Some(u.clone());
                flag = f.clone().or(flag);
            }
            Tok::Garbled if value.is_none() => match dash_number(&cell.text) {
                Some(n) => value = Some((n, cell)),
                None => garbled = Some(cell),
            },
            Tok::Unit if value.is_some() => value_unit = value_unit.or(Some(cell)),
            Tok::Unit => range_units.push(cell),
            Tok::Flag(f) => flag = Some(f.clone()),
            Tok::Qual => quals.push(cell),
            _ => {}
        }
    }
    let dash = |c: &Cell| labs::fold(&c.text).trim() == "-";
    let (value, value_cell) = if let Some((n, cell)) = value {
        (Value::Num(n), Some(cell))
    } else if let Some((r, cell)) = censored {
        (Value::Text(r.text), Some(cell))
    } else if let Some(cell) = quals.last().copied().filter(|c| !dash(c)) {
        // `阴性 | 阴性`: the first is the reference, the last the result.
        if range.is_none() && quals.len() >= 2 {
            range = labs::parse_range(&quals[0].text).map(|r| (r, quals[0]));
        }
        (Value::Text(labs::fold(&cell.text).trim().to_string()), Some(cell))
    } else if let Some(cell) = garbled {
        (Value::Unreadable(cell.text.clone()), Some(cell))
    } else if range_units.len() >= 2 || quals.last().is_some_and(|c| dash(c)) {
        (Value::Blank, None)
    } else {
        (Value::Unreadable(String::new()), None)
    };
    let unit = if glued_unit.is_some() { None } else { value_unit.or(range_units.first().copied()) };
    Row::Result(ResultRow { name, value, value_cell, flag, unit, glued_unit, range, ref_first: true, compared: false, cells: row })
}

/// Second-pass cells at the same spot as `cell`, left to right.
fn overlapping<'a>(cell: &Cell, alt: &'a [Cell]) -> Vec<&'a Cell> {
    let pad = cell.h() * 0.5;
    let inside = |x: f64, y: f64, b: &[f64; 4], p: f64| x >= b[0] - p && x <= b[2] + p && y >= b[1] - p && y <= b[3] + p;
    let mut near: Vec<&Cell> = alt
        .iter()
        .filter(|a| inside(a.cx(), a.cy(), &cell.bbox, pad) || inside(cell.cx(), cell.cy(), &a.bbox, 0.0))
        .collect();
    near.sort_by(|a, b| a.bbox[0].total_cmp(&b.bbox[0]));
    near
}

/// Do the two passes agree on this cell? `Some(false)` only when the second
/// pass read a different value there; `None` when it read nothing usable.
fn agrees<T: PartialEq>(cell: &Cell, alt: &[Cell], read: impl Fn(&str) -> Option<T>) -> Option<bool> {
    let ours = read(&cell.text)?;
    let near = overlapping(cell, alt);
    let merged: String = near.iter().map(|a| a.text.as_str()).collect();
    let theirs: Vec<T> = near.iter().filter_map(|a| read(&a.text)).chain(read(&merged)).collect();
    if theirs.is_empty() {
        None
    } else {
        Some(theirs.contains(&ours))
    }
}

/// How a number is printed when the second pass read the same number in other
/// characters (`6.48` for `6,48`, `4.20` for `4.2`): as the surer reading has it.
fn surest_text(n: &PrintedNumber, cell: &Cell, alt: &[Cell], dict: &Dictionary) -> String {
    overlapping(cell, alt)
        .into_iter()
        .filter(|a| a.conf > cell.conf)
        .filter_map(|a| numeric(&a.text, dict).filter(|p| p.value == n.value).map(|p| (a.conf, p.text)))
        .max_by(|(a, _), (b, _)| a.total_cmp(b))
        .map_or_else(|| n.text.clone(), |(_, text)| text)
}

/// Second-pass cells in the row's band between `after` and `before` (x).
fn in_band<'a>(row: &[Cell], alt: &'a [Cell], after: f64, before: f64) -> impl Iterator<Item = &'a Cell> {
    let top = row.iter().map(|c| c.bbox[1]).fold(f64::INFINITY, f64::min);
    let bottom = row.iter().map(|c| c.bbox[3]).fold(f64::NEG_INFINITY, f64::max);
    alt.iter()
        .filter(move |a| a.cy() > top && a.cy() < bottom && a.bbox[0] >= after && a.bbox[2] <= before)
}

/// Digits after the decimal point of the last number in `s`.
fn decimals(s: &str) -> usize {
    let t = labs::fold(s);
    let last = t.rsplit(|c: char| !(c.is_ascii_digit() || c == '.')).find(|p| p.chars().any(|c| c.is_ascii_digit()));
    last.and_then(|p| p.split_once('.')).map_or(0, |(_, frac)| frac.chars().take_while(char::is_ascii_digit).count())
}

fn read_number(s: &str, dict: &Dictionary) -> Option<u64> {
    numeric(s, dict).map(|n| (n.value * 1e6).round() as u64)
}

fn read_range(s: &str) -> Option<(Option<u64>, Option<u64>)> {
    let r = labs::parse_range(s)?;
    let q = |v: Option<f64>| v.map(|v| (v * 1e6).round() as u64);
    (r.low.is_some() || r.high.is_some()).then_some((q(r.low), q(r.high)))
}

/// Confidence of an OCR-read number: exact from a text layer, confirmed by
/// the second pass, contradicted by it, or unconfirmed.
fn checked(cell: &Cell, exact: bool, agreement: Option<bool>) -> f64 {
    if exact {
        return 1.0;
    }
    match agreement {
        Some(true) => 1.0,
        Some(false) => cell.conf.min(0.5),
        None => cell.conf.min(0.85),
    }
}

/// Footnote marks labs put after a name: `谷丙转氨酶 ALT★*`.
fn without_marks(name: &str) -> String {
    let cleaned: String = labs::fold(name).chars().filter(|c| !matches!(c, '★' | '☆' | '▲' | '△' | '※')).collect();
    cleaned
        .split(' ')
        .map(|w| w.trim_end_matches('*'))
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// `总胆红素TBIL` → (`总胆红素`, `TBIL`): the Chinese name and the
/// abbreviation printed after it, with or without a space between.
fn split_scripts(name: &str) -> Option<(String, String)> {
    let chars: Vec<(usize, char)> = name.char_indices().collect();
    let last_cjk = chars.iter().rposition(|(_, c)| is_cjk(*c))?;
    let (at, c) = chars[last_cjk];
    let (head, tail) = name.split_at(at + c.len_utf8());
    tail.chars().any(|c| c.is_ascii_alphabetic()).then(|| (head.trim().to_string(), tail.trim().to_string()))
}

/// Maps a printed name to an analyte: the whole name, then its parts
/// (`白细胞计数 WBC`, `总胆红素TBIL`). A part that is a known name counts
/// before a near miss of the whole. When the parts name different analytes
/// (`单核细胞 MONO#`: the Chinese name alone is the percentage, the
/// abbreviation the count), the one the printed unit fits wins.
fn match_printed<'d>(dict: &'d Dictionary, name: &str, urine: bool, unit_fits: impl Fn(&Analyte) -> bool) -> Option<(&'d Analyte, NameMatch)> {
    let whole = dict.match_name(name, urine);
    let mut parts: Vec<String> = Vec::new();
    if let Some((head, tail)) = split_scripts(name) {
        parts.extend([head, tail]);
    }
    let words: Vec<&str> = name.split(' ').collect();
    if (2..=3).contains(&words.len()) {
        parts.extend(words.iter().map(|w| w.to_string()));
    }
    let matches: Vec<_> = whole.into_iter().chain(parts.iter().filter_map(|p| dict.match_name(p, urine))).collect();
    let exact: Vec<&'d Analyte> = matches.iter().filter(|(_, m)| *m == NameMatch::Exact).map(|(a, _)| *a).collect();
    match exact.iter().find(|a| unit_fits(a)).or(exact.first()) {
        Some(a) => Some((*a, NameMatch::Exact)),
        None => matches.first().copied(),
    }
}

enum Built {
    Result(Box<LabResult>),
    Blank(BlankRow),
}

fn build(r: &ResultRow<'_>, page: &OcrPage, alt: &[Cell], exact: bool, table: &Table, dict: &Dictionary) -> Option<Built> {
    // Remarks and instructions are never lab rows, whatever words they contain.
    let name = without_marks(&r.name);
    let length = name.chars().count();
    if length > MAX_NAME {
        return None;
    }
    let unit_fits = |a: &Analyte| {
        let printed = r.glued_unit.as_deref().or(r.unit.map(|c| c.text.as_str()));
        printed.and_then(|p| dict.normalize_unit(p)).is_some_and(|u| a.factor(u).is_some())
    };
    let matched = match table.specimen {
        Specimen::Blood => match_printed(dict, &name, false, unit_fits),
        // In a urinalysis `白细胞 neg` is not a blood count. A blood analyte
        // only counts there with a unit of its own, which a dipstick row
        // never has (a missed section title must not hide blood results).
        Specimen::Urine => match_printed(dict, &name, true, unit_fits).filter(|(a, _)| a.urine || unit_fits(a)),
        Specimen::Other => None,
    };
    // An unknown name needs a unit column or a range to count as a lab row.
    // A unit glued to a number is not enough: `腰臀比偏高 31.0%` is a
    // sentence from the summary page.
    if matched.is_none() && (r.unit.is_none() && r.range.is_none() || length > MAX_UNKNOWN_NAME) {
        return None;
    }
    let name_c: f64 = match matched {
        Some((_, NameMatch::Exact)) => 1.0,
        Some((_, NameMatch::Fuzzy)) => 0.85,
        None => 0.5,
    };
    let analyte = matched.map(|(a, _)| a);
    let panel: Option<String> = table.panel.as_ref().map(|p| p.chars().take(MAX_PANEL).collect());
    if matches!(r.value, Value::Blank) {
        return Some(Built::Blank(BlankRow { analyte_name: name.chars().take(80).collect(), loinc: analyte.map(|a| a.code.clone()), page: page.page, panel }));
    }
    if matches!(&r.value, Value::Unreadable(t) if t.is_empty()) && analyte.is_none() {
        return None;
    }
    let name_end = r.cells.iter().take_while(|c| r.value_cell.is_none_or(|v| !std::ptr::eq(*c, v))).fold(0.0, |x: f64, c| x.max(c.bbox[2]));

    let words = |t: &str| (None, Some(t.to_string()), Some(t.to_string()));
    let ((value, value_text, value_as_printed), value_c) = match &r.value {
        Value::Num(n) => {
            let cell = r.value_cell.expect("numeric values have a cell");
            let mut c = checked(cell, exact, agrees(cell, alt, |s| read_number(s, dict)));
            // `5.77↑` read as `5.771`: a digit or two more than the printed
            // range suggests an attached flag that OCR turned into a digit.
            // (Many more is an unrounded ratio, printed as computed.)
            let range_decimals = r.range.as_ref().map_or(2, |(rr, _)| decimals(&rr.text));
            let extra = decimals(&cell.text).saturating_sub(range_decimals);
            if !exact && decimals(&cell.text) >= 3 && (2..=3).contains(&extra) {
                c = c.min(0.6);
            }
            let text = if exact { n.text.clone() } else { surest_text(n, cell, alt, dict) };
            ((Some(n.value), None, Some(text)), c)
        }
        Value::Text(t) if labs::is_qualitative_text(t) => (words(t), 1.0),
        Value::Text(t) => {
            let cell = r.value_cell.expect("text values have a cell");
            (words(t), checked(cell, exact, agrees(cell, alt, read_range)))
        }
        Value::Unreadable(t) => {
            // The second pass may have read what the first could not; a
            // single reading is never trusted on its own (confidence ≤ 0.85).
            let first = r.unit.map(|c| c.bbox[0]).or(r.range.as_ref().map(|(_, c)| c.bbox[0])).unwrap_or(f64::INFINITY);
            let from_alt = if exact {
                None
            } else {
                let start = if t.is_empty() { name_end } else { r.value_cell.map_or(name_end, |c| c.bbox[0] - 1.0) };
                // With the range first, the value is right of everything read.
                let (start, first) = if r.ref_first && t.is_empty() {
                    (r.cells.iter().fold(name_end, |x, c| x.max(c.bbox[2])), f64::INFINITY)
                } else {
                    (start, first)
                };
                in_band(r.cells, alt, start, first).find_map(|c| {
                    labs::printed_number(&c.text).or_else(|| number_with_flag(&c.text).map(|(n, _)| n)).map(|n| (n, c.conf))
                })
            };
            match from_alt {
                Some((n, c)) => ((Some(n.value), None, Some(n.text)), c.min(0.85)),
                None if t.is_empty() => ((None, None, None), 0.0),
                None => (words(t), 0.0),
            }
        }
        Value::Blank => unreachable!("blank rows returned above"),
    };
    // A unit or flag the first pass misread (`UIL` for `U/L`) or missed: the
    // English-only pass reads Latin text better. A unit is only taken from
    // it when it is valid for this analyte.
    let after = r.value_cell.map_or(r.cells[0].bbox[2], |c| c.bbox[2]);
    let before = r.range.as_ref().map(|(_, c)| c.bbox[0]).filter(|x| *x > after).unwrap_or(f64::INFINITY);
    let unit_text = r.glued_unit.clone().or_else(|| r.unit.map(|c| c.text.trim().trim_start_matches('-').to_string())).or_else(|| {
        let a = analyte.filter(|a| !a.qualitative)?;
        in_band(r.cells, alt, after, before)
            .find(|c| dict.normalize_unit(&c.text).is_some_and(|u| a.factor(u).is_some()))
            .map(|c| c.text.trim().to_string())
    });
    let flag = r.flag.clone().or_else(|| {
        if r.compared {
            return None;
        }
        let taken: Vec<&Cell> = r.unit.into_iter().chain(r.range.as_ref().map(|(_, c)| *c)).collect();
        in_band(r.cells, alt, after, f64::INFINITY)
            .filter(|c| !taken.iter().any(|t| c.cx() >= t.bbox[0] && c.cx() <= t.bbox[2]))
            .find(|c| matches!(labs::fold(&c.text).trim(), "↑" | "↓" | "H" | "L"))
            .map(|c| labs::fold(&c.text).trim().to_string())
    });
    let unit_c = match unit_text.as_deref() {
        None => 1.0,
        Some(text) => match dict.normalize_unit(text) {
            Some(u) if analyte.is_some_and(|a| a.factor(u).is_some()) => 1.0,
            Some(_) if exact => 1.0,
            Some(_) if r.glued_unit.is_some() => r.value_cell.map_or(0.85, |c| c.conf),
            Some(_) => r.unit.map_or(0.85, |c| c.conf),
            None => 0.3,
        },
    };
    // A range the second pass did not read keeps the first pass's own
    // confidence; one it read differently is doubtful.
    let range_c = match &r.range {
        None => 1.0,
        Some((rr, _)) if rr.low.is_none() && rr.high.is_none() => 1.0,
        Some(_) if exact => 1.0,
        Some((_, cell)) => match agrees(cell, alt, read_range) {
            Some(true) => 1.0,
            Some(false) => cell.conf.min(0.5),
            None => cell.conf,
        },
    };
    let compared_c = if r.compared { COMPARED_CONFIDENCE } else { 1.0 };
    let confidence = (name_c.min(value_c).min(unit_c).min(range_c).min(compared_c) * 100.0).round() / 100.0;

    let bbox = r.cells.iter().skip(1).fold(r.cells[0].bbox, |b, c| union(&b, &c.bbox));
    let (ref_low, ref_high, ref_text) = match &r.range {
        Some((rr, _)) => (rr.low, rr.high, Some(rr.text.clone())),
        None => (None, None, None),
    };
    Some(Built::Result(Box::new(LabResult {
        analyte_name: name.chars().take(80).collect(),
        loinc: analyte.map(|a| a.code.clone()),
        value,
        value_text,
        value_as_printed,
        unit: unit_text,
        ref_low,
        ref_high,
        flag_as_printed: flag,
        page: page.page,
        bbox: bbox.map(|v| (v * 100.0).round() / 100.0),
        confidence,
        ref_text,
        panel,
        specimen: match table.specimen {
            Specimen::Blood => None,
            Specimen::Urine => Some("urine".to_string()),
            Specimen::Other => Some("other".to_string()),
        },
    })))
}

const PROVIDER_WORDS: &[&str] = &[
    "医院", "体检中心", "中心", "诊所", "门诊", "检验所", "实验室", "卫生院", "clinic", "hospital", "medical", "laborator",
    "health", "centre", "center", "diagnostic",
];

fn looks_like_provider(text: &str) -> bool {
    let t = labs::fold(text).to_lowercase();
    !t.contains(':') && find_date(&t).is_none() && PROVIDER_WORDS.iter().any(|w| t.contains(w))
}

/// The provider named at the top of the first page: the first of its
/// topmost lines that reads like one. A line, not a row: on a cover page the
/// clinic's name sits level with `姓名：…` in the next column.
fn find_provider(page: &OcrPage) -> Option<String> {
    let mut lines: Vec<&OcrLine> = page.lines.iter().collect();
    lines.sort_by(|a, b| (a.bbox[1] + a.bbox[3]).total_cmp(&(b.bbox[1] + b.bbox[3])));
    lines.iter().take(12).find(|l| looks_like_provider(&l.text)).map(|l| labs::fold(&l.text).trim().to_string())
}

/// `20:14` at the top left of a tall image: a phone's status bar, so the
/// file is a screenshot. The clock is when it was captured and says nothing
/// about the results.
fn has_status_bar(page: &OcrPage) -> bool {
    let clock = |t: &str| {
        let d: Vec<char> = t.trim().chars().take(5).collect();
        let (h, m) = match d.as_slice() {
            [a, b, ':', c, e] => (format!("{a}{b}"), format!("{c}{e}")),
            [a, ':', c, e, ..] => (a.to_string(), format!("{c}{e}")),
            _ => return false,
        };
        h.parse::<u32>().is_ok_and(|h| h < 24) && m.parse::<u32>().is_ok_and(|m| m < 60)
    };
    page.height > page.width * 1.5
        && page.lines.iter().any(|l| l.bbox[3] < page.height * 0.05 && l.bbox[0] < page.width * 0.4 && clock(&l.text))
}

/// Labels an imaging viewer overlays on a study (DICOM tags).
const VIEWER_LABELS: &[&str] = &[
    "检查编号", "检查时间", "窗宽", "窗位", "序列号", "图像号", "框架编号", "设备厂家", "设备型号", "层厚", "像素间距", "缩放系数",
    "accession", "study time", "window width", "series number", "image number", "manufacturer", "slice thickness", "pixel spacing",
];

/// Longest overlay value kept (it is untrusted document text).
const MAX_STUDY_FIELD: usize = 60;

/// What an imaging viewer's overlay says about the study on screen.
#[derive(Debug, Default)]
struct Viewer {
    seen: Vec<&'static str>,
    study: ImagingStudy,
}

impl Viewer {
    fn read(&mut self, line: &str) {
        let folded = labs::fold(line);
        let lower = folded.to_lowercase();
        for label in VIEWER_LABELS {
            if lower.contains(label) && !self.seen.contains(label) {
                self.seen.push(label);
            }
        }
        let Some((label, value)) = folded.split_once(':') else { return };
        let (label, value) = (label.trim().to_lowercase(), value.trim());
        if value.is_empty() {
            return;
        }
        let printed = || Some(value.chars().take(MAX_STUDY_FIELD).collect::<String>());
        let field = if label.ends_with("检查编号") || label.ends_with("accession") {
            &mut self.study.accession
        } else if label.ends_with("检查时间") || label.ends_with("study time") {
            // `10:41:07`, also when OCR reads a colon as a dash.
            let digits: Vec<&str> = value.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).collect();
            if let [h, m, s] = digits.as_slice() {
                if h.len() == 2 && m.len() == 2 && s.len() == 2 {
                    self.study.time = Some(format!("{h}:{m}:{s}"));
                }
            }
            return;
        } else if label.ends_with("机构") || label.ends_with("institution") {
            &mut self.study.facility
        } else if label.ends_with("设备厂家") || label.ends_with("manufacturer") {
            &mut self.study.device_maker
        } else if label.ends_with("设备型号") || label.ends_with("model") {
            &mut self.study.device_model
        } else {
            return;
        };
        if field.is_none() {
            *field = printed();
        }
    }

    /// The study, when enough of the overlay was there to be sure.
    fn study(&self) -> Option<ImagingStudy> {
        (self.seen.len() >= 3).then(|| self.study.clone())
    }
}

/// Words before a date and how much that date counts as the report's own:
/// lower is better, 4 is a date with no label, 8 a date that is only used
/// when there is no other, 9 never.
const DATE_LABELS: &[(&str, u8)] = &[
    ("报告日期", 0), ("报告时间", 0), ("审核时间", 0), ("审核日期", 0), ("report date", 0), ("reported", 0), ("authorised", 0),
    ("authorized", 0),
    ("体检日期", 1), ("检查日期", 1), ("检验日期", 1), ("exam date", 1), ("examination date", 1), ("test date", 1), ("study date", 1),
    ("采样", 2), ("采集", 2), ("送检", 2), ("collected", 2), ("collection", 2),
    ("打印", 8), ("printed", 8), ("print date", 8),
    ("出生", 9), ("生日", 9), ("birth", 9), ("dob", 9),
    ("日期", 3), ("date", 3),
];

/// The best-labelled date in a row, ranked by the label just before it:
/// the report date first, then the examination date, the collection date,
/// any other date, and last the day the copy was printed. Birth dates never
/// count (a header row can hold both).
fn labelled_date(text: &str) -> Option<(u8, NaiveDate)> {
    let t = labs::fold(text).to_lowercase();
    let dates = find_dates(&t);
    let mut previous = 0;
    let mut best: Option<(u8, NaiveDate)> = None;
    for (pos, date) in dates {
        // The label is whatever sits between the previous date and this one.
        let segment = &t[previous..pos];
        previous = pos;
        let found: Vec<u8> = DATE_LABELS.iter().filter(|(w, _)| segment.contains(w)).map(|(_, p)| *p).collect();
        // `打印日期` is a print date although it contains `日期`.
        let priority = [9, 8].into_iter().find(|p| found.contains(p)).or(found.iter().min().copied()).unwrap_or(4);
        if priority != 9 && best.is_none_or(|(p, _)| priority < p) {
            best = Some((priority, date));
        }
    }
    best
}

const MONTHS: &[&str] = &["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];
const MONTHS_ZH: &[&str] = &["一", "二", "三", "四", "五", "六", "七", "八", "九", "十", "十一", "十二"];

fn find_date(t: &str) -> Option<NaiveDate> {
    find_dates(t).into_iter().next().map(|(_, d)| d)
}

/// Every date in `t` with its byte offset: `2024-06-12`, `2024/6/12`,
/// `2024.06.12`, `2024年6月12日`, `12 Jun 2025`, `Jun 12, 2025` and, as
/// imaging viewers print it, `09-四月-2025`.
fn find_dates(t: &str) -> Vec<(usize, NaiveDate)> {
    let chars: Vec<(usize, char)> = t.char_indices().collect();
    let num_at = |i: usize, max: usize| -> Option<(u32, usize)> {
        let mut j = i;
        while j < chars.len() && j - i < max && chars[j].1.is_ascii_digit() {
            j += 1;
        }
        let s: String = chars[i..j].iter().map(|(_, c)| c).collect();
        s.parse().ok().map(|v| (v, j))
    };
    let mut out = Vec::new();
    for i in 0..chars.len() {
        if i > 0 && chars[i - 1].1.is_ascii_digit() {
            continue;
        }
        // `09-四月-2025`: day, the month as a Chinese numeral, year.
        if let Some((day, j)) = num_at(i, 2) {
            if chars.get(j).is_some_and(|c| c.1 == '-') {
                let end = (j + 1..chars.len()).take(3).find(|&k| chars[k].1 == '月');
                let month = end.and_then(|k| {
                    let name: String = chars[j + 1..k].iter().map(|(_, c)| c).collect();
                    MONTHS_ZH.iter().position(|m| *m == name).map(|m| (m as u32 + 1, k))
                });
                if let Some((month, k)) = month {
                    let year = chars.get(k + 1).filter(|c| c.1 == '-').and_then(|_| num_at(k + 2, 4)).filter(|(_, e)| e - (k + 2) == 4);
                    if let Some(date) = year.and_then(|(y, _)| NaiveDate::from_ymd_opt(y as i32, month, day)) {
                        out.push((chars[i].0, date));
                        continue;
                    }
                }
            }
        }
        let Some((y, j)) = num_at(i, 4) else { continue };
        if j - i != 4 || !(1900..=2100).contains(&y) || j >= chars.len() || !matches!(chars[j].1, '-' | '/' | '.' | '年') {
            continue;
        }
        let Some((m, k)) = num_at(j + 1, 2) else { continue };
        if k >= chars.len() || !matches!(chars[k].1, '-' | '/' | '.' | '月') {
            continue;
        }
        if let Some((d, _)) = num_at(k + 1, 2) {
            if let Some(date) = NaiveDate::from_ymd_opt(y as i32, m, d) {
                out.push((chars[i].0, date));
            }
        }
    }
    let mut words: Vec<(usize, &str)> = Vec::new();
    let mut start = None;
    for (i, c) in t.char_indices().chain(std::iter::once((t.len(), ' '))) {
        match (c.is_ascii_alphanumeric(), start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                words.push((s, &t[s..i]));
                start = None;
            }
            _ => {}
        }
    }
    for (i, (pos, w)) in words.iter().enumerate() {
        let Some(m) = MONTHS.iter().position(|m| w.starts_with(m)) else { continue };
        let num = |k: usize| words.get(k).and_then(|(_, s)| s.parse::<u32>().ok());
        let (day, year, at) = match (i.checked_sub(1).and_then(num), num(i + 1), num(i + 2)) {
            (Some(d), Some(y), _) if y > 1900 => (d, y, words[i - 1].0),
            (_, Some(d), Some(y)) if y > 1900 => (d, y, *pos),
            _ => continue,
        };
        if let Some(date) = NaiveDate::from_ymd_opt(year as i32, m as u32 + 1, day) {
            out.push((at, date));
        }
    }
    out.sort_by_key(|(p, _)| *p);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::OcrWord;

    fn line(y: f64, words: &[(&str, f64)]) -> OcrLine {
        OcrLine {
            text: words.iter().map(|w| w.0).collect::<Vec<_>>().join(" "),
            bbox: [words[0].1, y, 500.0, y + 12.0],
            confidence: 1.0,
            words: words
                .iter()
                .map(|(t, x)| OcrWord { text: t.to_string(), bbox: [*x, y, x + 8.0 * t.chars().count() as f64, y + 12.0], confidence: 1.0 })
                .collect(),
        }
    }

    fn doc(lines: Vec<OcrLine>, source: &str) -> OcrDocument {
        OcrDocument {
            engine: "test".into(),
            engine_version: "1".into(),
            pages: vec![OcrPage { page: 1, width: 595.0, height: 842.0, source: source.into(), lines, alt_lines: None }],
        }
    }

    #[test]
    fn reads_rows_in_any_column_order() {
        let d = doc(
            vec![
                line(20.0, &[("青松健康体检中心（示例）", 200.0)]),
                line(40.0, &[("报告日期：2024年06月12日", 50.0)]),
                line(60.0, &[("血脂", 50.0)]),
                line(80.0, &[("项目", 50.0), ("结果", 250.0), ("提示", 315.0), ("单位", 360.0), ("参考范围", 460.0)]),
                line(100.0, &[("低密度脂蛋白胆固醇(LDL-C)", 50.0), ("3.60", 250.0), ("↑", 315.0), ("mmol/L", 360.0), ("0-3.40", 460.0)]),
                line(120.0, &[("Glucose,", 50.0), ("fasting", 110.0), ("5.3", 250.0), ("3.9", 300.0), ("-", 330.0), ("6.1", 340.0), ("mmol/L", 400.0)]),
                line(140.0, &[("尿常规", 50.0)]),
                line(160.0, &[("葡萄糖(GLU)", 50.0), ("阴性", 250.0), ("阴性", 460.0)]),
                line(180.0, &[("年龄", 50.0), ("44", 250.0), ("岁", 300.0)]),
            ],
            "text_layer",
        );
        let x = extract(&d, None, Dictionary::builtin());
        assert_eq!(x.report.issued_at.as_deref(), Some("2024-06-12"));
        assert_eq!(x.report.provider.as_deref(), Some("青松健康体检中心(示例)"));
        assert_eq!(x.report.language.as_deref(), Some("zh"));
        assert_eq!(x.results.len(), 3, "{:#?}", x.results);
        let ldl = &x.results[0];
        assert_eq!((ldl.loinc.as_deref(), ldl.value, ldl.unit.as_deref()), (Some("13457-7"), Some(3.6), Some("mmol/L")));
        assert_eq!((ldl.ref_low, ldl.ref_high, ldl.flag_as_printed.as_deref()), (Some(0.0), Some(3.4), Some("↑")));
        assert_eq!(ldl.confidence, 1.0);
        let glu = &x.results[1];
        assert_eq!((glu.loinc.as_deref(), glu.ref_low, glu.ref_high), (Some("1558-6"), Some(3.9), Some(6.1)));
        let urine = &x.results[2];
        assert_eq!((urine.loinc.as_deref(), urine.value_text.as_deref()), (Some("25428-4"), Some("阴性")));
    }

    /// One OCR line per call, as Vision returns the cells of an app's card.
    fn page(height: f64, lines: Vec<OcrLine>) -> OcrDocument {
        OcrDocument {
            engine: "test".into(),
            engine_version: "1".into(),
            pages: vec![OcrPage { page: 1, width: 595.0, height, source: "ocr".into(), lines, alt_lines: None }],
        }
    }

    #[test]
    fn reads_app_screenshots_reference_first() {
        let d = page(
            1400.0,
            vec![
                line(2.0, &[("20:1400", 40.0)]),
                line(30.0, &[("肾功一号(UREA,UA,CREA)", 50.0)]),
                line(50.0, &[("项目名称", 50.0), ("参考值", 250.0), ("检验值", 400.0)]),
                // A range that wraps: the name and the value sit level with the gap.
                line(74.0, &[("202.30-416.50", 230.0)]),
                line(81.0, &[("尿酸", 50.0), ("UA", 90.0)]),
                line(81.0, &[("463umol/L", 400.0), ("↑", 480.0)]),
                line(88.0, &[("umol/L", 250.0)]),
                // A name that wraps in the middle of a word.
                line(110.0, &[("低密度脂蛋白胆固", 50.0)]),
                line(117.0, &[("0.00-3.37", 250.0), ("mmol/l", 330.0)]),
                line(117.0, &[("3.05mmol/l", 400.0)]),
                line(124.0, &[("醇", 60.0), ("LDL-C", 75.0)]),
                line(150.0, &[("高密度脂蛋白胆固醇HDL-C", 50.0), (">1.00", 250.0), ("mmol/l", 300.0), ("0.875mmol/l↓", 400.0)]),
                line(180.0, &[("白蛋白/球蛋白比值A/G", 50.0), ("1.20-2.40-", 250.0), ("1.663082437275985663-", 380.0)]),
                // Shown without a value: only the unit is there.
                line(210.0, &[("总胆固醇", 50.0), ("TChol", 90.0), ("0.00-5.60", 250.0), ("mmol/l", 330.0), ("mmol/l", 400.0)]),
                line(240.0, &[("首", 200.0), ("2025-08-21", 220.0)]),
            ],
        );
        let x = extract(&d, None, Dictionary::builtin());
        assert_eq!(x.report.issued_at.as_deref(), Some("2025-08-21"));
        assert_eq!((x.report.kind.as_deref(), x.report.capture.as_deref()), (Some("lab_report"), Some("screenshot")));
        assert_eq!(x.report.panels, ["肾功一号(UREA,UA,CREA)"]);
        let got: Vec<_> = x
            .results
            .iter()
            .map(|r| (r.analyte_name.as_str(), r.loinc.as_deref().unwrap(), r.value.unwrap(), r.unit.as_deref(), r.ref_low, r.ref_high, r.flag_as_printed.as_deref()))
            .collect();
        assert_eq!(
            got,
            [
                ("尿酸 UA", "3084-1", 463.0, Some("umol/L"), Some(202.3), Some(416.5), Some("↑")),
                ("低密度脂蛋白胆固醇 LDL-C", "13457-7", 3.05, Some("mmol/l"), Some(0.0), Some(3.37), None),
                ("高密度脂蛋白胆固醇HDL-C", "2085-9", 0.875, Some("mmol/l"), Some(1.0), None, Some("↓")),
                ("白蛋白/球蛋白比值A/G", "1759-0", 1.663_082_437_275_985_7, None, Some(1.2), Some(2.4), None),
            ]
        );
        // The ratio is printed with more digits than its number can hold.
        let printed: Vec<_> = x.results.iter().map(|r| r.value_as_printed.as_deref().unwrap()).collect();
        assert_eq!(printed, ["463", "3.05", "0.875", "1.663082437275985663"]);
        assert!(x.results.iter().all(|r| r.panel.as_deref() == Some("肾功一号(UREA,UA,CREA)")));
        let blank: Vec<_> = x.blank.iter().map(|b| (b.analyte_name.as_str(), b.loinc.as_deref())).collect();
        assert_eq!(blank, [("总胆固醇 TChol", Some("2093-3"))]);
    }

    #[test]
    fn reads_a_clinic_sheet_with_parentheses_and_sections() {
        let d = doc(
            vec![
                line(20.0, &[("打印日期/Printed:", 50.0), ("2026-03-19", 200.0)]),
                line(40.0, &[("审核时间", 50.0), ("Authorised:", 120.0), ("2026/03/18", 250.0), ("11:05", 340.0)]),
                // A sentence from a summary page, not a row.
                line(60.0, &[("1、提示", 50.0), ("BMI", 110.0), ("24.6kg/m²,腰臀比偏高", 150.0), ("31.0%", 330.0)]),
                line(80.0, &[("检测项目Test", 50.0), ("结果Result", 250.0), ("单位Units", 330.0), ("参考区间Ref.", 400.0), ("Range", 500.0)]),
                line(100.0, &[("血脂二号", 50.0), ("Lipid", 90.0), ("Panel", 135.0), ("II", 180.0)]),
                line(120.0, &[("甘油三酯", 50.0), ("TRIG★*", 90.0), ("2.71", 250.0), ("(H)", 290.0), ("mmol/l", 330.0), ("(0.00-2.30)", 400.0), ("比色法", 495.0)]),
                line(140.0, &[("单核细胞", 50.0), ("MONO#", 90.0), ("0.47", 250.0), ("109/L", 330.0), ("(0.10-0.60)", 400.0)]),
                line(160.0, &[("直接胆红素", 50.0), ("DBIL★*", 100.0), ("3.95", 250.0), ("umol/L", 330.0), ("(0.00-8.00)", 400.0)]),
                line(180.0, &[("粪便常规", 50.0)]),
                line(200.0, &[("红细胞", 50.0), ("0", 250.0), ("/HPF", 330.0), ("(0-0)", 400.0)]),
                line(220.0, &[("尿常规(10项)", 50.0), ("Urinalysis", 120.0), ("(10", 205.0), ("Items)", 235.0)]),
                line(240.0, &[("白细胞", 50.0), ("LEU", 80.0), ("neg", 250.0), ("(阴性（-）)", 400.0)]),
            ],
            "text_layer",
        );
        let x = extract(&d, None, Dictionary::builtin());
        assert_eq!(x.report.issued_at.as_deref(), Some("2026-03-18"), "not the day the copy was printed");
        assert_eq!(x.report.panels, ["血脂二号 Lipid Panel II"]);
        let got: Vec<_> = x
            .results
            .iter()
            .map(|r| (r.analyte_name.as_str(), r.loinc.as_deref(), r.value, r.ref_high, r.flag_as_printed.as_deref(), r.specimen.as_deref()))
            .collect();
        assert_eq!(
            got,
            [
                ("甘油三酯 TRIG", Some("2571-8"), Some(2.71), Some(2.3), Some("H"), None),
                // The count, by its abbreviation and unit; 单核细胞 alone is the percentage.
                ("单核细胞 MONO#", Some("742-7"), Some(0.47), Some(0.6), None, None),
                // Not total bilirubin, one letter away.
                ("直接胆红素 DBIL", Some("1968-7"), Some(3.95), Some(8.0), None, None),
                // Not red and white blood cell counts.
                ("红细胞", None, Some(0.0), Some(0.0), None, Some("other")),
                ("白细胞 LEU", None, None, None, None, Some("urine")),
            ]
        );
        assert_eq!(x.results[4].value_text.as_deref(), Some("neg"));
    }

    #[test]
    fn a_value_keeps_its_printed_digits() {
        let d = doc(
            vec![
                line(40.0, &[("项目", 50.0), ("结果", 250.0), ("单位", 360.0), ("参考范围", 460.0)]),
                line(60.0, &[("甘油三酯(TG)", 50.0), ("4.20", 250.0), ("mmol/L", 360.0), ("0-1.70", 460.0)]),
                line(80.0, &[("总胆固醇(TC)", 50.0), ("5.10↑", 250.0), ("mmol/L", 360.0), ("0-5.00", 460.0)]),
                line(100.0, &[("低密度脂蛋白胆固醇(LDL-C)", 50.0), ("↑3.50", 250.0), ("mmol/L", 360.0), ("0-3.40", 460.0)]),
                line(120.0, &[("高密度脂蛋白胆固醇(HDL-C)", 50.0), ("0.80mmol/L↓", 250.0), (">1.00", 460.0)]),
                line(140.0, &[("葡萄糖(GLU)", 50.0), ("5,30", 250.0), ("mmol/L", 360.0), ("3,90-6,10", 460.0)]),
                line(160.0, &[("铁蛋白", 50.0), ("1,480", 250.0), ("ng/mL", 360.0), ("15-200", 460.0)]),
                line(180.0, &[("肌酐(CREA)", 50.0), ("７０.０", 250.0), ("μmol/L", 360.0), ("57-97", 460.0)]),
                line(200.0, &[("甲胎蛋白(AFP)", 50.0), ("<1.30", 250.0), ("ng/mL", 360.0), ("0-10", 460.0)]),
                line(220.0, &[("尿酸(UA)", 50.0), ("3b0", 250.0), ("μmol/L", 360.0), ("208-428", 460.0)]),
            ],
            "text_layer",
        );
        let x = extract(&d, None, Dictionary::builtin());
        let got: Vec<_> = x.results.iter().map(|r| (r.value, r.value_text.as_deref(), r.value_as_printed.as_deref().unwrap())).collect();
        assert_eq!(
            got,
            [
                (Some(4.2), None, "4.20"),
                (Some(5.1), None, "5.10"),
                (Some(3.5), None, "3.50"),
                (Some(0.8), None, "0.80"),
                // A decimal comma and a thousands separator stay as printed.
                (Some(5.3), None, "5,30"),
                (Some(1480.0), None, "1,480"),
                (Some(70.0), None, "70.0"),
                (None, Some("<1.30"), "<1.30"),
                (None, Some("3b0"), "3b0"),
            ],
            "{:#?}",
            x.results
        );
    }

    /// The same number in other characters is no disagreement about the
    /// value, but only one of the readings is what the report prints.
    #[test]
    fn the_surer_reading_gives_the_printed_digits() {
        let read = |first: (&str, f64), second: (&str, f64)| {
            let row = |(value, conf): (&str, f64)| {
                let mut l = line(60.0, &[("红细胞计数(RBC)", 50.0), (value, 250.0), ("×10¹²/L", 360.0), ("4.30-5.80", 460.0)]);
                l.words[1].confidence = conf;
                vec![l]
            };
            let mut d = page(842.0, row(first));
            d.pages[0].alt_lines = Some(row(second));
            let x = extract(&d, None, Dictionary::builtin());
            let r = &x.results[0];
            (r.value.unwrap(), r.value_as_printed.clone().unwrap(), r.confidence)
        };
        assert_eq!(read(("6,48", 0.5), ("6.48", 1.0)), (6.48, "6.48".into(), 1.0));
        assert_eq!(read(("4.2", 0.5), ("4.20", 1.0)), (4.2, "4.20".into(), 1.0));
        assert_eq!(read(("4.20", 1.0), ("4.2", 0.5)), (4.2, "4.20".into(), 1.0));
        // Another number is a disagreement: the first reading stands, and waits for review.
        assert_eq!(read(("4.20", 0.5), ("4.28", 1.0)), (4.2, "4.20".into(), 0.5));
    }

    /// A page with the report's own table, then a table that sets this
    /// visit beside the last one. `dated` adds the line with the report date.
    fn compared(dated: bool) -> OcrDocument {
        let mut lines = vec![
            line(40.0, &[("血常规", 50.0)]),
            line(60.0, &[("项目", 50.0), ("结果", 250.0), ("单位", 360.0), ("参考范围", 460.0)]),
            line(80.0, &[("白细胞计数(WBC)", 50.0), ("6.08", 250.0), ("×10⁹/L", 360.0), ("3.5-9.5", 460.0)]),
            line(120.0, &[("历史指标对比", 261.0)]),
            line(140.0, &[("上次（2024-03-05）", 201.0), ("本次（2025-03-11）", 326.0)]),
            line(155.0, &[("类别", 20.0), ("项目", 100.0), ("单位", 471.0), ("趋势", 530.0)]),
            line(170.0, &[("结果", 223.0), ("参考区间", 276.0), ("结果", 346.0), ("参考区间", 401.0)]),
            line(190.0, &[("白细胞计数", 60.0), ("5.63", 222.0), ("3.5--9.5", 270.0), ("6.08", 346.0), ("3.5--9.5", 396.0), ("10^9/L", 466.0), ("↑", 534.0)]),
            // The category beside the rows wraps, sometimes onto a row's line.
            line(203.0, &[("生化", 20.0)]),
            line(212.0, &[("检测", 20.0), ("尿素", 60.0), ("4.81", 222.0), ("2.6--7.5", 270.0), ("4.26", 346.0), ("2.6--7.5", 396.0), ("mmol/L", 466.0), ("↓", 534.0)]),
            // Nothing measured last time: the empty cell is glued to the name.
            line(234.0, &[("肌酐—", 60.0), ("—", 288.0), ("62", 347.0), ("41--73", 401.0), ("μmol/L", 466.0)]),
            // Nothing measured this time.
            line(256.0, &[("同型半胱氨酸", 60.0), ("9.8", 222.0), ("0--15", 276.0), ("—", 350.0), ("—", 412.0), ("μmol/L", 466.0)]),
            line(278.0, &[("甲胎蛋白（定量）", 60.0), ("1.74", 222.0), ("<10", 280.0), ("<1.30", 340.0), ("≤10", 405.0), ("ng/mL", 466.0)]),
        ];
        if dated {
            lines.insert(0, line(20.0, &[("报告日期：2025年03月13日", 50.0)]));
        }
        doc(lines, "text_layer")
    }

    #[test]
    fn a_comparison_table_gives_this_visits_column_only() {
        let x = extract(&compared(true), None, Dictionary::builtin());
        let rows: Vec<(&str, Option<f64>, Option<&str>)> = x.results.iter().map(|r| (r.analyte_name.as_str(), r.value, r.value_text.as_deref())).collect();
        assert_eq!(
            rows,
            [
                ("白细胞计数(WBC)", Some(6.08), None),
                ("检测 尿素", Some(4.26), None),
                ("肌酐", Some(62.0), None),
                ("甲胎蛋白(定量)", None, Some("<1.30")),
            ],
            "{:#?}",
            x.results
        );
        // The white-cell count has a row of its own: the copy is dropped.
        let wbc = &x.results[0];
        assert_eq!((wbc.ref_low, wbc.ref_high, wbc.confidence), (Some(3.5), Some(9.5), 1.0));
        // Urea is only in the comparison: this visit's value and range, and
        // the arrow that says it fell is not a flag. It waits for review.
        let urea = &x.results[1];
        assert_eq!((urea.loinc.as_deref(), urea.unit.as_deref()), (Some("22664-7"), Some("mmol/L")));
        assert_eq!((urea.ref_low, urea.ref_high, urea.flag_as_printed.as_deref()), (Some(2.6), Some(7.5), None));
        assert_eq!(urea.confidence, COMPARED_CONFIDENCE);
        let creatinine = &x.results[2];
        assert_eq!((creatinine.loinc.as_deref(), creatinine.ref_low, creatinine.ref_high), (Some("2160-0"), Some(41.0), Some(73.0)));
        assert_eq!(x.results[3].ref_high, Some(10.0));
        assert!(x.results.iter().all(|r| r.panel.as_deref() != Some("生化")), "a wrapped category is not a panel");
        // The report's own date stands; the comparison names the visit.
        assert_eq!(x.report.issued_at.as_deref(), Some("2025-03-13"));
        assert_eq!(extract(&compared(false), None, Dictionary::builtin()).report.issued_at.as_deref(), Some("2025-03-11"));
    }

    #[test]
    fn an_ordinary_table_ends_a_comparison() {
        let mut d = compared(true);
        d.pages[0].lines.extend([
            line(320.0, &[("肾功能", 50.0)]),
            line(340.0, &[("项目", 50.0), ("结果", 250.0), ("单位", 360.0), ("参考范围", 460.0)]),
            line(360.0, &[("尿酸(UA)", 50.0), ("337", 250.0), ("μmol/L", 360.0), ("155-357", 460.0)]),
        ]);
        let x = extract(&d, None, Dictionary::builtin());
        let uric = x.results.last().unwrap();
        assert_eq!((uric.loinc.as_deref(), uric.value, uric.confidence), (Some("3084-1"), Some(337.0), 1.0));
        assert_eq!(uric.panel.as_deref(), Some("肾功能"));
        // On the next page the columns of the comparison are forgotten too.
        let mut two = compared(true);
        two.pages.push(OcrPage {
            page: 2,
            width: 595.0,
            height: 842.0,
            source: "text_layer".into(),
            lines: vec![line(60.0, &[("尿酸(UA)", 50.0), ("337", 250.0), ("μmol/L", 360.0), ("155-357", 460.0)])],
            alt_lines: None,
        });
        let x = extract(&two, None, Dictionary::builtin());
        assert_eq!(x.results.last().map(|r| (r.page, r.value, r.confidence)), Some((2, Some(337.0), 1.0)));
    }

    #[test]
    fn a_sentence_about_both_visits_is_not_a_comparison_header() {
        let d = doc(
            vec![
                line(20.0, &[("本次体检结果与上次相比，血脂有所改善。", 50.0)]),
                line(40.0, &[("项目", 50.0), ("结果", 250.0), ("单位", 360.0), ("参考范围", 460.0)]),
                line(60.0, &[("尿酸(UA)", 50.0), ("337", 250.0), ("μmol/L", 360.0), ("155-357", 460.0)]),
            ],
            "text_layer",
        );
        let x = extract(&d, None, Dictionary::builtin());
        assert_eq!(x.results.len(), 1);
        assert_eq!((x.results[0].value, x.results[0].confidence), (Some(337.0), 1.0));
    }

    /// A schema pack's names and units are read like the built-in ones, in
    /// a printed table and glued to the number as apps print them.
    #[test]
    fn reads_a_pack_analyte_and_a_unit_the_pack_adds() {
        let pack = "name = \"t\"\nversion = \"1\"\n[[analyte]]\ncode = \"local:zorvex\"\ndisplay = \"Zorvex\"\naliases = [\"佐维因子\", \"ZVX\"]\nunit = \"zu/L\"\n";
        let with_pack = Dictionary::with_packs(vec![labs::Pack::parse("t.toml", pack.as_bytes()).unwrap()]).unwrap();
        let d = doc(
            vec![
                line(40.0, &[("报告日期：2026-05-14", 50.0)]),
                line(80.0, &[("项目", 50.0), ("结果", 250.0), ("单位", 330.0), ("参考范围", 460.0)]),
                line(100.0, &[("佐维因子(ZVX)", 50.0), ("41.5", 250.0), ("zu/L", 330.0), ("10.0-60.0", 460.0)]),
                line(120.0, &[("佐维因子", 50.0), ("ZVX", 130.0), ("5.0-70.0", 250.0), ("43.5zu/L", 400.0)]),
            ],
            "text_layer",
        );
        // Code, value, unit and the range's upper bound of each row read.
        let rows = |dict: &Dictionary| -> Vec<String> {
            let x = extract(&d, None, dict);
            x.results.iter().map(|r| format!("{:?} {:?} {:?} {:?}", r.loinc, r.value, r.unit, r.ref_high)).collect()
        };
        assert_eq!(
            rows(&with_pack),
            [r#"Some("local:zorvex") Some(41.5) Some("zu/L") Some(60.0)"#, r#"Some("local:zorvex") Some(43.5) Some("zu/L") Some(70.0)"#]
        );
        // Without the pack the name is unknown and `zu/L` is just a word:
        // the table row is kept without a unit, for review; the row whose
        // unit is glued to its value has no readable value and is not kept.
        assert_eq!(rows(Dictionary::builtin()), ["None Some(41.5) None Some(60.0)"]);
    }

    #[test]
    fn an_imaging_viewer_is_not_a_lab_report() {
        let d = page(
            1400.0,
            vec![
                line(2.0, &[("20:16", 40.0)]),
                line(100.0, &[("检查编号:", 300.0), ("TEST0001", 400.0)]),
                // OCR reads 查 as 茸 and a colon as a dash.
                line(120.0, &[("检茸日期:", 300.0), ("09-四月-2025", 400.0)]),
                line(140.0, &[("检查时间:", 300.0), ("10:41-07", 400.0)]),
                line(900.0, &[("窗宽/窗位:", 10.0), ("W:1400", 100.0), ("L:1700", 160.0)]),
                line(920.0, &[("设备厂家:", 300.0), ("ACME", 400.0)]),
                line(940.0, &[("机构:", 300.0), ("Example", 350.0), ("Clinic", 420.0)]),
            ],
        );
        let x = extract(&d, None, Dictionary::builtin());
        assert!(x.results.is_empty() && x.blank.is_empty());
        assert_eq!((x.report.kind.as_deref(), x.report.issued_at.as_deref()), (Some("imaging_study"), Some("2025-04-09")));
        assert_eq!(x.report.provider.as_deref(), Some("Example Clinic"));
        let study = x.report.study.unwrap();
        assert_eq!((study.accession.as_deref(), study.time.as_deref(), study.device_maker.as_deref()), (Some("TEST0001"), Some("10:41:07"), Some("ACME")));
    }

    #[test]
    fn dates_in_many_formats() {
        let d = |s: &str| find_date(&s.to_lowercase()).map(|d| d.to_string());
        assert_eq!(d("2024/6/12").as_deref(), Some("2024-06-12"));
        assert_eq!(d("报告日期：2024年6月12日").as_deref(), Some("2024-06-12"));
        assert_eq!(d("Report date: 12 Jun 2025").as_deref(), Some("2025-06-12"));
        assert_eq!(d("Collected Jun 3, 2025 08:10").as_deref(), Some("2025-06-03"));
        assert_eq!(d("体检编号：T20240612"), None);
        let l = |s: &str| labelled_date(s).map(|(p, d)| (p, d.to_string()));
        assert_eq!(l("DOB: 1983-01-01 Reported: Mar 14, 2025"), Some((0, "2025-03-14".into())));
        assert_eq!(l("出生日期：1983-01-01"), None);
        assert_eq!(l("采样时间：2024-06-11 报告日期：2024-06-12"), Some((0, "2024-06-12".into())));
        assert_eq!(d("检查日期：09-四月-2025").as_deref(), Some("2025-04-09"));
        assert_eq!(d("05-十二月-2025 09").as_deref(), Some("2025-12-05"));
        assert_eq!(l("打印日期/Printed: 2026-03-19"), Some((8, "2026-03-19".into())));
        assert_eq!(l("审核时间 Authorised: 2026/03/18 10:26"), Some((0, "2026-03-18".into())));
        assert_eq!(l("生日：1980-01-01"), None);
    }
}
