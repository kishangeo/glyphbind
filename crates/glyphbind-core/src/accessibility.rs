use std::collections::HashMap;

use crate::text::Glyph;
use lopdf::{Document, Object};
use crate::inspect::deref;
use serde::{Deserialize, Serialize};

use crate::preflight::Severity;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccessibilityCheck {
    pub rule: String,
    pub severity: Severity,
    pub detail: String,
}

/// Baseline PDF/UA-1 & WCAG 2.2 structural check (Foundation for the interactive Remediation Studio).
pub fn audit_accessibility(doc: &Document) -> Vec<AccessibilityCheck> {
    let mut results = Vec::new();
    let catalog = doc.catalog().ok();

    let is_tagged = catalog
        .and_then(|c| c.get(b"MarkInfo").ok())
        .and_then(|o| match o {
            Object::Dictionary(d) => Some(d),
            Object::Reference(id) => doc.get_dictionary(*id).ok(),
            _ => None,
        })
        .and_then(|d| d.get(b"Marked").ok())
        .and_then(|o| o.as_bool().ok())
        .unwrap_or(false);

    results.push(AccessibilityCheck {
        rule: "PDF/UA · Tagged Structure (/MarkInfo)".into(),
        severity: if is_tagged { Severity::Pass } else { Severity::Error },
        detail: if is_tagged {
            "Document declares /MarkInfo << /Marked true >>.".into()
        } else {
            "Document is untagged; screen readers cannot rely on semantic reading order.".into()
        },
    });

    let has_struct_tree = catalog.map(|c| c.has(b"StructTreeRoot")).unwrap_or(false);
    results.push(AccessibilityCheck {
        rule: "PDF/UA · Structure Tree (/StructTreeRoot)".into(),
        severity: if has_struct_tree { Severity::Pass } else { Severity::Error },
        detail: if has_struct_tree {
            "Logical /StructTreeRoot dictionary is present.".into()
        } else {
            "Missing /StructTreeRoot; requires tagging remediation.".into()
        },
    });

    let has_lang = catalog.map(|c| c.has(b"Lang")).unwrap_or(false);
    results.push(AccessibilityCheck {
        rule: "WCAG 3.1.1 · Document Language (/Lang)".into(),
        severity: if has_lang { Severity::Pass } else { Severity::Warning },
        detail: if has_lang {
            "Primary document language is specified in the catalog.".into()
        } else {
            "Missing /Lang entry in document catalog (e.g., en-US).".into()
        },
    });

    results
}

// ---------------------------------------------------------------------------
// Automatic tagging ("Make Accessible").

use lopdf::content::Operation;
use lopdf::{Dictionary, ObjectId};

use crate::error::{GlyphbindError, Result};

/// What auto-tagging produced.
#[derive(Debug, Clone, Default)]
pub struct TagReport {
    pub paragraphs: usize,
    pub headings: usize,
    pub figures: usize,
    pub lists: usize,
    pub list_items: usize,
    pub tables: usize,
    pub table_cells: usize,
}

/// Operators that may sit between text blocks of one paragraph.
const TEXT_GLUE: [&str; 17] = ["Tf", "Tc", "Tw", "Tz", "TL", "Ts", "g", "rg", "G", "RG", "k", "K", "cs", "sc", "scn", "gs", "w"];

/// A span of content to tag: [start, end) op indices and its role.
struct Span {
    start: usize,
    end: usize,
    role: &'static str,
    /// Table, row and column for table cells.
    cell: Option<Cell>,
}

type Cell = (usize, usize, usize);

/// Detected tables on one page: for each table its rows' column counts, plus the
/// cell of every text-showing operator inside a table.
struct Tables {
    /// Per table, per row: the cells to create as (first column, columns spanned).
    shapes: Vec<Vec<Vec<(usize, usize)>>>,
    cells: HashMap<usize, Cell>,
}

/// The gap, in letter heights, from which two pieces of a line are two cells. Two numbers are so
/// from a smaller one: the spaces of text are up to 0.4 wide, in 90 papers measured.
pub(crate) fn cell_gap(before: Option<&&Glyph>, after: Option<&&Glyph>) -> f64 {
    let ends = |g: &Glyph| g.text.ends_with(|c: char| c.is_ascii_digit() || c == ')');
    let starts = |g: &Glyph| g.text.starts_with(|c: char| c.is_ascii_digit());
    match (before, after) {
        // (Not a power: its digits are smaller.)
        (Some(b), Some(a)) if ends(b) && starts(a) && a.size > b.size * 0.85 => 0.47,
        _ => 0.7,
    }
}

