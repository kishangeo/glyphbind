//! Linearized ("Fast Web View") PDF writer, ISO 32000-1 Annex F: the first page
//! can be shown before the rest of the file arrives, and hint tables let a viewer
//! fetch any other page directly. Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
//!
//! Layout (Annex F parts): header · linearization dictionary · first-page xref
//! and trailer · catalog and open-document objects · primary hint stream ·
//! first page · other pages · shared objects · everything else · main xref.

use std::collections::{HashMap, HashSet, VecDeque};

use lopdf::{Dictionary, Document, Object, ObjectId, StringFormat};

use crate::error::{GlyphbindError, Result};

fn bad(msg: &str) -> GlyphbindError {
    GlyphbindError::InvalidArgument(msg.into())
}

// ----------------------------------------------------------------- serializer

fn is_regular(b: u8) -> bool {
    !matches!(b, b'\0' | b'\t' | b'\n' | 0x0C | b'\r' | b' ' | b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%' | b'#')
}

fn write_name(out: &mut Vec<u8>, n: &[u8]) {
    out.push(b'/');
    for &b in n {
        if is_regular(b) && (b'!'..=b'~').contains(&b) {
            out.push(b);
        } else {
            out.extend_from_slice(format!("#{b:02X}").as_bytes());
        }
    }
}

fn write_real(out: &mut Vec<u8>, r: f32) {
    if r.fract() == 0.0 && r.abs() < 1e9 {
        out.extend_from_slice(format!("{}", r as i64).as_bytes());
    } else {
        let s = format!("{r:.6}");
        out.extend_from_slice(s.trim_end_matches('0').trim_end_matches('.').as_bytes());
    }
}

fn write_obj(out: &mut Vec<u8>, o: &Object, map: &HashMap<ObjectId, u32>) {
    match o {
        Object::Null => out.extend_from_slice(b"null"),
        Object::Boolean(b) => out.extend_from_slice(if *b { b"true" } else { b"false" }),
        Object::Integer(i) => out.extend_from_slice(i.to_string().as_bytes()),
        Object::Real(r) => write_real(out, *r),
        Object::Name(n) => write_name(out, n),
        Object::String(s, StringFormat::Hexadecimal) => {
            out.push(b'<');
            for b in s {
                out.extend_from_slice(format!("{b:02x}").as_bytes());
            }
            out.push(b'>');
        }
        Object::String(s, StringFormat::Literal) => {
            out.push(b'(');
            for &b in s {
                match b {
                    b'(' | b')' | b'\\' => out.extend_from_slice(&[b'\\', b]),
                    b'\r' => out.extend_from_slice(b"\\r"),
                    b'\n' => out.extend_from_slice(b"\\n"),
                    _ => out.push(b),
                }
            }
            out.push(b')');
        }
        Object::Array(a) => {
            out.push(b'[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(b' ');
                }
                write_obj(out, x, map);
            }
            out.push(b']');
        }
        Object::Dictionary(d) => write_dict(out, d, map),
        Object::Stream(s) => {
            let mut d = s.dict.clone();
            d.set("Length", Object::Integer(s.content.len() as i64));
            write_dict(out, &d, map);
            out.extend_from_slice(b"\nstream\n");
            out.extend_from_slice(&s.content);
            out.extend_from_slice(b"\nendstream");
        }
        Object::Reference(id) => match map.get(id) {
            Some(n) => out.extend_from_slice(format!("{n} 0 R").as_bytes()),
            None => out.extend_from_slice(b"null"), // dangling reference
        },
    }
}

fn write_dict(out: &mut Vec<u8>, d: &Dictionary, map: &HashMap<ObjectId, u32>) {
    out.extend_from_slice(b"<<");
    for (k, v) in d.iter() {
        write_name(out, k);
        out.push(b' ');
        write_obj(out, v, map);
    }
    out.extend_from_slice(b">>");
}

// ------------------------------------------------------------- object graph

