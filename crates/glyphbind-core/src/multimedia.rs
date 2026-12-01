//! Rich media: list, extract and insert video, sound and 3D content.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

use crate::error::{GlyphbindError, Result};
use crate::inspect::{decode_text_string, deref, encode_text_string};

/// One piece of media in the document.
#[derive(Debug, Clone)]
pub struct MediaItem {
    pub page: u32,
    /// Screen (video / sound clip), RichMedia, 3D, Sound or Movie.
    pub kind: String,
    pub name: String,
    pub mime: String,
    /// Size of the embedded data (0 when the media is an external file).
    pub size: usize,
    stream: Option<ObjectId>,
    /// Sound annotation parameters (rate, channels, bits, signed) to wrap raw samples as WAV.
    sound: Option<(u32, u16, u16, bool)>,
}

impl MediaItem {
    pub fn embedded(&self) -> bool {
        self.stream.is_some()
    }

    /// A file name to save it under.
    pub fn file_name(&self) -> String {
        if self.sound.is_some() {
            return format!("{}.wav", self.name);
        }
        if self.name.contains('.') {
            return self.name.clone();
        }
        let ext = match self.mime.as_str() {
            "model/u3d" => "u3d",
            "model/prc" => "prc",
            m => m.rsplit('/').next().unwrap_or("bin"),
        };
        format!("{}.{ext}", self.name)
    }
}

fn text(doc: &Document, o: &Object) -> String {
    match deref(doc, o) {
        Object::String(s, _) => decode_text_string(s),
        Object::Name(n) => String::from_utf8_lossy(n).into_owned(),
        _ => String::new(),
    }
}

/// The embedded stream and file name of a file specification (or a bare stream).
fn file_spec(doc: &Document, o: &Object) -> (Option<ObjectId>, String) {
    if let Object::Reference(id) = o {
        if doc.get_object(*id).is_ok_and(|s| s.as_stream().is_ok()) {
            return (Some(*id), String::new());
        }
    }
    let Ok(fs) = deref(doc, o).as_dict() else {
        return (None, text(doc, o));
    };
    let name = fs.get(b"UF").or_else(|_| fs.get(b"F")).map(|n| text(doc, n)).unwrap_or_default();
    let stream = fs
        .get(b"EF")
        .ok()
        .and_then(|ef| deref(doc, ef).as_dict().ok())
        .and_then(|ef| ef.get(b"UF").or_else(|_| ef.get(b"F")).ok())
        .and_then(|o| o.as_reference().ok());
    (stream, name)
}

fn mime_of(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "avi" => "video/x-msvideo",
        "wmv" => "video/x-ms-wmv",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "wav" => "audio/wav",
        "u3d" => "model/u3d",
        "prc" => "model/prc",
        _ => "application/octet-stream",
    }
}