/// Finds tables: at least 3 consecutive rows of short cells separated by wide gaps,
/// whose cells fall into the same column bands (empty cells allowed).
// ponytail: cells are text operators (wide TJ gaps are split first); cells spanning columns break the grid, so such tables are left untagged as tables.
fn detect_tables(by_op: &HashMap<usize, Vec<&Glyph>>) -> Tables {
    struct Run {
        op: usize,
        y: f64,
        x0: f64,
        x1: f64,
        size: f64,
        chars: usize,
    }
    let mut runs: Vec<Run> = by_op
        .iter()
        .filter(|(_, g)| g.iter().any(|g| !g.text.trim().is_empty()) && g.iter().all(|g| g.dir.1.abs() < 0.1))
        .map(|(op, g)| Run {
            op: *op,
            y: (g[0].bbox[1] + g[0].bbox[3]) / 2.0,
            x0: g.iter().map(|g| g.bbox[0]).fold(f64::MAX, f64::min),
            x1: g.iter().map(|g| g.bbox[2]).fold(f64::MIN, f64::max),
            size: g.iter().map(|g| g.size).fold(0.0, f64::max).max(1.0),
            chars: g.iter().filter(|g| !g.text.trim().is_empty()).count(),
        })
        .collect();
    runs.sort_by(|a, b| b.y.total_cmp(&a.y).then(a.x0.total_cmp(&b.x0)).then(a.op.cmp(&b.op)));
    // A tall brace beside two rows is in neither, and does not make them one.
    let mut sizes: Vec<f64> = runs.iter().map(|r| r.size).collect();
    sizes.sort_by(f64::total_cmp);
    let usual = sizes.get(sizes.len() / 2).copied().unwrap_or(1.0);
    runs.retain(|r| r.size < usual * 1.3 || !by_op[&r.op].iter().all(|g| g.text.chars().all(|c| c.is_whitespace() || "{}⎧⎨⎩⎪⎫⎬⎭".contains(c))));
    // Rows: runs at the same height; cells: runs in a row joined across small gaps.
    let mut rows: Vec<(f64, f64, Vec<(f64, f64, Vec<usize>, usize)>)> = Vec::new(); // (y, size, cells (x0, x1, ops))
    for r in runs {
        match rows.last_mut() {
            Some(row) if (row.0 - r.y).abs() < row.1.max(r.size) * 0.4 => {
                row.1 = row.1.max(r.size);
                row.2.push((r.x0, r.x1, vec![r.op], r.chars));
            }
            _ => rows.push((r.y, r.size, vec![(r.x0, r.x1, vec![r.op], r.chars)])),
        }
    }
    // Subscripts and superscripts are no rows of their own: they go to the line they touch.
    let mut k = 0;
    while k < rows.len() {
        let small = |o: &(f64, f64, Vec<(f64, f64, Vec<usize>, usize)>)| {
            rows[k].1 < o.1 * 0.85 && (o.0 - rows[k].0).abs() < o.1 * 0.8 && rows[k].2.iter().all(|c| c.3 <= 4 && o.2.iter().any(|w| c.0 > w.0 && c.0 - w.1 < o.1 * 0.5 && c.1 > w.1 - o.1))
        };
        let to = [k.checked_sub(1), Some(k + 1)].into_iter().flatten().find(|j| rows.get(*j).is_some_and(small));
        match to {
            Some(j) => {
                let cells = std::mem::take(&mut rows[k].2);
                rows[j].2.extend(cells);
                rows.remove(k);
            }
            None => k += 1,
        }
    }
    for row in &mut rows {
        row.2.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut merged: Vec<(f64, f64, Vec<usize>, usize)> = Vec::new();
        for c in row.2.drain(..) {
            match merged.last_mut() {
                Some(m) if c.0 - m.1 < row.1 * cell_gap(m.2.last().and_then(|op| by_op[op].last()), by_op[&c.2[0]].first()) => {
                    m.1 = m.1.max(c.1);
                    m.2.extend(c.2);
                    m.3 += c.3;
                }
                _ => merged.push(c),
            }
        }
        row.2 = merged;
    }
    // Prose lines are never table cells. (Where they were, per row.)
    let mut prose: Vec<Vec<(f64, f64)>> = Vec::new();
    for row in &mut rows {
        prose.push(row.2.iter().filter(|c| c.3 > 25).map(|c| (c.0, c.1)).collect());
        row.2.retain(|c| c.3 <= 25);
    }
    let text = |c: &(f64, f64, Vec<usize>, usize)| glyph_text(&c.2.iter().flat_map(|op| by_op[op].iter().copied()).collect::<Vec<_>>());
    // "Table 4." begins a table of its own.
    let caption = |r: &[(f64, f64, Vec<usize>, usize)]| r.len() <= 2 && r.iter().any(|c| text(c).to_lowercase().strip_prefix("table").is_some_and(|n| n.trim_start().starts_with(|c: char| c.is_ascii_digit())));
    let mut out = Tables { shapes: Vec::new(), cells: HashMap::new() };
    let mut i = 0;
    while i < rows.len() {
        if rows[i].2.len() < 2 {
            i += 1;
            continue;
        }
        // Consecutive rows with cells (rows with one cell may have empty columns).
        // A line of text ends the table, unless it is one of the column of text beside it.
        let mut picked = vec![i];
        let mut sides = (vec![rows[i].2[0].0], vec![rows[i].2[rows[i].2.len() - 1].1]);
        let middle = |v: &[f64]| { let mut v = v.to_vec(); v.sort_by(f64::total_cmp); v[v.len() / 2] };
        for k in i + 1..rows.len() {
            let (last, next) = (&rows[picked[picked.len() - 1]], &rows[k]);
            if last.0 - next.0 >= last.1.max(next.1) * 3.0 || caption(&next.2) {
                break;
            }
            if let (Some(first), Some(end)) = (next.2.first(), next.2.last()) {
                picked.push(k);
                if next.2.len() > 1 {
                    sides.0.push(first.0);
                    sides.1.push(end.1);
                }
                continue;
            }
            let (left, right) = (middle(&sides.0), middle(&sides.1));
            if prose[k].iter().any(|c| c.0 < right && left < c.1) {
                break;
            }
        }
        while picked.len() > 1 && rows[picked[picked.len() - 1]].2.len() < 2 {
            picked.pop();
        }
        let j = picked[picked.len() - 1];
        // Short pieces of that column of text (the last line of a paragraph) are no cells.
        let (left, right) = (middle(&sides.0), middle(&sides.1));
        let text_beside: Vec<(f64, f64)> = prose[i..=j].iter().flatten().filter(|c| c.0 >= right || c.1 <= left).copied().collect();
        for k in &picked {
            rows[*k].2.retain(|c| (c.0 < right && left < c.1) || !text_beside.iter().any(|t| t.0 < (c.0 + c.1) / 2.0 && (c.0 + c.1) / 2.0 < t.1));
        }
        let block: Vec<_> = picked.iter().map(|k| &rows[*k]).filter(|r| !r.2.is_empty()).collect();
        if block.is_empty() {
            i = j + 1;
            continue;
        }
        // Columns come from the fullest rows; cells of other rows may span several.
        let widest = block.iter().map(|r| r.2.len()).max().unwrap_or(0);
        let full: Vec<_> = block.iter().filter(|r| r.2.len() == widest).collect();
        // (Not from a note under the table, whose words lie across the columns of most other rows.)
        let in_line = |r: &&&&(f64, f64, Vec<(f64, f64, Vec<usize>, usize)>)| {
            let crossed = full.iter().filter(|o| r.2.iter().any(|c| o.2.iter().filter(|d| d.0 < c.1 && c.0 < d.1).count() > 1)).count();
            crossed * 2 <= full.len()
        };
        let mut spans: Vec<(f64, f64)> = full.iter().filter(|r| in_line(r)).flat_map(|r| r.2.iter().map(|c| (c.0, c.1))).collect();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut bands: Vec<(f64, f64)> = Vec::new();
        for (x0, x1) in spans {
            match bands.last_mut() {
                Some(b) if x0 < b.1 => b.1 = b.1.max(x1),
                _ => bands.push((x0, x1)),
            }
        }
        // A cell or two out of line with the others make no column.
        if bands.len() > widest {
            let full: Vec<_> = block.iter().filter(|r| r.2.len() == widest).collect();
            bands.retain(|b| full.iter().filter(|r| r.2.iter().any(|c| c.0 < b.1 && b.0 < c.1)).count() * 4 >= full.len());
        }
        let size = block[0].1;
        let (left, right) = (bands.first().map_or(0.0, |b| b.0) - size, bands.last().map_or(0.0, |b| b.1) + size);
        // Cells outside the table's width (e.g. a figure label beside it) stay ordinary text.
        let kept: Vec<Vec<&(f64, f64, Vec<usize>, usize)>> = block.iter().map(|r| r.2.iter().filter(|c| c.0 >= left && c.1 <= right).collect::<Vec<_>>()).filter(|r| !r.is_empty()).collect();
        // Words of the next column of text beside the table: an outer column with few cells, mostly
        // going on in small letters ("n.d." and "b.d." are values).
        let small = |c: &(f64, f64, Vec<usize>, usize)| { let t = text(c); let w = t.split_whitespace().next().unwrap_or("").trim_end_matches(['.', ',']); w.chars().count() > 1 && w.starts_with(char::is_lowercase) && !w.contains('.') };
        let mut kept = kept;
        while bands.len() > 2 {
            let edge = bands[bands.len() - 1];
            let of_edge: Vec<_> = kept.iter().flatten().filter(|c| c.1 > edge.0 && c.0 > bands[bands.len() - 2].1).collect();
            if of_edge.len() * 4 > kept.len() || of_edge.iter().filter(|c| small(c)).count() * 2 <= of_edge.len() {
                break;
            }
            let cut = bands[bands.len() - 2].1;
            kept.iter_mut().for_each(|r| r.retain(|c| c.0 <= cut));
            kept.retain(|r| !r.is_empty());
            bands.pop();
        }
        // Or a line of it that runs on past the table, word by word.
        if let Some(k) = (2..bands.len()).find(|k| {
            let past: Vec<Vec<(f64, f64, String)>> = kept.iter().map(|r| r.iter().filter(|c| c.0 > bands[k - 1].1).map(|c| (c.0, c.1, text(c))).collect::<Vec<_>>()).filter(|r| !r.is_empty()).collect();
            past.len() * 4 <= kept.len() && past.iter().all(|r| r.len() >= 3) && word_by_word(&past, size)
        }) {
            let cut = bands[k - 1].1;
            kept.iter_mut().for_each(|r| r.retain(|c| c.0 <= cut));
            bands.truncate(k);
        }
        let widest = bands.len().min(widest);
        // Loosely set lines of running text, equations and the numbers along a plot are no tables.
        let texts: Vec<(bool, String)> = kept.iter().flatten().map(|c| (small(c), text(c))).collect();
        let prose = texts.iter().filter(|t| t.0).count() * 5 > texts.len() * 2;
        let lines: Vec<Vec<(f64, f64, String)>> = kept.iter().map(|r| r.iter().map(|c| (c.0, c.1, text(c))).collect()).collect();
        let prose = prose || word_by_word(&lines, size) || numbered_lines(&lines, bands.len());
        let math = equation(&lines) || plot_axis(&lines, bands.len()) || labels_or_list(&lines, bands.len());
        let cells: Vec<usize> = kept.iter().flatten().map(|c| c.3).collect();
        // (Sums printed between two rows make a few columns more in a table of values.)
        let number = |t: &str| t.trim_start_matches(['-', '−', '–', '<', '~', '}', ' ']).starts_with(|c: char| c.is_ascii_digit());
        let of_values = lines.iter().flatten().filter(|c| number(&c.2)).count() * 5 >= cells.len() * 3;
        let regular = bands.len() == widest || (of_values && bands.len() * 2 <= widest * 3);
        let full_rows = kept.iter().filter(|r| r.len() >= 2).count();
        if !prose && !math && kept.len() >= 3 && bands.len() >= 2 && regular && full_rows * 2 >= kept.len() && cells.iter().sum::<usize>() <= cells.len() * 20 {
            let t = out.shapes.len();
            let mut shape = Vec::new();
            for (ri, r) in kept.iter().enumerate() {
                let mut tds: Vec<(usize, usize)> = Vec::new();
                for c in r {
                    let over: Vec<usize> = (0..bands.len()).filter(|k| c.0 < bands[*k].1 && bands[*k].0 < c.1).collect();
                    let col = over.first().copied().unwrap_or_else(|| (0..bands.len()).min_by(|a, b| (bands[*a].0 - c.0).abs().total_cmp(&(bands[*b].0 - c.0).abs())).unwrap_or(0));
                    let span = over.len().max(1);
                    if !tds.iter().any(|(k, n)| col >= *k && col < k + n) {
                        tds.push((col, span));
                    }
                    let owner = tds.iter().find(|(k, n)| col >= *k && col < k + n).map_or(col, |t| t.0);
                    for op in &c.2 {
                        out.cells.insert(*op, (t, ri, owner));
                    }
                }
                // Empty cells, so every row has the full width.
                for k in 0..bands.len() {
                    if !tds.iter().any(|(c, n)| k >= *c && k < c + n) {
                        tds.push((k, 1));
                    }
                }
                tds.sort();
                shape.push(tds);
            }
            out.shapes.push(shape);
        }
        i = j + 1;
    }
    out
}