fn refs_of(o: &Object, out: &mut Vec<ObjectId>, skip_parent: bool) {
    match o {
        Object::Reference(id) => out.push(*id),
        Object::Array(a) => a.iter().for_each(|x| refs_of(x, out, false)),
        Object::Dictionary(d) => {
            for (k, v) in d.iter() {
                // A page's /Parent leads to the page tree; its /Thumb thumbnail
                // belongs in the "other objects" part (Annex F.3, as qpdf lays it out).
                if skip_parent && (k == b"Parent" || k == b"Thumb") {
                    continue;
                }
                refs_of(v, out, false);
            }
        }
        Object::Stream(s) => {
            for (_, v) in s.dict.iter() {
                refs_of(v, out, false);
            }
        }
        _ => {}
    }
}

/// Objects reachable from `start` in breadth-first order, not entering `stop`
/// objects (other pages) and not following a page's /Parent.
fn reach(doc: &Document, start: &[ObjectId], stop: &HashSet<ObjectId>, pages: &HashSet<ObjectId>) -> Vec<ObjectId> {
    let mut seen: HashSet<ObjectId> = HashSet::new();
    let mut order = Vec::new();
    let mut queue: VecDeque<ObjectId> = start.iter().copied().collect();
    while let Some(id) = queue.pop_front() {
        if stop.contains(&id) || !seen.insert(id) {
            continue;
        }
        let Ok(obj) = doc.get_object(id) else { continue };
        order.push(id);
        let mut next = Vec::new();
        // Pages: don't climb to the page tree; other objects: /Parent of fields etc. is followed.
        refs_of(obj, &mut next, pages.contains(&id));
        queue.extend(next);
    }
    order
}

// ------------------------------------------------------------------- bits

struct BitWriter {
    out: Vec<u8>,
    acc: u8,
    n: u8,
}

impl BitWriter {
    fn new() -> Self {
        Self { out: Vec::new(), acc: 0, n: 0 }
    }
    fn bits(&mut self, value: u64, width: u32) {
        for i in (0..width).rev() {
            self.acc = (self.acc << 1) | ((value >> i) & 1) as u8;
            self.n += 1;
            if self.n == 8 {
                self.out.push(self.acc);
                self.acc = 0;
                self.n = 0;
            }
        }
    }
    fn align(&mut self) {
        if self.n > 0 {
            self.out.push(self.acc << (8 - self.n));
            self.acc = 0;
            self.n = 0;
        }
    }
}

fn nbits(v: u64) -> u32 {
    64 - v.leading_zeros()
}

// ----------------------------------------------------------------- writer

/// Serialized objects in the order they are written, by section.
struct Plan {
    /// New object number for each original id.
    map: HashMap<ObjectId, u32>,
    /// Part 4 (catalog first), part 6 (first page first), part 7 groups, part 8, part 9.
    part4: Vec<ObjectId>,
    part6: Vec<ObjectId>,
    part7: Vec<Vec<ObjectId>>,
    part8: Vec<ObjectId>,
    part9: Vec<ObjectId>,
    /// For each page after the first: original ids of the shared objects it uses.
    shared_users: Vec<Vec<ObjectId>>,
    lin_num: u32,
    hint_num: u32,
    total: u32,
    main_count: u32,
}