/// Every video, sound, 3D model and rich-media asset attached to an annotation.
pub fn list_media(doc: &Document) -> Vec<MediaItem> {
    let mut out = Vec::new();
    for (page, pid) in doc.get_pages() {
        let Ok(annots) = doc.get_dictionary(pid).and_then(|p| p.get(b"Annots")).map(|a| deref(doc, a)) else { continue };
        let Ok(annots) = annots.as_array() else { continue };
        for a in annots {
            let Ok(d) = deref(doc, a).as_dict() else { continue };
            let kind = d.get(b"Subtype").and_then(Object::as_name).map(|n| String::from_utf8_lossy(n).into_owned()).unwrap_or_default();
            let title = d.get(b"T").map(|t| text(doc, t)).or_else(|_| d.get(b"Contents").map(|t| text(doc, t))).unwrap_or_default();
            let mut push = |stream: Option<ObjectId>, name: String, mime: String, sound| {
                let size = stream.and_then(|id| doc.get_object(id).ok()).and_then(|o| o.as_stream().ok()).map(|s| s.decompressed_content().map(|c| c.len()).unwrap_or(s.content.len())).unwrap_or(0);
                let name = if name.is_empty() { if title.is_empty() { format!("{kind}-p{page}") } else { title.clone() } } else { name };
                out.push(MediaItem { page, kind: kind.clone(), name, mime, size, stream, sound });
            };
            match kind.as_str() {
                "Screen" => {
                    // Rendition action → media clip → file.
                    let clip = d
                        .get(b"A")
                        .ok()
                        .and_then(|a| deref(doc, a).as_dict().ok())
                        .and_then(|a| a.get(b"R").ok())
                        .and_then(|r| deref(doc, r).as_dict().ok())
                        .and_then(|r| r.get(b"C").ok())
                        .and_then(|c| deref(doc, c).as_dict().ok());
                    if let Some(clip) = clip {
                        let (stream, name) = clip.get(b"D").map(|f| file_spec(doc, f)).unwrap_or((None, String::new()));
                        let mime = clip.get(b"CT").map(|t| text(doc, t)).unwrap_or_else(|_| mime_of(&name).into());
                        push(stream, name, mime, None);
                    }
                }
                "RichMedia" => {
                    let assets = d
                        .get(b"RichMediaContent")
                        .ok()
                        .and_then(|c| deref(doc, c).as_dict().ok())
                        .and_then(|c| c.get(b"Assets").ok())
                        .and_then(|a| deref(doc, a).as_dict().ok())
                        .and_then(|a| a.get(b"Names").ok())
                        .and_then(|n| deref(doc, n).as_array().ok())
                        .cloned()
                        .unwrap_or_default();
                    for pair in assets.chunks(2) {
                        if let [n, f] = pair {
                            let (stream, file) = file_spec(doc, f);
                            let name = if file.is_empty() { text(doc, n) } else { file };
                            let mime = mime_of(&name).to_string();
                            push(stream, name, mime, None);
                        }
                    }
                }
                "3D" => {
                    if let Ok(dd) = d.get(b"3DD") {
                        let id = dd.as_reference().ok().filter(|id| doc.get_object(*id).is_ok_and(|o| o.as_stream().is_ok()));
                        let sub = id.and_then(|id| doc.get_object(id).ok()).and_then(|o| o.as_stream().ok()).and_then(|s| s.dict.get(b"Subtype").ok()).and_then(|n| n.as_name().ok()).unwrap_or(b"U3D");
                        let mime = if sub == b"PRC" { "model/prc" } else { "model/u3d" };
                        push(id, String::new(), mime.into(), None);
                    }
                }
                "Sound" => {
                    if let Ok(Object::Reference(id)) = d.get(b"Sound") {
                        if let Ok(s) = doc.get_object(*id).and_then(Object::as_stream) {
                            let n = |k: &[u8], v: i64| s.dict.get(k).ok().and_then(|o| o.as_float().ok().map(|f| f as i64).or_else(|| o.as_i64().ok())).unwrap_or(v);
                            let signed = s.dict.get(b"E").ok().and_then(|e| e.as_name().ok()) != Some(b"Raw".as_slice());
                            push(Some(*id), String::new(), "audio/wav".into(), Some((n(b"R", 11025) as u32, n(b"C", 1) as u16, n(b"B", 8) as u16, signed)));
                        }
                    }
                }
                "Movie" => {
                    if let Some(f) = d.get(b"Movie").ok().and_then(|m| deref(doc, m).as_dict().ok()).and_then(|m| m.get(b"F").ok()) {
                        let (stream, name) = file_spec(doc, f);
                        let mime = mime_of(&name).to_string();
                        push(stream, name, mime, None);
                    }
                }
                _ => {}
            }
        }
    }
    out
}

/// The media's bytes (sound annotations are returned as a WAV file).
pub fn media_data(doc: &Document, item: &MediaItem) -> Result<Vec<u8>> {
    let id = item.stream.ok_or_else(|| GlyphbindError::InvalidArgument(format!("{} is an external file, not embedded in the PDF", item.name)))?;
    let s = doc.get_object(id)?.as_stream()?;
    let data = s.decompressed_content().unwrap_or_else(|_| s.content.clone());
    Ok(match item.sound {
        Some((rate, channels, bits, signed)) => wav(&data, rate, channels, bits, signed),
        None => data,
    })
}

/// Wraps raw PDF sound samples (big-endian) as a little-endian PCM WAV file.
fn wav(data: &[u8], rate: u32, channels: u16, bits: u16, signed: bool) -> Vec<u8> {
    let bits = if bits > 8 { 16 } else { 8 };
    let samples: Vec<u8> = if bits == 16 {
        data.as_chunks::<2>().0.iter().flat_map(|c| [c[1], c[0]]).collect()
    } else if signed {
        data.iter().map(|b| b.wrapping_add(128)).collect() // WAV 8-bit is unsigned
    } else {
        data.to_vec()
    };
    let block = channels.max(1) * bits / 8;
    let mut out = Vec::with_capacity(44 + samples.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + samples.len() as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.max(1).to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * block as u32).to_le_bytes());
    out.extend_from_slice(&block.to_le_bytes());
    out.extend_from_slice(&bits.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(samples.len() as u32).to_le_bytes());
    out.extend_from_slice(&samples);
    out
}