/// Whether most neighbouring cells are words a mere space apart: a justified line, as in lists of
/// references, whose spaces are wide enough to look like columns. Cells are (left, right, text).
fn word_by_word(rows: &[Vec<(f64, f64, String)>], size: f64) -> bool {
    let word = |t: &str| t.chars().filter(|c| c.is_alphabetic()).count() * 2 > t.chars().count();
    let pairs: Vec<_> = rows.iter().flat_map(|r| r.windows(2)).collect();
    let tight = pairs.iter().filter(|p| p[1].0 - p[0].1 < size * 1.6 && (word(&p[0].2) || word(&p[1].2))).count();
    tight >= 3 && tight * 2 > pairs.len()
}

/// Whether the rows are the lines of a manuscript with numbered lines: 1, 2, 3 at the left, and
/// the words of a title or a list here and there.
fn numbered_lines(rows: &[Vec<(f64, f64, String)>], columns: usize) -> bool {
    let first: Vec<i64> = rows.iter().filter_map(|r| r.first()?.2.split_whitespace().next()?.parse().ok()).collect();
    columns > 2 && first.len() == rows.len() && first.windows(2).all(|w| w[1] == w[0] + 1) && rows.iter().map(|r| r.len() - 1).sum::<usize>() * 10 <= rows.len() * 13
}

/// Whether the rows are pieces of a displayed equation.
fn equation(rows: &[Vec<(f64, f64, String)>]) -> bool {
    let sign = |t: &str| {
        // (A "√" alone is a tick.)
        t != "√" && t.contains(|c| "=∂∫√∑≃≪≫∝⎛⎜⎝⎡⎢⎣⎧⎨⎩⎪⎞⎟⎠⎤⎥⎦⎫⎬⎭".contains(c))
            || t.starts_with("+ ")
            || t.chars().all(|c| "()[]{}|∕,.;:/\\'\"~^!´·∼  ".contains(c))
    };
    let cells = rows.iter().flatten().count();
    let signs = rows.iter().flatten().filter(|c| sign(&c.2)).count();
    // "(12)" at the end of one line, or "(12)", "(13)" of several.
    let number = |t: &str| t.replace(' ', "").strip_prefix('(').and_then(|t| t.strip_suffix(").").or(t.strip_suffix(')'))).is_some_and(|n| n.len() <= 4 && n.starts_with(|c: char| c.is_ascii_digit()) && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '.'));
    let numbers = rows.iter().flatten().filter(|c| number(&c.2)).count();
    let ends: Vec<i64> = rows.iter().filter_map(|r| r.last()).filter(|c| number(&c.2)).filter_map(|c| c.2.chars().filter(char::is_ascii_digit).collect::<String>().parse().ok()).collect();
    let numbered = numbers > 0 && ends.len() == numbers && (numbers > 1 || rows.len() <= 12) && ends.windows(2).all(|w| w[1] == w[0] + 1);
    // A table that only touches an equation has rows of values.
    let values = rows.iter().filter(|r| r.iter().filter(|c| c.2.starts_with(|c: char| c.is_ascii_digit())).count() >= 2).count();
    let some = rows.iter().filter(|r| r.iter().any(|c| c.2.starts_with(|c: char| c.is_ascii_digit()))).count();
    signs * 5 > cells || (numbered && if signs > 0 { values * 3 <= rows.len() } else { some * 2 <= rows.len() })
}

/// Whether the rows are the labels in a figure (a few, far apart), the index of a book
/// ("Garnet, 12, 45"), a bulleted list, or a few words set side by side.
fn labels_or_list(rows: &[Vec<(f64, f64, String)>], columns: usize) -> bool {
    let cells: Vec<&str> = rows.iter().flatten().map(|c| c.2.trim()).collect();
    let entry = |t: &str| {
        let page = |p: &str| { let p = p.trim(); p.len() <= 7 && p.starts_with(|c: char| c.is_ascii_digit()) && p.split(['-', '–']).all(|n| n.trim_end_matches(char::is_alphabetic).len() <= 3) };
        t.rsplit_once(',').is_some_and(|(name, p)| page(p) && name.starts_with(char::is_alphabetic))
    };
    // The lines of a program, numbered at the end or the beginning.
    let running = |last: bool| {
        let of = |r: &Vec<(f64, f64, String)>| {
            let c = if last { r.last()? } else { r.first()? };
            let n = if last { c.2.trim().rsplit(char::is_whitespace).next()? } else { c.2.trim() };
            n.parse::<i64>().ok().filter(|_| n.len() <= 5)
        };
        let n: Vec<Option<i64>> = rows.iter().map(of).collect();
        let steps = n.windows(2).filter(|w| matches!(w, [Some(a), Some(b)] if *b == a + 1)).count();
        steps >= 3 && steps * 2 >= rows.len() - 1
    };
    let code = cells.iter().filter(|t| t.contains(['=', ';', '#']) || t.contains("()") || t.contains('(') && t.starts_with(char::is_alphabetic) && !t.contains(' ')).count();
    let values = cells.iter().filter(|t| t.starts_with(|c: char| c.is_ascii_digit())).count();
    let listing = (running(true) && values * 2 <= cells.len() + rows.len()) && code > 0 || running(false) && code * 5 > cells.len();
    let bullet = |t: &str| !t.is_empty() && t.chars().all(|c| "•●■▪◦".contains(c));
    let starts: Vec<&str> = rows.iter().filter_map(|r| r.first()).filter(|c| rows.iter().flatten().all(|o| c.0 <= o.0 + 1.0)).map(|c| c.2.trim()).collect();
    // (A full row of names is the head of a table with a mark here and there.)
    let head = rows.iter().any(|r| r.len() == columns && r.iter().filter(|c| c.2.starts_with(char::is_alphabetic) && c.2.trim().len() > 2).count() * 3 >= columns * 2);
    (cells.len() * 10 < rows.len() * columns * 3 && !head)
        || listing
        || cells.iter().filter(|t| entry(t)).count() * 2 > cells.len()
        || starts.len() > 1 && starts.iter().all(|t| bullet(t))
        || rows.len() < 4 && !cells.iter().any(|t| t.contains(|c: char| c.is_ascii_digit()))
}

/// Whether the rows are the numbers along the axis of a plot (0, 10, 20, 30, evenly spaced) with
/// a few labels around them.
fn plot_axis(rows: &[Vec<(f64, f64, String)>], columns: usize) -> bool {
    let steady = |a: f64, b: f64, by: f64| (a - b).abs() <= by * a.abs().max(b.abs());
    let axis = |r: &Vec<(f64, f64, String)>| {
        let at: Vec<Option<(f64, f64)>> = r.iter().map(|c| Some(((c.0 + c.1) / 2.0, c.2.replace(['−', '–'], "-").parse::<f64>().ok()?))).collect();
        let (mut in_step, mut run) = (0, 0);
        for w in at.windows(3) {
            run = match w {
                [Some(a), Some(b), Some(c)] if b.1 != a.1 && steady(b.1 - a.1, c.1 - b.1, 0.01) && steady(b.0 - a.0, c.0 - b.0, 0.15) => run + 1,
                _ => 0,
            };
            // (Four numbers in step are two such threes.)
            in_step += if run == 2 { 4 } else { usize::from(run > 2) };
        }
        in_step * 2 >= r.len() && in_step >= 4
    };
    let (axes, others): (Vec<_>, Vec<_>) = rows.iter().partition(|r| axis(r));
    rows.len() <= 12 && !axes.is_empty() && others.iter().map(|r| r.len()).sum::<usize>() * 2 < others.len() * columns
}