fn plan(doc: &Document) -> Result<Plan> {
    let page_ids: Vec<ObjectId> = doc.get_pages().into_values().collect();
    if page_ids.is_empty() {
        return Err(bad("The document has no pages"));
    }
    let pages: HashSet<ObjectId> = page_ids.iter().copied().collect();
    let root = doc.trailer.get(b"Root").and_then(Object::as_reference)?;
    let catalog = doc.get_dictionary(root)?;

    // Objects needed to open the document (Annex F.3 / qpdf: these catalog keys).
    let mut open_keys: Vec<&[u8]> = vec![b"ViewerPreferences", b"PageMode", b"Threads", b"OpenAction", b"AcroForm"];
    if catalog.get(b"PageMode").and_then(Object::as_name).ok() == Some(b"UseOutlines".as_slice()) {
        open_keys.push(b"Outlines");
    }
    let mut open_start = Vec::new();
    for k in open_keys {
        if let Ok(v) = catalog.get(k) {
            refs_of(v, &mut open_start, false);
        }
    }
    let open: Vec<ObjectId> = reach(doc, &open_start, &pages, &pages);
    let open_set: HashSet<ObjectId> = open.iter().copied().collect();

    // Which pages use each object.
    let mut users: HashMap<ObjectId, Vec<usize>> = HashMap::new();
    let mut per_page: Vec<Vec<ObjectId>> = Vec::new();
    for (i, pid) in page_ids.iter().enumerate() {
        let others: HashSet<ObjectId> = pages.iter().copied().filter(|p| p != pid).collect();
        let objs: Vec<ObjectId> = reach(doc, &[*pid], &others, &pages).into_iter().filter(|o| *o != root && !open_set.contains(o)).collect();
        for o in &objs {
            users.entry(*o).or_default().push(i);
        }
        per_page.push(objs);
    }
    let mut part4 = vec![root];
    part4.extend(open.iter().copied().filter(|o| *o != root));
    let part6: Vec<ObjectId> = per_page[0].clone();
    let first: HashSet<ObjectId> = part6.iter().copied().collect();
    let mut part7: Vec<Vec<ObjectId>> = Vec::new();
    let mut part8: Vec<ObjectId> = Vec::new();
    let mut placed8: HashSet<ObjectId> = HashSet::new();
    let mut shared_users = Vec::new();
    for objs in per_page.iter().skip(1) {
        let mut own = Vec::new();
        let mut shared = Vec::new();
        for o in objs {
            if first.contains(o) {
                shared.push(*o);
            } else if users[o].len() > 1 {
                shared.push(*o);
                if placed8.insert(*o) {
                    part8.push(*o);
                }
            } else {
                own.push(*o);
            }
        }
        part7.push(own);
        shared_users.push(shared);
    }
    // Everything else reachable from the trailer (page tree, info, outlines...).
    let placed: HashSet<ObjectId> = part4.iter().chain(part6.iter()).chain(part7.iter().flatten()).chain(part8.iter()).copied().collect();
    let mut trailer_refs = Vec::new();
    refs_of(&Object::Dictionary(doc.trailer.clone()), &mut trailer_refs, false);
    let part9: Vec<ObjectId> = reach(doc, &trailer_refs, &HashSet::new(), &HashSet::new()).into_iter().filter(|o| !placed.contains(o)).collect();

    // Numbering: main section (parts 7, 8, 9) gets 1..=M; the first-page section
    // (linearization dict, part 4, hint stream, part 6) follows.
    let mut map = HashMap::new();
    let mut n = 0u32;
    for id in part7.iter().flatten().chain(part8.iter()).chain(part9.iter()) {
        n += 1;
        map.insert(*id, n);
    }
    let main_count = n;
    let lin_num = n + 1;
    n += 1;
    for id in &part4 {
        n += 1;
        map.insert(*id, n);
    }
    n += 1;
    let hint_num = n;
    for id in &part6 {
        n += 1;
        map.insert(*id, n);
    }
    Ok(Plan { map, part4, part6, part7, part8, part9, shared_users, lin_num, hint_num, total: n, main_count })
}

fn obj_bytes(doc: &Document, id: ObjectId, map: &HashMap<ObjectId, u32>) -> Vec<u8> {
    let mut out = format!("{} 0 obj\n", map[&id]).into_bytes();
    if let Ok(o) = doc.get_object(id) {
        write_obj(&mut out, o, map);
    } else {
        out.extend_from_slice(b"null");
    }
    out.extend_from_slice(b"\nendobj\n");
    out
}