/// Embeds a video or sound file in a clickable area (page-fraction corners) as a
/// Screen annotation with a rendition action (ISO 32000 multimedia).
pub fn add_media(doc: &mut Document, page: u32, from: (f64, f64), to: (f64, f64), file_name: &str, data: Vec<u8>) -> Result<()> {
    let mime = mime_of(file_name);
    if !(mime.starts_with("video/") || mime.starts_with("audio/")) {
        return Err(GlyphbindError::InvalidArgument("Choose a video or sound file (MP4, MOV, AVI, WMV, WebM, MP3, M4A or WAV)".into()));
    }
    let pid = *doc.get_pages().get(&page).ok_or(GlyphbindError::InvalidPage { page, total: doc.get_pages().len() as u32 })?;
    let (ax, ay) = crate::stamp::frac_to_user(doc, pid, from.0, from.1);
    let (bx, by) = crate::stamp::frac_to_user(doc, pid, to.0, to.1);
    let rect = [ax.min(bx), ay.min(by), ax.max(bx), ay.max(by)];
    let (w, h) = (rect[2] - rect[0], rect[3] - rect[1]);
    if w < 8.0 || h < 8.0 {
        return Err(GlyphbindError::InvalidArgument("Drag out the area where the media plays".into()));
    }
    let size = data.len() as i64;
    let file = doc.add_object(Stream::new(Dictionary::from_iter(vec![("Type", Object::Name(b"EmbeddedFile".to_vec())), ("Subtype", Object::Name(mime.as_bytes().to_vec())), ("Params", Object::Dictionary(Dictionary::from_iter(vec![("Size", Object::Integer(size))])))]), data));
    // Poster: a dark panel with a play triangle.
    let s = w.min(h) * 0.3;
    let (cx, cy) = (w / 2.0, h / 2.0);
    let ap = format!("0.15 0.15 0.18 rg 0 0 {w:.2} {h:.2} re f 1 1 1 rg {:.2} {:.2} m {:.2} {:.2} l {:.2} {:.2} l f", cx - s * 0.4, cy - s / 2.0, cx - s * 0.4, cy + s / 2.0, cx + s * 0.5, cy);
    let poster = doc.add_object(Stream::new(
        Dictionary::from_iter(vec![("Type", Object::Name(b"XObject".to_vec())), ("Subtype", Object::Name(b"Form".to_vec())), ("BBox", Object::Array(vec![0.into(), 0.into(), Object::Real(w as f32), Object::Real(h as f32)]))]),
        ap.into_bytes(),
    ));
    let annot = doc.new_object_id();
    let filespec = Dictionary::from_iter(vec![
        ("Type", Object::Name(b"Filespec".to_vec())),
        ("F", Object::string_literal(file_name)),
        ("UF", encode_text_string(file_name)),
        ("EF", Object::Dictionary(Dictionary::from_iter(vec![("F", Object::Reference(file)), ("UF", Object::Reference(file))]))),
    ]);
    let clip = Dictionary::from_iter(vec![
        ("Type", Object::Name(b"MediaClip".to_vec())),
        ("S", Object::Name(b"MCD".to_vec())),
        ("N", encode_text_string(file_name)),
        ("CT", Object::string_literal(mime)),
        ("D", Object::Dictionary(filespec)),
        // Viewers may write the clip to a temporary file to play it.
        ("P", Object::Dictionary(Dictionary::from_iter(vec![("TF", Object::string_literal("TEMPACCESS"))]))),
    ]);
    let rendition = Dictionary::from_iter(vec![("Type", Object::Name(b"Rendition".to_vec())), ("S", Object::Name(b"MR".to_vec())), ("N", encode_text_string(file_name)), ("C", Object::Dictionary(clip))]);
    let action = Dictionary::from_iter(vec![("Type", Object::Name(b"Action".to_vec())), ("S", Object::Name(b"Rendition".to_vec())), ("OP", Object::Integer(0)), ("AN", Object::Reference(annot)), ("R", Object::Dictionary(rendition))]);
    doc.objects.insert(
        annot,
        Object::Dictionary(Dictionary::from_iter(vec![
            ("Type", Object::Name(b"Annot".to_vec())),
            ("Subtype", Object::Name(b"Screen".to_vec())),
            ("Rect", Object::Array(rect.iter().map(|v| Object::Real(*v as f32)).collect())),
            ("P", Object::Reference(pid)),
            ("F", Object::Integer(4)),
            ("T", encode_text_string(file_name)),
            ("Contents", encode_text_string(&format!("Media: {file_name}"))),
            ("AP", Object::Dictionary(Dictionary::from_iter(vec![("N", Object::Reference(poster))]))),
            ("A", Object::Dictionary(action)),
        ])),
    );
    let page = doc.get_dictionary_mut(pid)?;
    let mut list = match page.get(b"Annots") {
        Ok(Object::Array(a)) => a.clone(),
        _ => Vec::new(),
    };
    if let Ok(Object::Reference(r)) = page.get(b"Annots") {
        let r = *r;
        list = doc.get_object(r).ok().and_then(|o| o.as_array().ok()).cloned().unwrap_or_default();
    }
    list.push(Object::Reference(annot));
    doc.get_dictionary_mut(pid)?.set("Annots", Object::Array(list));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_round_trip_and_sound_as_wav() {
        let mut doc = crate::pages::blank_document(400.0, 300.0);
        let video = b"\x00\x00\x00\x18ftypmp42 fake movie bytes".to_vec();
        assert!(add_media(&mut doc, 1, (0.1, 0.1), (0.6, 0.6), "clip.txt", vec![1]).is_err());
        add_media(&mut doc, 1, (0.1, 0.1), (0.6, 0.6), "olivine shock.mp4", video.clone()).unwrap();
        // An old-style sound annotation: 4 big-endian 16-bit samples.
        let snd = doc.add_object(Stream::new(Dictionary::from_iter(vec![("Type", Object::Name(b"Sound".to_vec())), ("R", Object::Integer(8000)), ("C", Object::Integer(1)), ("B", Object::Integer(16)), ("E", Object::Name(b"Signed".to_vec()))]), vec![0, 1, 0, 2, 0, 3, 0, 4]));
        let pid = doc.get_pages()[&1];
        let sa = doc.add_object(Dictionary::from_iter(vec![("Type", Object::Name(b"Annot".to_vec())), ("Subtype", Object::Name(b"Sound".to_vec())), ("Rect", Object::Array(vec![0.into(), 0.into(), 20.into(), 20.into()])), ("Sound", Object::Reference(snd))]));
        if let Ok(Object::Array(a)) = doc.get_dictionary_mut(pid).unwrap().get_mut(b"Annots") {
            a.push(Object::Reference(sa));
        }
        // A 3D model (U3D stream).
        let model = doc.add_object(Stream::new(Dictionary::from_iter(vec![("Type", Object::Name(b"3D".to_vec())), ("Subtype", Object::Name(b"U3D".to_vec()))]), b"U3D model".to_vec()));
        let a3d = doc.add_object(Dictionary::from_iter(vec![("Type", Object::Name(b"Annot".to_vec())), ("Subtype", Object::Name(b"3D".to_vec())), ("Rect", Object::Array(vec![0.into(), 0.into(), 20.into(), 20.into()])), ("3DD", Object::Reference(model))]));
        if let Ok(Object::Array(a)) = doc.get_dictionary_mut(pid).unwrap().get_mut(b"Annots") {
            a.push(Object::Reference(a3d));
        }
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        if let Ok(dir) = std::env::var("GB_MEDIA_OUT") {
            std::fs::write(std::path::Path::new(&dir).join("media_test.pdf"), &bytes).unwrap();
        }
        let back = Document::load_mem(&bytes).unwrap();
        let items = list_media(&back);
        assert_eq!(items.len(), 3, "{items:?}");
        let m = items.iter().find(|i| i.kind == "3D").unwrap();
        assert_eq!((m.file_name().as_str(), media_data(&back, m).unwrap()), ("3D-p1.u3d", b"U3D model".to_vec()));
        let v = items.iter().find(|i| i.kind == "Screen").unwrap();
        assert_eq!((v.mime.as_str(), v.file_name().as_str(), v.size), ("video/mp4", "olivine shock.mp4", video.len()));
        assert_eq!(media_data(&back, v).unwrap(), video);
        let s = items.iter().find(|i| i.kind == "Sound").unwrap();
        let w = media_data(&back, s).unwrap();
        assert!(w.starts_with(b"RIFF") && &w[8..12] == b"WAVE" && w.len() == 44 + 8);
        assert_eq!(&w[44..46], &[1, 0], "samples become little-endian");
        // The poster appearance renders.
        let img = crate::render::RenderSnapshot::from_document(&back).unwrap().render_page(1, 1.0).unwrap();
        assert!(img.rgba.chunks(4).filter(|p| p[0] < 60 && p[1] < 60).count() > 1000);
    }
}