/// Whether a line starts with a list marker: a bullet, or "1." / "2)" / "(a)" / "iv." followed by a gap.
fn list_marker(line: &str) -> bool {
    let t = line.trim_start();
    let Some(first) = t.chars().next() else { return false };
    if matches!(first, '•' | '◦' | '▪' | '▫' | '■' | '□' | '●' | '○' | '‣' | '⁃' | '∙' | '·' | '➢' | '✓' | '❖' | '❑' | '◆' | '\u{f0b7}') {
        return true;
    }
    let word: String = t.chars().take_while(|c| !c.is_whitespace()).collect();
    let rest_ok = t.len() > word.len(); // something follows after a gap
    if matches!(word.as_str(), "-" | "–" | "*") {
        return rest_ok;
    }
    let inner = word.strip_prefix('(').unwrap_or(&word);
    let Some(body) = inner.strip_suffix(['.', ')']) else { return false };
    let numeric = !body.is_empty() && body.len() <= 3 && body.chars().all(|c| c.is_ascii_digit());
    let letter = body.len() == 1 && body.chars().all(|c| c.is_ascii_lowercase());
    let roman = !body.is_empty() && body.len() <= 4 && body.chars().all(|c| matches!(c, 'i' | 'v' | 'x'));
    (numeric || letter || roman) && (rest_ok || word.len() == t.len())
}

/// Text of a run of glyphs, with a space wherever there is a visible gap.
fn glyph_text(glyphs: &[&Glyph]) -> String {
    let mut out = String::new();
    let visible = crate::text::word_gap(glyphs);
    let raised = crate::text::raised_digits(glyphs);
    for (i, g) in glyphs.iter().enumerate() {
        if i > 0 && g.starts_word(glyphs[i - 1], crate::text::gap_before(glyphs, i), visible) {
            out.push(' ');
        }
        if raised[i] { out.push_str(&crate::text::as_raised(&g.text)) } else { out.push_str(&g.text) }
    }
    out
}

fn spans(ops: &[Operation], glyphs: &[Glyph]) -> (Vec<Span>, Vec<Vec<Vec<(usize, usize)>>>) {
    let mut by_op: HashMap<usize, Vec<&Glyph>> = HashMap::new();
    for g in glyphs {
        by_op.entry(g.op).or_default().push(g);
    }
    let tables = detect_tables(&by_op);
    let cell_of = |k: usize| tables.cells.get(&k).copied();
    // (start, end, size, kind) with kind 0 = text, 1 = list item, 2 = image; `whole` = a complete BT..ET.
    struct Seg {
        start: usize,
        end: usize,
        size: f64,
        item: bool,
        image: bool,
        whole: bool,
        top: f64,
        bottom: f64,
        cell: Option<Cell>,
    }
    let mut out: Vec<Seg> = Vec::new();
    let mut i = 0;
    while i < ops.len() {
        match ops[i].operator.as_str() {
            "BT" => {
                let b = i;
                while i < ops.len() && ops[i].operator != "ET" {
                    i += 1;
                }
                let e = i.min(ops.len() - 1);
                // Text-showing ops in this block, and the ones that start a new paragraph or list item.
                let shown: Vec<usize> = (b..=e).filter(|k| by_op.get(k).is_some_and(|g| g.iter().any(|g| !g.text.trim().is_empty()))).collect();
                if shown.is_empty() {
                    i += 1;
                    continue;
                }
                let line_of = |k: usize| -> (f64, f64, f64, String) {
                    // Glyphs of this op and the following ops on the same line.
                    let g0 = by_op[&k][0];
                    let y = (g0.bbox[1] + g0.bbox[3]) / 2.0;
                    let mut line: Vec<&Glyph> = Vec::new();
                    for kk in shown.iter().filter(|kk| **kk >= k) {
                        let gs = &by_op[kk];
                        if (((gs[0].bbox[1] + gs[0].bbox[3]) / 2.0) - y).abs() > g0.size * 0.5 || line.len() > 12 {
                            break;
                        }
                        line.extend(gs.iter());
                    }
                    let size = line.iter().map(|g| g.size).fold(0.0, f64::max);
                    (y, g0.bbox[3], size, glyph_text(&line))
                };
                let mut cuts = vec![shown[0]];
                let mut marks = vec![list_marker(&line_of(shown[0]).3)];
                for w in shown.windows(2) {
                    let (prev, k) = (*by_op[&w[0]].last().unwrap(), by_op[&w[1]][0]);
                    let (py, y) = ((prev.bbox[1] + prev.bbox[3]) / 2.0, (k.bbox[1] + k.bbox[3]) / 2.0);
                    let new_cell = cell_of(w[0]) != cell_of(w[1]);
                    let same_line = (py - y).abs() <= k.size.max(prev.size) * 0.5;
                    if same_line && !new_cell {
                        continue;
                    }
                    let marker = !same_line && cell_of(w[1]).is_none() && list_marker(&line_of(w[1]).3);
                    let gap = !same_line && (py - y > prev.size.max(k.size) * 1.7 || y > py + prev.size); // blank line, or back up (next column)
                    if marker || gap || new_cell {
                        // Start the new segment at the positioning / state ops that set up its line.
                        let mut cut = w[1];
                        while cut > w[0] + 1 && (TEXT_GLUE.contains(&ops[cut - 1].operator.as_str()) || matches!(ops[cut - 1].operator.as_str(), "Tm" | "Td" | "TD" | "T*")) {
                            cut -= 1;
                        }
                        cuts.push(cut);
                        marks.push(marker);
                    }
                }
                let seg_size = |from: usize, to: usize| (from..to).filter_map(|k| by_op.get(&k)).flatten().map(|g| g.size).fold(0.0, f64::max);
                let seg_box = |from: usize, to: usize| {
                    let gs: Vec<&&Glyph> = (from..to).filter_map(|k| by_op.get(&k)).flatten().collect();
                    (gs.iter().map(|g| g.bbox[3]).fold(f64::MIN, f64::max), gs.iter().map(|g| g.bbox[1]).fold(f64::MAX, f64::min))
                };
                if cuts.len() == 1 {
                    let (top, bottom) = seg_box(b, e + 1);
                    let size = seg_size(b, e + 1);
                    let cell = cell_of(shown[0]);
                    let item = marks[0] && cell.is_none();
                    // Glue onto the previous whole text block when only text-state ops separate them,
                    // the size matches and there is no paragraph gap.
                    let glue = out.last().is_some_and(|p| {
                        p.whole && !p.image && !p.item && !item && p.cell.is_none() && cell.is_none() && (p.size - size).abs() < 0.5 && p.bottom - top < size * 0.8 && top < p.top + size && ops[p.end..b].iter().all(|o| TEXT_GLUE.contains(&o.operator.as_str()))
                    });
                    if glue {
                        let p = out.last_mut().unwrap();
                        p.end = e + 1;
                        p.bottom = bottom;
                    } else {
                        out.push(Seg { start: b, end: e + 1, size, item, image: false, whole: true, top, bottom, cell });
                    }
                } else {
                    // Marked content must stay inside the text object: segments run from after BT to before ET.
                    let mut bounds: Vec<usize> = cuts.clone();
                    bounds[0] = b + 1;
                    bounds.push(e);
                    for (j, w) in bounds.windows(2).enumerate() {
                        let (top, bottom) = seg_box(w[0], w[1]);
                        let cell = shown.iter().find(|k| **k >= w[0] && **k < w[1]).and_then(|k| cell_of(*k));
                        out.push(Seg { start: w[0], end: w[1], size: seg_size(w[0], w[1]), item: marks[j] && cell.is_none(), image: false, whole: false, top, bottom, cell });
                    }
                }
            }
            "Do" => out.push(Seg { start: i, end: i + 1, size: 0.0, item: false, image: true, whole: true, top: 0.0, bottom: 0.0, cell: None }),
            _ => {}
        }
        i += 1;
    }
    // A single marker-looking line is not a list.
    for j in 0..out.len() {
        if out[j].item {
            let next = out.get(j + 1).is_some_and(|s| s.item);
            let prev = j > 0 && out[j - 1].item;
            if !next && !prev {
                out[j].item = false;
            }
        }
    }
    let mut sizes: Vec<f64> = out.iter().filter(|s| !s.image && s.size > 0.0).map(|s| s.size).collect();
    sizes.sort_by(|a, b| a.total_cmp(b));
    let body = sizes.get(sizes.len() / 2).copied().unwrap_or(10.0);
    let spans = out
        .into_iter()
        .filter(|s| s.image || s.size > 0.0)
        .map(|s| Span {
            start: s.start,
            end: s.end,
            role: if s.image {
                "Figure"
            } else if s.cell.is_some() {
                "TD"
            } else if s.item {
                "LI"
            } else if s.size > body * 1.25 {
                "H1"
            } else {
                "P"
            },
            cell: s.cell,
        })
        .collect();
    (spans, tables.shapes)
}