/// Builds the primary hint stream (page offset and shared object tables) from
/// offsets computed without the hint stream (Annex F.4).
fn hint_stream(p: &Plan, off: &HashMap<u32, usize>, len: &HashMap<u32, usize>, e_adj: usize) -> Vec<u8> {
    let num = |id: &ObjectId| p.map[id];
    // Page sections.
    let first_page_off = off[&num(&p.part6[0])];
    let mut nobjects = vec![p.part6.len() as u64];
    let mut lengths = vec![(e_adj - first_page_off) as u64];
    for g in &p.part7 {
        nobjects.push(g.len() as u64);
        lengths.push(g.iter().map(|id| len[&num(id)] as u64).sum());
    }
    // Shared object table: first-page objects, then part 8.
    let shared: Vec<ObjectId> = p.part6.iter().chain(p.part8.iter()).copied().collect();
    let index: HashMap<ObjectId, u64> = shared.iter().enumerate().map(|(i, id)| (*id, i as u64)).collect();
    let mut refs: Vec<Vec<u64>> = vec![vec![]];
    for s in &p.shared_users {
        let mut r: Vec<u64> = s.iter().map(|id| index[id]).collect();
        r.sort_unstable();
        refs.push(r);
    }
    let (min_n, max_n) = (*nobjects.iter().min().unwrap(), *nobjects.iter().max().unwrap());
    let (min_l, max_l) = (*lengths.iter().min().unwrap(), *lengths.iter().max().unwrap());
    let max_shared = refs.iter().map(|r| r.len() as u64).max().unwrap_or(0);
    let max_id = refs.iter().flatten().copied().max().unwrap_or(0);
    let (nb_n, nb_l, nb_s, nb_id) = (nbits(max_n - min_n), nbits(max_l - min_l), nbits(max_shared), nbits(max_id));

    let mut w = BitWriter::new();
    w.bits(min_n, 32);
    w.bits(first_page_off as u64, 32);
    w.bits(nb_n as u64, 16);
    w.bits(min_l, 32);
    w.bits(nb_l as u64, 16);
    w.bits(0, 32); // least content stream offset
    w.bits(0, 16);
    w.bits(min_l, 32); // content stream length: the whole page
    w.bits(nb_l as u64, 16);
    w.bits(nb_s as u64, 16);
    w.bits(nb_id as u64, 16);
    w.bits(0, 16); // numerator bits
    w.bits(4, 16); // denominator
    for v in &nobjects {
        w.bits(v - min_n, nb_n);
    }
    w.align();
    for v in &lengths {
        w.bits(v - min_l, nb_l);
    }
    w.align();
    for r in &refs {
        w.bits(r.len() as u64, nb_s);
    }
    w.align();
    for r in &refs {
        for id in r {
            w.bits(*id, nb_id);
        }
    }
    w.align();
    // Shared-object numerators take 0 bits each, so that group is empty.
    for v in &lengths {
        w.bits(v - min_l, nb_l);
    }
    w.align();
    let shared_offset = w.out.len();

    let lens: Vec<u64> = shared.iter().map(|id| len[&num(id)] as u64).collect();
    let (min_g, max_g) = (*lens.iter().min().unwrap_or(&0), *lens.iter().max().unwrap_or(&0));
    let nb_g = nbits(max_g - min_g);
    let first_shared = p.part8.first();
    w.bits(first_shared.map_or(0, |id| num(id) as u64), 32);
    w.bits(first_shared.map_or(0, |id| off[&num(id)] as u64), 32);
    w.bits(p.part6.len() as u64, 32);
    w.bits(shared.len() as u64, 32);
    w.bits(0, 16); // bits for objects per group (one object each)
    w.bits(min_g, 32);
    w.bits(nb_g as u64, 16);
    for l in &lens {
        w.bits(l - min_g, nb_g);
    }
    w.align();
    for _ in &lens {
        w.bits(0, 1); // no MD5 signatures
    }
    w.align();

    let mut dict = Dictionary::new();
    dict.set("S", Object::Integer(shared_offset as i64));
    let mut st = lopdf::Stream::new(dict, w.out);
    let _ = st.compress();
    let mut out = Vec::new();
    write_obj(&mut out, &Object::Stream(st), &HashMap::new());
    out
}

