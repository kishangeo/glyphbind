//! Reading page content without losing inline images.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use lopdf::content::Content;
use lopdf::{Object, Stream};

/// Reads a content stream's operations. lopdf skips inline images it cannot size (any with a
/// filter) and leaves a bare "BI", which would break the page when it is written again: those
/// get their image back here, data still encoded, so they survive a rewrite.
pub(crate) fn decode(data: &[u8]) -> lopdf::Result<Content> {
    let mut content = Content::decode(data)?;
    if !content.operations.iter().any(|op| op.operator == "BI" && op.operands.is_empty()) {
        return Ok(content);
    }
    let space = |i: usize| data.get(i).is_none_or(|b| b.is_ascii_whitespace() || *b == 0);
    let mut i = 0;
    for op in content.operations.iter_mut().filter(|op| op.operator == "BI") {
        let Some(start) = next_inline_image(data, i) else { break };
        let Some(id) = (start + 1..data.len()).find(|&k| data[k..].starts_with(b"ID") && (space(k - 1) || data[k - 1] == b']' || data[k - 1] == b'>') && space(k + 2)) else { break };
        let from = (id + if data[id + 2..].starts_with(b"\r\n") { 4 } else { 3 }).min(data.len());
        if let Some(Object::Stream(s)) = op.operands.first() {
            i = from + s.content.len();
            continue;
        }
        let Some(end) = (from..data.len()).find(|&k| space(k) && data[k + 1..].starts_with(b"EI") && space(k + 3)) else { break };
        i = end + 3;
        let dict = [b"<<", &data[start..id], b">> DP"].concat();
        if let Some(Object::Dictionary(d)) = Content::decode(&dict).ok().and_then(|c| c.operations.into_iter().next()).and_then(|o| o.operands.into_iter().next()) {
            op.operands = vec![Object::Stream(Stream::new(d, data[from..end].to_vec()))];
        }
    }
    // One that still cannot be read is left out: a lone "BI" would swallow the rest of the page.
    content.operations.retain(|op| op.operator != "BI" || !op.operands.is_empty());
    Ok(content)
}

/// Where the next inline image's entries start (just after its "BI"); strings and comments
/// are skipped.
fn next_inline_image(data: &[u8], mut i: usize) -> Option<usize> {
    while i < data.len() {
        match data[i] {
            b'(' => {
                let mut depth = 0;
                while i < data.len() {
                    match data[i] {
                        b'\\' => i += 1,
                        b'(' => depth += 1,
                        b')' => depth -= 1,
                        _ => {}
                    }
                    i += 1;
                    if depth == 0 {
                        break;
                    }
                }
            }
            b'%' => i += data[i..].iter().position(|b| matches!(b, b'\r' | b'\n')).unwrap_or(data.len() - i),
            b'/' | b'A'..=b'Z' | b'a'..=b'z' => {
                let n = 1 + data[i + 1..].iter().position(|b| b.is_ascii_whitespace() || b"()<>[]{}/%\0".contains(b)).unwrap_or(data.len() - i - 1);
                if &data[i..i + n] == b"BI" {
                    return Some(i + n);
                }
                i += n;
            }
            _ => i += 1,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Compressed inline images (Distiller's 1x1 rules, small pictures) used to become a lone
    /// "BI" when a page was rewritten, which lost everything after them.
    #[test]
    fn inline_images_with_a_filter_survive_a_rewrite() {
        let page = b"q (a BI ID) Tj BI /W 2 /H 1 /BPC 8 /CS /G ID \x20BEI EI BI /W 1 /H 1 /IM true /BPC 1 /F [/AHx] ID\r\n80> EI (after) Tj BI\n/CS/RGB\n/F/Fl\n/DP<</Predictor 15>>\nID x\x01\x02\nEI Q";
        let c = decode(page).unwrap();
        let again = decode(&c.encode().unwrap()).unwrap();
        for c in [&c, &again] {
            let names: Vec<&str> = c.operations.iter().map(|o| o.operator.as_str()).collect();
            assert!(names.ends_with(&["BI", "Tj", "BI", "Q"]), "{names:?}");
            let data: Vec<&[u8]> = c.operations.iter().filter_map(|o| o.operands.first()?.as_stream().ok()).map(|s| s.content.as_slice()).collect();
            assert!(data.ends_with(&[b"80>", b"x\x01\x02"]), "{data:?}");
        }
    }
}