/// Tables found on a page, each as rows of cell text (empty strings for empty cells;
/// a cell spanning columns fills its first column). The document is not changed.
pub fn extract_tables(doc: &Document, page: u32) -> Vec<Vec<Vec<String>>> {
    let glyphs = crate::text::page_glyphs(doc, page).unwrap_or_default();
    tables_of(&glyphs).into_iter().map(|t| t.0).collect()
}

/// [`extract_tables`] on the glyphs of a page: each table with the glyphs it is made of.
pub(crate) fn tables_of(glyphs: &[Glyph]) -> Vec<(Vec<Vec<String>>, Vec<&Glyph>)> {
    // Like the TJ split used for tagging, but on glyphs: a gap over 0.7 em starts a new run.
    let mut by_run: HashMap<usize, Vec<&Glyph>> = HashMap::new();
    let mut key = 0usize;
    let mut prev: Option<&Glyph> = None;
    for g in glyphs {
        let new_run = match prev {
            Some(p) => p.op != g.op || g.bbox[0] - p.bbox[2] > g.size.max(1.0) * cell_gap(Some(&p), Some(&g)) || (g.bbox[1] - p.bbox[1]).abs() > g.size * 0.5,
            None => true,
        };
        if new_run {
            key += 1;
        }
        by_run.entry(key).or_default().push(g);
        prev = Some(g);
    }
    let tables = detect_tables(&by_run);
    let mut out = Vec::new();
    for (t, shape) in tables.shapes.iter().enumerate() {
        let width = shape.iter().flat_map(|row| row.iter().map(|(c, n)| c + n)).max().unwrap_or(0);
        let mut grid: Vec<Vec<Vec<&Glyph>>> = vec![vec![Vec::new(); width]; shape.len()];
        // (In the order of the page, for pieces at the same place.)
        let mut cells: Vec<_> = tables.cells.iter().filter(|(_, cell)| cell.0 == t).collect();
        cells.sort();
        let mut members = Vec::new();
        for (run, cell) in cells {
            grid[cell.1][cell.2].extend(by_run[run].iter().copied());
            members.extend(by_run[run].iter().copied());
        }
        out.push((
            grid.into_iter()
                .map(|row| {
                    row.into_iter()
                        .map(|mut parts| {
                            parts.sort_by(|a, b| a.bbox[0].total_cmp(&b.bbox[0]));
                            let t = glyph_text(&parts).split_whitespace().collect::<Vec<_>>().join(" ");
                            // A spreadsheet reads "-0.15" as a number, but not "−0.15" as printed.
                            match t.strip_prefix(['−', '–']).map(str::trim_start) {
                                Some(n) if n.starts_with(|c: char| c.is_ascii_digit() || c == '.') => format!("-{n}"),
                                _ => t,
                            }
                        })
                        .collect()
                })
                .collect(),
            members,
        ));
    }
    out
}

/// Splits TJ arrays at wide gaps (over 0.7 em) into consecutive TJ operators, so
/// table cells drawn by one operator can be tagged separately. Rendering is
/// unchanged: each TJ continues where the previous one left the text position.
fn split_wide_tj(ops: Vec<Operation>) -> (Vec<Operation>, bool) {
    let mut changed = false;
    let mut out = Vec::with_capacity(ops.len());
    for op in ops {
        let Some(Object::Array(items)) = (op.operator == "TJ").then(|| op.operands.first()).flatten() else {
            out.push(op);
            continue;
        };
        let mut piece: Vec<Object> = Vec::new();
        for item in items {
            let gap = match item {
                Object::Integer(i) => -(*i as f64),
                Object::Real(r) => -(*r as f64),
                _ => 0.0,
            };
            if gap > 700.0 && piece.iter().any(|o| matches!(o, Object::String(..))) {
                out.push(Operation::new("TJ", vec![Object::Array(std::mem::take(&mut piece))]));
                changed = true;
            }
            piece.push(item.clone());
        }
        out.push(Operation::new("TJ", vec![Object::Array(piece)]));
    }
    (out, changed)
}