/// Writes `doc` as a linearized PDF.
pub fn linearize(doc: &Document) -> Result<Vec<u8>> {
    if doc.is_encrypted() {
        return Err(bad("Fast Web View cannot be applied to an encrypted document"));
    }
    let mut doc = doc.clone();
    if !doc.trailer.has(b"ID") {
        let mut id = [0u8; 16];
        getrandom::fill(&mut id).map_err(|e| bad(&e.to_string()))?;
        let s = Object::String(id.to_vec(), StringFormat::Hexadecimal);
        doc.trailer.set("ID", Object::Array(vec![s.clone(), s]));
    }
    let p = plan(&doc)?;
    let version = if doc.version.is_empty() { "1.7".to_string() } else { doc.version.clone() };
    let body: HashMap<u32, Vec<u8>> = p.map.iter().map(|(id, n)| (*n, obj_bytes(&doc, *id, &p.map))).collect();
    let first_count = p.total - p.main_count; // lin dict, part 4, hint, part 6

    // Two passes: the first, with an empty hint stream, gives the offsets the hint
    // tables need (they are defined as if the hint stream were absent).
    let mut hint: Vec<u8> = Vec::new();
    let mut fixed: Option<(usize, usize, usize, usize, usize)> = None; // L, H offset, H length, E, T
    for pass in 0..3 {
        let mut out: Vec<u8> = Vec::new();
        let mut off: HashMap<u32, usize> = HashMap::new();
        out.extend_from_slice(format!("%PDF-{version}\n%\u{e2}\u{e3}\u{cf}\u{d3}\n").as_bytes());
        // Linearization dictionary, fixed width so its values can be filled in.
        off.insert(p.lin_num, out.len());
        let (l, h0, h1, e, t) = fixed.unwrap_or((0, 0, 0, 0, 0));
        let first_page_num = p.map[&p.part6[0]];
        let lin = format!(
            "{} 0 obj\n<< /Linearized 1 /L {l:<10} /H [ {h0:<10} {h1:<10} ] /O {first_page_num} /E {e:<10} /N {} /T {t:<10} >>\nendobj\n",
            p.lin_num,
            p.part7.len() + 1
        );
        out.extend_from_slice(lin.as_bytes());
        // First-page cross-reference section and trailer.
        let first_xref = out.len();
        let trailer_tail = {
            let mut t = Vec::new();
            let mut tr = doc.trailer.clone();
            tr.remove(b"Prev");
            tr.remove(b"XRefStm");
            tr.remove(b"Encrypt");
            tr.set("Size", Object::Integer(p.total as i64 + 1));
            write_dict(&mut t, &tr, &p.map);
            t
        };
        let entries_at = out.len() + format!("xref\n{} {}\n", p.lin_num, first_count).len();
        // Entries are filled after layout; reserve 20 bytes each.
        out.extend_from_slice(format!("xref\n{} {}\n", p.lin_num, first_count).as_bytes());
        out.resize(out.len() + 20 * first_count as usize, b' ');
        out.extend_from_slice(b"trailer\n");
        out.extend_from_slice(&trailer_tail[..trailer_tail.len() - 2]);
        let prev_at = out.len() + b" /Prev ".len();
        out.extend_from_slice(b" /Prev 0000000000 >>\nstartxref\n0\n%%EOF\n");

        for id in &p.part4 {
            let n = p.map[id];
            off.insert(n, out.len());
            out.extend_from_slice(&body[&n]);
        }
        let hint_start = out.len();
        off.insert(p.hint_num, out.len());
        if pass > 0 {
            out.extend_from_slice(format!("{} 0 obj\n", p.hint_num).as_bytes());
            out.extend_from_slice(&hint);
            out.extend_from_slice(b"\nendobj\n");
        }
        let hint_len = out.len() - hint_start;
        for id in &p.part6 {
            let n = p.map[id];
            off.insert(n, out.len());
            out.extend_from_slice(&body[&n]);
        }
        let end_first_page = out.len();
        for id in p.part7.iter().flatten().chain(p.part8.iter()).chain(p.part9.iter()) {
            let n = p.map[id];
            off.insert(n, out.len());
            out.extend_from_slice(&body[&n]);
        }
        // Main cross-reference section.
        let main_xref = out.len();
        let head = format!("xref\n0 {}\n", p.main_count + 1);
        let t_off = out.len() + head.len() - 1; // the newline before the first entry
        out.extend_from_slice(head.as_bytes());
        out.extend_from_slice(b"0000000000 65535 f \n");
        for n in 1..=p.main_count {
            out.extend_from_slice(format!("{:010} 00000 n \n", off[&n]).as_bytes());
        }
        out.extend_from_slice(format!("trailer\n<< /Size {} >>\nstartxref\n{first_xref}\n%%EOF\n", p.main_count + 1).as_bytes());

        // Fill the first-page xref entries and /Prev.
        for (k, n) in (p.lin_num..p.lin_num + first_count).enumerate() {
            let e = format!("{:010} 00000 n \n", off[&n]);
            out[entries_at + 20 * k..entries_at + 20 * (k + 1)].copy_from_slice(e.as_bytes());
        }
        out[prev_at..prev_at + 10].copy_from_slice(format!("{main_xref:010}").as_bytes());

        if pass == 0 {
            // Offsets with no hint stream = the "as if absent" offsets of Annex F.
            let lens: HashMap<u32, usize> = {
                let mut starts: Vec<(usize, u32)> = off.iter().map(|(n, o)| (*o, *n)).filter(|(_, n)| *n != p.hint_num).collect();
                starts.sort();
                let mut m = HashMap::new();
                for w in starts.windows(2) {
                    m.insert(w[0].1, w[1].0 - w[0].0);
                }
                if let Some(last) = starts.last() {
                    m.insert(last.1, main_xref - last.0);
                }
                m
            };
            hint = hint_stream(&p, &off, &lens, end_first_page);
            continue;
        }
        let new_fixed = (out.len(), hint_start, hint_len, end_first_page, t_off);
        if fixed == Some(new_fixed) {
            return Ok(out);
        }
        fixed = Some(new_fixed);
    }
    Err(bad("Could not settle the linearized layout"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bit_writer_packs_msb_first() {
        let mut w = BitWriter::new();
        w.bits(0b101, 3);
        w.align();
        w.bits(0xABCD, 16);
        assert_eq!(w.out, [0b1010_0000, 0xAB, 0xCD]);
        assert_eq!((nbits(0), nbits(1), nbits(56)), (0, 1, 6));
    }

    #[test]
    fn linearized_file_reads_back() {
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        for _ in 0..3 {
            crate::pages::insert_blank_page(&mut doc, 1, 300.0, 300.0).unwrap();
        }
        crate::stamp::stamp_pages(&mut doc, &[], crate::stamp::Anchor::Center, &Default::default(), |p, _| format!("Page {p}")).unwrap();
        let bytes = linearize(&doc).unwrap();
        assert!(bytes.windows(13).any(|w| w == b"/Linearized 1"));
        let back = Document::load_mem(&bytes).unwrap();
        assert_eq!(back.get_pages().len(), 4);
        for p in 1..=4 {
            assert!(crate::text::page_text(&back, p).contains(&format!("Page {p}")));
        }
        // /L is the file length.
        let s = String::from_utf8_lossy(&bytes[..300]).into_owned();
        let l: usize = s.split("/L ").nth(1).unwrap().split_whitespace().next().unwrap().parse().unwrap();
        assert_eq!(l, bytes.len());
    }
}