/// Tags an untagged document: paragraphs, headings (by font size), lists, tables and figures,
/// in content order, under a Document element. Sets /MarkInfo, /Lang (if
/// missing) and DisplayDocTitle. Figures still need alternative text.
// ponytail: structure follows content-stream order per page, which is reading order for most generated PDFs but not for every layout; the top row of a table is tagged TH (column headers); row headers are not detected.
pub fn auto_tag(doc: &mut Document, lang: &str) -> Result<TagReport> {
    if doc.catalog()?.has(b"StructTreeRoot") {
        return Err(GlyphbindError::InvalidArgument("This document is already tagged".into()));
    }
    let mut report = TagReport::default();
    let root_id = doc.new_object_id();
    let doc_elem_id = doc.new_object_id();
    let mut children = Vec::new();
    let mut parent_nums = Vec::new();

    for (index, (page_no, page_id)) in doc.get_pages().into_iter().enumerate() {
        let (_, ops, _) = crate::text::page_content(doc, page_no)?;
        let (ops, split) = split_wide_tj(ops);
        if split {
            crate::text::set_page_content(doc, page_id, ops.clone())?;
        }
        // Only images get Figure tags; form XObjects are left as they are.
        let res = crate::inspect::inherited_attr(doc, page_id, b"Resources").cloned();
        let is_image = |op: &Operation| -> bool {
            let Some(name) = op.operands.first().and_then(|n| n.as_name().ok()) else { return false };
            let Some(Object::Dictionary(r)) = res.as_ref().map(|o| deref(doc, o)) else { return false };
            r.get(b"XObject")
                .ok()
                .and_then(|x| deref(doc, x).as_dict().ok())
                .and_then(|x| x.get(name).ok())
                .and_then(|o| deref(doc, o).as_stream().ok())
                .is_some_and(|s| s.dict.get(b"Subtype").and_then(Object::as_name).ok() == Some(b"Image".as_slice()))
        };
        let glyphs = crate::text::page_glyphs(doc, page_no)?;
        let (found, shapes) = spans(&ops, &glyphs);
        let found: Vec<Span> = found.into_iter().filter(|s| s.role != "Figure" || is_image(&ops[s.start])).collect();
        if found.is_empty() {
            continue;
        }
        let mut new_ops = Vec::with_capacity(ops.len() + found.len() * 2);
        let mut page_elems = Vec::new();
        let mut it = found.iter().peekable();
        let mut current_list: Option<ObjectId> = None;
        // Table > TR > TD, created whole when its first cell is reached (rows in top-to-bottom order).
        let mut table_cells: HashMap<usize, Vec<HashMap<usize, ObjectId>>> = HashMap::new();
        for (i, op) in ops.into_iter().enumerate() {
            if let Some(s) = it.peek() {
                if s.start == i {
                    let mcid = page_elems.len() as i64;
                    let tag: &[u8] = if s.role == "LI" { b"LBody" } else { s.role.as_bytes() };
                    let elem_for_cell = s.cell.map(|(t, r, c)| {
                        current_list = None;
                        let grid = table_cells.entry(t).or_insert_with(|| {
                            let table = doc.add_object(Dictionary::from_iter(vec![("Type", Object::Name(b"StructElem".to_vec())), ("S", Object::Name(b"Table".to_vec())), ("P", Object::Reference(doc_elem_id))]));
                            children.push(Object::Reference(table));
                            report.tables += 1;
                            let mut grid: Vec<HashMap<usize, ObjectId>> = Vec::new();
                            let mut trs = Vec::new();
                            for (r, row) in shapes[t].iter().enumerate() {
                                let tr = doc.new_object_id();
                                // The top row is the column-header row, as in nearly every data table.
                                let header = r == 0 && shapes[t].len() > 1;
                                let mut tds = HashMap::new();
                                let mut kids = Vec::new();
                                for (col, span) in row {
                                    let tag: &[u8] = if header { b"TH" } else { b"TD" };
                                    let mut td = Dictionary::from_iter(vec![("Type", Object::Name(b"StructElem".to_vec())), ("S", Object::Name(tag.to_vec())), ("P", Object::Reference(tr)), ("Pg", Object::Reference(page_id)), ("K", Object::Array(vec![]))]);
                                    let mut attrs = Dictionary::from_iter(vec![("O", Object::Name(b"Table".to_vec()))]);
                                    if *span > 1 {
                                        attrs.set("ColSpan", Object::Integer(*span as i64));
                                    }
                                    if header {
                                        attrs.set("Scope", Object::Name(b"Column".to_vec()));
                                    }
                                    if attrs.len() > 1 {
                                        td.set("A", attrs);
                                    }
                                    let id = doc.add_object(td);
                                    tds.insert(*col, id);
                                    kids.push(Object::Reference(id));
                                }
                                doc.objects.insert(
                                    tr,
                                    Object::Dictionary(Dictionary::from_iter(vec![("Type", Object::Name(b"StructElem".to_vec())), ("S", Object::Name(b"TR".to_vec())), ("P", Object::Reference(table)), ("K", Object::Array(kids))])),
                                );
                                trs.push(Object::Reference(tr));
                                grid.push(tds);
                            }
                            if let Ok(d) = doc.get_dictionary_mut(table) {
                                d.set("K", Object::Array(trs));
                            }
                            grid
                        });
                        let td = grid[r][&c];
                        if let Ok(Object::Array(k)) = doc.get_dictionary_mut(td).and_then(|d| d.get_mut(b"K")) {
                            k.push(Object::Integer(mcid));
                        }
                        td
                    });
                    let props = Dictionary::from_iter(vec![("MCID", Object::Integer(mcid))]);
                    new_ops.push(Operation::new("BDC", vec![Object::Name(tag.to_vec()), Object::Dictionary(props)]));
                    let elem = if let Some(td) = elem_for_cell {
                        report.table_cells += 1;
                        td
                    } else if s.role == "LI" {
                        // L > LI > LBody; consecutive items share one L.
                        let list = match current_list {
                            Some(l) => l,
                            None => {
                                let l = doc.add_object(Dictionary::from_iter(vec![("Type", Object::Name(b"StructElem".to_vec())), ("S", Object::Name(b"L".to_vec())), ("P", Object::Reference(doc_elem_id)), ("K", Object::Array(vec![]))]));
                                children.push(Object::Reference(l));
                                current_list = Some(l);
                                report.lists += 1;
                                l
                            }
                        };
                        let li = doc.new_object_id();
                        let body = doc.add_object(Dictionary::from_iter(vec![
                            ("Type", Object::Name(b"StructElem".to_vec())),
                            ("S", Object::Name(b"LBody".to_vec())),
                            ("P", Object::Reference(li)),
                            ("Pg", Object::Reference(page_id)),
                            ("K", Object::Integer(mcid)),
                        ]));
                        doc.objects.insert(
                            li,
                            Object::Dictionary(Dictionary::from_iter(vec![("Type", Object::Name(b"StructElem".to_vec())), ("S", Object::Name(b"LI".to_vec())), ("P", Object::Reference(list)), ("K", Object::Array(vec![Object::Reference(body)]))])),
                        );
                        if let Ok(Object::Array(k)) = doc.get_dictionary_mut(list).and_then(|d| d.get_mut(b"K")) {
                            k.push(Object::Reference(li));
                        }
                        report.list_items += 1;
                        body
                    } else {
                        current_list = None;
                        let elem = doc.add_object(Dictionary::from_iter(vec![
                            ("Type", Object::Name(b"StructElem".to_vec())),
                            ("S", Object::Name(s.role.as_bytes().to_vec())),
                            ("P", Object::Reference(doc_elem_id)),
                            ("Pg", Object::Reference(page_id)),
                            ("K", Object::Integer(mcid)),
                        ]));
                        children.push(Object::Reference(elem));
                        match s.role {
                            "Figure" => report.figures += 1,
                            "H1" => report.headings += 1,
                            _ => report.paragraphs += 1,
                        }
                        elem
                    };
                    page_elems.push(Object::Reference(elem));
                }
            }
            new_ops.push(op);
            if let Some(s) = it.peek() {
                if s.end == i + 1 {
                    new_ops.push(Operation::new("EMC", vec![]));
                    it.next();
                }
            }
        }
        crate::text::set_page_content(doc, page_id, new_ops)?;
        let page = doc.get_dictionary_mut(page_id)?;
        page.set("StructParents", Object::Integer(index as i64));
        if page.has(b"Annots") {
            page.set("Tabs", Object::Name(b"S".to_vec()));
        }
        parent_nums.push(Object::Integer(index as i64));
        parent_nums.push(Object::Array(page_elems));
    }
    let next_key = doc.get_pages().len() as i64;
    doc.objects.insert(
        doc_elem_id,
        Object::Dictionary(Dictionary::from_iter(vec![
            ("Type", Object::Name(b"StructElem".to_vec())),
            ("S", Object::Name(b"Document".to_vec())),
            ("P", Object::Reference(root_id)),
            ("K", Object::Array(children)),
        ])),
    );
    let parent_tree = doc.add_object(Dictionary::from_iter(vec![("Nums", Object::Array(parent_nums))]));
    doc.objects.insert(
        root_id,
        Object::Dictionary(Dictionary::from_iter(vec![
            ("Type", Object::Name(b"StructTreeRoot".to_vec())),
            ("K", Object::Reference(doc_elem_id)),
            ("ParentTree", Object::Reference(parent_tree)),
            ("ParentTreeNextKey", Object::Integer(next_key)),
        ])),
    );
    let cat = doc.catalog_mut()?;
    cat.set("StructTreeRoot", Object::Reference(root_id));
    cat.set("MarkInfo", Object::Dictionary(Dictionary::from_iter(vec![("Marked", Object::Boolean(true))])));
    if !cat.has(b"Lang") {
        cat.set("Lang", Object::string_literal(lang));
    }
    let mut prefs = match cat.get(b"ViewerPreferences") {
        Ok(Object::Dictionary(d)) => d.clone(),
        _ => Dictionary::new(),
    };
    prefs.set("DisplayDocTitle", Object::Boolean(true));
    cat.set("ViewerPreferences", Object::Dictionary(prefs));
    Ok(report)
}

/// Figure elements and their alternative text (empty = missing).
pub fn list_figures(doc: &Document) -> Vec<(ObjectId, u32, String)> {
    let pages: std::collections::HashMap<ObjectId, u32> = doc.get_pages().into_iter().map(|(n, id)| (id, n)).collect();
    let mut out: Vec<(ObjectId, u32, String)> = doc
        .objects
        .iter()
        .filter_map(|(id, o)| {
            let d = o.as_dict().ok()?;
            (d.get(b"S").and_then(Object::as_name).ok()? == b"Figure").then_some(())?;
            let page = d.get(b"Pg").and_then(Object::as_reference).ok().and_then(|p| pages.get(&p).copied()).unwrap_or(0);
            let alt = match d.get(b"Alt").map(|o| deref(doc, o)) {
                Ok(Object::String(s, _)) => crate::inspect::decode_text_string(s),
                _ => String::new(),
            };
            Some((*id, page, alt))
        })
        .collect();
    out.sort_by_key(|f| (f.1, f.0));
    out
}

pub fn set_figure_alt(doc: &mut Document, figure: ObjectId, alt: &str) -> Result<()> {
    doc.get_dictionary_mut(figure)?.set("Alt", crate::inspect::encode_text_string(alt));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prose_equations_and_plot_axes_are_no_tables() {
        // Rows of (left, text); each character is 5 wide, as in 10 pt type.
        let rows = |r: &[&[(f64, &str)]]| -> Vec<Vec<(f64, f64, String)>> { r.iter().map(|r| r.iter().map(|(x, t)| (*x, x + t.chars().count() as f64 * 5.0, t.to_string())).collect()).collect() };
        let values = rows(&[&[(0.0, "SiO2"), (60.0, "44.2"), (120.0, "45.1")], &[(0.0, "MgO"), (60.0, "38.0"), (120.0, "37.2")], &[(0.0, "FeO"), (60.0, "8.10"), (120.0, "–")]]);
        let words = rows(&[&[(0.0, "Shankland"), (55.0, "T."), (75.0, "J.,"), (100.0, "Linhardt"), (150.0, "S.,")], &[(0.0, "diffusivity"), (65.0, "of olivine")]]);
        assert!(word_by_word(&words, 10.0) && !word_by_word(&values, 10.0));
        let ticks = rows(&[&[(0.0, "a"), (90.0, "b")], &[(0.0, "10"), (30.0, "20"), (60.0, "30"), (90.0, "40"), (120.0, "50")], &[(50.0, "Pressure (GPa)")]]);
        assert!(plot_axis(&ticks, 5) && !plot_axis(&values, 3));
        // A header of pressures over full rows of values is a table.
        let header = rows(&[&[(0.0, "10"), (30.0, "20"), (60.0, "30"), (90.0, "40")], &[(0.0, "1.2"), (30.0, "1.7"), (60.0, "1.1"), (90.0, "4.0")], &[(0.0, "1.3"), (30.0, "1.9"), (60.0, "2.1"), (90.0, "4.4")]]);
        assert!(!plot_axis(&header, 4));
        let formula = rows(&[&[(20.0, "aN")], &[(0.0, "K"), (20.0, "="), (90.0, "(2)")], &[(5.0, "eq"), (20.0, "0.5")]]);
        assert!(equation(&formula) && !equation(&values));
        assert!(!equation(&rows(&[&[(0.0, "100"), (30.0, "√"), (60.0, "×")], &[(0.0, "110"), (30.0, "√"), (60.0, "√")]])));
        let lines = rows(&[&[(0.0, "1"), (60.0, "Supplement")], &[(0.0, "2"), (90.0, "to")], &[(0.0, "3")]]);
        assert!(numbered_lines(&lines, 3) && !numbered_lines(&values, 3));
    }
    use lopdf::content::Operation;
    use lopdf::Dictionary;

    /// One page whose text is a single BT..ET block: heading, paragraph, three bullets, paragraph.
    fn one_block_page(lines: &[(&str, f64, f64)]) -> Document {
        placed_page(&lines.iter().map(|(t, s, y)| (*t, *s, 50.0, *y)).collect::<Vec<_>>())
    }

    /// One BT..ET block with each run placed at (x, y).
    fn placed_page(lines: &[(&str, f64, f64, f64)]) -> Document {
        use lopdf::content::Content;
        use lopdf::dictionary;
        let mut doc = Document::with_version("1.7");
        let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica", "Encoding" => "WinAnsiEncoding" });
        let mut ops = vec![Operation::new("BT", vec![])];
        for (text, size, x, y) in lines {
            ops.push(Operation::new("Tf", vec![Object::Name(b"F1".to_vec()), (*size).into()]));
            ops.push(Operation::new("Tm", vec![1.into(), 0.into(), 0.into(), 1.into(), (*x).into(), (*y).into()]));
            let bytes: Vec<u8> = text.chars().map(|c| if c == '•' { 0x95 } else { c as u8 }).collect();
            ops.push(Operation::new("Tj", vec![Object::String(bytes, lopdf::StringFormat::Literal)]));
        }
        ops.push(Operation::new("ET", vec![]));
        let content = doc.add_object(lopdf::Stream::new(Dictionary::new(), Content { operations: ops }.encode().unwrap()));
        let pages = doc.new_object_id();
        let page = doc.add_object(dictionary! { "Type" => "Page", "Parent" => pages, "MediaBox" => vec![0.into(), 0.into(), 400.into(), 400.into()], "Contents" => content, "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } } });
        doc.objects.insert(pages, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }));
        let cat = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages });
        doc.trailer.set("Root", cat);
        doc
    }

    #[test]
    fn tables_become_table_rows_and_cells() {
        let mut items = vec![("Table 1. Lattice spacings", 10.0, 50.0, 360.0), ("The d-spacings below were measured on two grains of the vein.", 10.0, 50.0, 345.0)];
        let rows = [["hkl", "d (obs)", "d (calc)"], ["110", "4.309", "4.3087"], ["111", "3.260", "3.2587"], ["020", "3.139", "3.1394"]];
        for (r, row) in rows.iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                items.push((cell, 10.0, 60.0 + c as f64 * 90.0, 320.0 - r as f64 * 14.0));
            }
        }
        items.push(("Values agree within error.", 10.0, 50.0, 240.0));
        let mut doc = placed_page(&items);
        let before = crate::text::page_text(&doc, 1);
        let r = auto_tag(&mut doc, "en").unwrap();
        assert_eq!((r.tables, r.table_cells, r.paragraphs), (1, 12, 2), "{r:?}");
        assert_eq!(crate::text::page_text(&doc, 1), before);
        let table = doc.objects.values().filter_map(|o| o.as_dict().ok()).find(|d| d.get(b"S").and_then(Object::as_name).ok() == Some(b"Table".as_slice())).unwrap();
        let trs = table.get(b"K").unwrap().as_array().unwrap();
        assert_eq!(trs.len(), 4);
        let tr0 = doc.get_dictionary(trs[0].as_reference().unwrap()).unwrap();
        assert_eq!(tr0.get(b"K").unwrap().as_array().unwrap().len(), 3);
        let s_of = |tr: &Object| -> Vec<Vec<u8>> {
            let tr = doc.get_dictionary(tr.as_reference().unwrap()).unwrap();
            tr.get(b"K").unwrap().as_array().unwrap().iter().map(|c| doc.get_dictionary(c.as_reference().unwrap()).unwrap().get(b"S").unwrap().as_name().unwrap().to_vec()).collect()
        };
        assert_eq!(s_of(&trs[0]), vec![b"TH".to_vec(); 3]);
        assert_eq!(s_of(&trs[1]), vec![b"TD".to_vec(); 3]);
        // Extracted as text rows, without changing the page.
        let fresh = placed_page(&items);
        let t = extract_tables(&fresh, 1);
        assert_eq!(t.len(), 1);
        assert_eq!(t[0][0], ["hkl", "d (obs)", "d (calc)"]);
        assert_eq!(t[0][3], ["020", "3.139", "3.1394"]);
        // Subscripts stay in their cell; words of the next column of text are left out.
        let mut items = vec![];
        for (r, row) in [["SiO", "56.38", "56.44"], ["TiO", "0.20", "n.d."], ["FeO", "13.70", "13.76"], ["MgO", "27.94", "27.86"], ["Total", "99.80", "100"]].iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                items.push((*cell, 10.0, 60.0 + c as f64 * 60.0, 320.0 - r as f64 * 14.0));
            }
        }
        items.extend([("2", 6.0, 77.0, 316.0), ("2", 6.0, 76.5, 302.0), ("rates of cooling", 10.0, 230.0, 306.0)]);
        let t = extract_tables(&placed_page(&items), 1);
        assert_eq!(t.len(), 1, "{t:?}");
        assert_eq!((t[0].len(), &t[0][0], &t[0][1]), (5, &["SiO2", "56.38", "56.44"].map(String::from).to_vec(), &["TiO2", "0.20", "n.d."].map(String::from).to_vec()));
        // Lines of the column of text beside a table do not cut it, a note across its columns
        // does not join them, and powers keep their value.
        let mut items = vec![("K80 is", 10.0, 60.0, 250.0), ("a mix of", 10.0, 110.0, 250.0), ("powders", 10.0, 160.0, 250.0)];
        for (r, row) in [["P", "k", "n"], ["15.0", "10", "3"], ["21.4", "10", "12"], ["22.1", "10", "3"], ["23.0", "10", "9"]].iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                items.push((*cell, 10.0, 60.0 + c as f64 * 60.0, 320.0 - r as f64 * 14.0));
            }
            items.push(("landite of the samples, which causes a different", 10.0, 230.0, 313.0 - r as f64 * 14.0));
        }
        items.extend([("6", 6.0, 131.5, 310.0), ("end.", 10.0, 230.0, 264.0)]);
        let t = extract_tables(&placed_page(&items), 1);
        assert_eq!(t.len(), 1, "{t:?}");
        assert_eq!((&t[0][1], &t[0][4]), (&["15.0", "10⁶", "3"].map(String::from).to_vec(), &["23.0", "10", "9"].map(String::from).to_vec()), "{t:?}");
        // A tall brace beside two rows does not make them one.
        let mut items = vec![("}", 24.0, 140.0, 299.0)];
        for (r, row) in [["Si", "3.00", "3.10"], ["Al", "2.92", "2.95"], ["Fe", "0.01", "0.02"], ["Mg", "0.50", "0.52"]].iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                items.push((*cell, 8.0, 60.0 + c as f64 * 50.0, 320.0 - r as f64 * 10.0));
            }
        }
        let t = extract_tables(&placed_page(&items), 1);
        assert_eq!((t.len(), t[0].len(), &t[0][2]), (1, 4, &["Fe", "0.01", "0.02"].map(String::from).to_vec()), "{t:?}");
        // The index of a book, numbered equations, bullets and labels in a figure are none either;
        // counts in brackets in the last column are values.
        let set = |rows: &[&[&str]]| {
            let items: Vec<_> = rows.iter().enumerate().flat_map(|(r, row)| row.iter().enumerate().filter(|(_, c)| !c.is_empty()).map(move |(c, cell)| (*cell, 10.0, 40.0 + c as f64 * 90.0, 340.0 - r as f64 * 14.0))).collect();
            extract_tables(&placed_page(&items), 1).len()
        };
        assert_eq!(set(&[&["Matrix, 192", "Rules, 186"], &["Maxwell, 38", "Python, 26"], &["Method, 44", "Scaling, 33"], &["Moho, 5, 7", "Schur, 172"]]), 0);
        assert_eq!(set(&[&["u - v", "a b", "(12)"], &["k T", "c d", ""], &["w - v", "e f", "(13)"]]), 0);
        assert_eq!(set(&[&["•", "Impurities"], &["•", "Peaks 12"], &["•", "Drift"]]), 0);
        let labels = |n: usize| (0..6).map(|r| (0..n).map(|c| (c as f64 * 40.0 + 5.0 * r as f64, 0.0, "12".to_string())).collect()).collect::<Vec<_>>();
        assert!(labels_or_list(&labels(2), 9) && !labels_or_list(&labels(3), 9));
        assert_eq!(set(&[&["Ag", "106", "(8)"], &["Au", "142", "(9)"], &["Bi", "48.9", "(10)"], &["Cd", "530", "(11)"]]), 1);
        // Columns of numbers set close together stay apart; a value keeps its error.
        let mut items = vec![];
        for (r, row) in [["SiO2", "48.9 (1.43)", "51.2"], ["MgO", "32.5 (0.70)", "30.1"], ["FeO", "10.2 (0.31)", "12.4"], ["CaO", "11.7 (0.25)", "10.9"]].iter().enumerate() {
            for (cell, x) in row.iter().zip([60.0, 130.0, 188.5]) {
                items.push((*cell, 10.0, x, 320.0 - r as f64 * 12.0));
            }
        }
        let close = extract_tables(&placed_page(&items), 1);
        assert!(close.len() == 1 && close[0].iter().all(|r| r.len() == 3), "{close:?}");
        // The numbered lines of a program are no table.
        let program = |lines: &[[&str; 3]]| lines.iter().map(|l| l.iter().enumerate().map(|(i, t)| (i as f64 * 50.0, i as f64 * 50.0 + 20.0, t.to_string())).collect()).collect::<Vec<Vec<_>>>();
        assert!(labels_or_list(&program(&[["11", "for i", "range(9)"], ["12", "x = a", "+ b"], ["13", "if x", "== 3"], ["14", "print(x)", "end"]]), 3));
        assert!(!labels_or_list(&program(&[["11", "Olivine", "38.2"], ["12", "Pyroxene", "51.7"], ["13", "Garnet", "42.0"], ["14", "Spinel", "0.2"]]), 3));
        // Loosely set lines of running text are no table.
        let mut items = vec![];
        for (r, row) in [["veins", "found in", "shocked", "stones"], ["of the", "groundmass", "are often", "seen"], ["melting", "events in", "dusty", "clouds"]].iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                items.push((*cell, 10.0, 60.0 + c as f64 * 65.0, 320.0 - r as f64 * 12.0));
            }
        }
        assert!(extract_tables(&placed_page(&items), 1).is_empty());
        // Two-column body text is not mistaken for a table.
        let mut two_col: Vec<(&str, f64, f64, f64)> = Vec::new();
        for i in 0..6 {
            two_col.push(("Left column text that runs across most of the column width", 10.0, 30.0, 360.0 - i as f64 * 12.0));
            two_col.push(("Right column text that also runs across the column width", 10.0, 210.0, 360.0 - i as f64 * 12.0));
        }
        let mut doc = placed_page(&two_col);
        assert_eq!(auto_tag(&mut doc, "en").unwrap().tables, 0);
    }

    #[test]
    fn lists_and_paragraphs_inside_one_text_block() {
        assert!(list_marker("• apples") && list_marker("2) pears") && list_marker("(b) plums") && list_marker("iv. figs") && list_marker("1."));
        assert!(!list_marker("In 2019 we") && !list_marker("e.g. this") && !list_marker("Figure 3."));
        let mut doc = one_block_page(&[
            ("Methods", 18.0, 360.0),
            ("Samples were polished and", 10.0, 330.0),
            ("coated with carbon.", 10.0, 318.0),
            ("1. Raman spectra", 10.0, 290.0),
            ("2. EBSD maps", 10.0, 278.0),
            ("   of the shock veins", 10.0, 266.0),
            ("3. XRD patterns", 10.0, 254.0),
            ("All data are archived.", 10.0, 220.0),
        ]);
        let before = crate::text::page_text(&doc, 1);
        let r = auto_tag(&mut doc, "en").unwrap();
        assert_eq!((r.headings, r.lists, r.list_items, r.paragraphs), (1, 1, 3, 2), "{r:?}");
        assert_eq!(crate::text::page_text(&doc, 1), before);
        // Marked content stays inside the text object, properly nested.
        let content = String::from_utf8_lossy(&doc.get_page_content(doc.get_pages()[&1])).into_owned();
        let (bt, et) = (content.find("BT").unwrap(), content.rfind("ET").unwrap());
        assert!(content.contains("EMC
/LBody <</MCID 3>> BDC
/F1 10.0 Tf"), "{content}");
        assert!(content.matches("BDC").count() == 6 && content.matches("EMC").count() == 6, "{content}");
        assert!(content[..bt].matches("BDC").count() == content[..bt].matches("EMC").count(), "{content}");
        assert!(content[et..].matches("BDC").count() == 0 && content[et..].matches("EMC").count() == 0, "{content}");
        let l = doc.objects.values().filter_map(|o| o.as_dict().ok()).find(|d| d.get(b"S").and_then(Object::as_name).ok() == Some(b"L".as_slice())).unwrap();
        assert_eq!(l.get(b"K").unwrap().as_array().unwrap().len(), 3);
        crate::render::RenderSnapshot::from_document(&doc).unwrap().render_page(1, 1.0).unwrap();
    }

    #[test]
    fn auto_tag_marks_text_headings_and_figures() {
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        crate::stamp::add_text_at(&mut doc, 1, 0.1, 0.05, "Results", &crate::stamp::TextStyle { size: 20.0, ..Default::default() }).unwrap();
        crate::stamp::add_text_at(&mut doc, 1, 0.1, 0.3, "Body text one", &crate::stamp::TextStyle { size: 10.0, ..Default::default() }).unwrap();
        crate::stamp::add_text_at(&mut doc, 1, 0.1, 0.4, "Body text two", &crate::stamp::TextStyle { size: 10.0, ..Default::default() }).unwrap();
        let mut png = Vec::new();
        {
            let mut e = png::Encoder::new(&mut png, 2, 2);
            e.set_color(png::ColorType::Rgb);
            e.set_depth(png::BitDepth::Eight);
            e.write_header().unwrap().write_image_data(&[0; 12]).unwrap();
        }
        crate::media::add_image(&mut doc, 1, (0.5, 0.5), (0.9, 0.9), &png).unwrap();
        let before = crate::text::page_text(&doc, 1);
        let r = auto_tag(&mut doc, "en-US").unwrap();
        assert_eq!((r.headings, r.figures), (1, 1), "{r:?}");
        assert!(r.paragraphs >= 1);
        assert!(audit_accessibility(&doc).iter().all(|c| c.severity == Severity::Pass));
        assert_eq!(crate::text::page_text(&doc, 1), before, "tagging changed the text");
        crate::render::RenderSnapshot::from_document(&doc).unwrap().render_page(1, 1.0).unwrap();
        assert!(auto_tag(&mut doc, "en-US").is_err(), "tagged twice");
        let figs = list_figures(&doc);
        assert_eq!(figs.len(), 1);
        set_figure_alt(&mut doc, figs[0].0, "SEM image of seifertite").unwrap();
        assert_eq!(list_figures(&doc)[0].2, "SEM image of seifertite");
        // Saved and reloaded, the marked content survives.
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        let back = Document::load_mem(&bytes).unwrap();
        let content = String::from_utf8_lossy(&back.get_page_content(back.get_pages()[&1])).into_owned();
        assert!(content.contains("/H1 <</MCID 0>>BDC") || content.contains("/H1<</MCID 0>>BDC") || content.contains("BDC"), "{content}");
    }
}
