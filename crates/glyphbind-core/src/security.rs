use lopdf::{Document, Object};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SanitizeReport {
    pub removed_javascript_entries: usize,
    pub removed_action_triggers: usize,
    pub cleared_metadata: bool,
    pub pruned_objects: usize,
}

/// Strips risky interactive elements (JavaScript, OpenAction, AA triggers) and metadata,
/// then prunes orphaned objects and compresses streams.
pub fn sanitize_document(doc: &mut Document, strip_metadata: bool) -> SanitizeReport {
    let mut report = SanitizeReport::default();

    for obj in doc.objects.values_mut() {
        if let Object::Dictionary(dict) = obj {
            if dict.remove(b"JS").is_some() {
                report.removed_javascript_entries += 1;
            }
            if dict.remove(b"JavaScript").is_some() {
                report.removed_javascript_entries += 1;
            }
            if dict.remove(b"OpenAction").is_some() {
                report.removed_action_triggers += 1;
            }
            if dict.remove(b"AA").is_some() {
                report.removed_action_triggers += 1;
            }
            if strip_metadata {
                dict.remove(b"Metadata");
            }
        }
    }

    if strip_metadata && doc.trailer.remove(b"Info").is_some() {
        report.cleared_metadata = true;
    }

    report.pruned_objects = doc.prune_objects().len();
    doc.compress();
    report
}

/// What a password-protected file still allows without the owner password.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Permissions {
    pub print: bool,
    pub copy: bool,
    pub modify: bool,
    pub annotate: bool,
    pub fill_forms: bool,
    pub assemble: bool,
}

impl Default for Permissions {
    fn default() -> Self {
        Self { print: true, copy: true, modify: false, annotate: true, fill_forms: true, assemble: false }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Protection {
    /// Needed to open the file; empty = anyone can open it.
    pub user_password: String,
    /// Needed to change permissions; empty = same as the user password.
    pub owner_password: String,
    pub permissions: Permissions,
    /// Certificates (DER) to encrypt for instead of passwords (Acrobat's certificate
    /// security): only their holders can open the file, with their digital IDs.
    pub recipients: Vec<Vec<u8>>,
}

impl Permissions {
    fn flags(&self) -> lopdf::encryption::Permissions {
        use lopdf::encryption::Permissions as P;
        let mut p = P::empty();
        for (on, flag) in [
            (self.print, P::PRINTABLE | P::PRINTABLE_IN_HIGH_QUALITY),
            (self.modify, P::MODIFIABLE),
            (self.copy, P::COPYABLE | P::COPYABLE_FOR_ACCESSIBILITY),
            (self.annotate, P::ANNOTABLE),
            (self.fill_forms, P::FILLABLE),
            (self.assemble, P::ASSEMBLABLE),
        ] {
            if on {
                p |= flag;
            }
        }
        p
    }
}

/// Encrypts the document in place with AES-256 (PDF 2.0 security handler, V5 R6),
/// the same scheme Acrobat uses by default.
pub fn encrypt_document(doc: &mut Document, protection: &Protection) -> crate::error::Result<()> {
    use lopdf::encryption::crypt_filters::{Aes256CryptFilter, CryptFilter};
    use lopdf::encryption::{EncryptionState, EncryptionVersion};
    use std::collections::BTreeMap;
    use std::sync::Arc;

    if !protection.recipients.is_empty() {
        return crate::certsec::encrypt_for_certificates(doc, &protection.recipients, protection.permissions.flags());
    }
    let user = protection.user_password.as_str();
    let owner = if protection.owner_password.is_empty() { user } else { protection.owner_password.as_str() };
    let mut key = [0u8; 32];
    getrandom::fill(&mut key).map_err(|e| crate::error::GlyphbindError::InvalidArgument(format!("No secure random source: {e}")))?;
    if !doc.trailer.has(b"ID") {
        let mut id = [0u8; 16];
        getrandom::fill(&mut id).map_err(|e| crate::error::GlyphbindError::InvalidArgument(e.to_string()))?;
        let s = Object::String(id.to_vec(), lopdf::StringFormat::Hexadecimal);
        doc.trailer.set("ID", Object::Array(vec![s.clone(), s]));
    }
    let filter: Arc<dyn CryptFilter> = Arc::new(Aes256CryptFilter);
    let state = EncryptionState::try_from(EncryptionVersion::V5 {
        encrypt_metadata: true,
        crypt_filters: BTreeMap::from([(b"StdCF".to_vec(), filter)]),
        file_encryption_key: &key,
        stream_filter: b"StdCF".to_vec(),
        string_filter: b"StdCF".to_vec(),
        owner_password: owner,
        user_password: user,
        permissions: protection.permissions.flags(),
    })
    .map_err(|e| crate::error::GlyphbindError::InvalidArgument(format!("Encryption failed: {e:?}")))?;
    doc.encrypt(&state)?;
    Ok(())
}

#[derive(Debug, Clone, Default)]
pub struct OptimizeReport {
    pub bytes_before: usize,
    pub bytes_after: usize,
    pub removed_objects: usize,
}

fn saved_size(doc: &mut Document, compact: bool) -> usize {
    crate::save_bytes(doc, compact).map(|b| b.len()).unwrap_or(0)
}

/// Keeps equal fonts and pictures once, drops unreferenced and empty objects and Flate-compresses uncompressed streams.
/// Sizes compare the plain layout before with the compact (object-stream) layout
/// that saving then uses.
pub fn optimize_document(doc: &mut Document) -> OptimizeReport {
    let bytes_before = saved_size(doc, false);
    let mut removed_objects = crate::pages::share_equal_parts(doc) + doc.prune_objects().len();
    removed_objects += doc.delete_zero_length_streams().len();
    doc.compress();
    doc.renumber_objects();
    OptimizeReport { bytes_before, bytes_after: saved_size(doc, true), removed_objects }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lopdf::{dictionary, Stream};

    fn text_doc() -> Document {
        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
        let content = doc.add_object(Stream::new(dictionary! {}, b"BT /F1 12 Tf 72 700 Td (Ringwoodite) Tj ET".to_vec()));
        let page = doc.add_object(dictionary! {
            "Type" => "Page", "Parent" => pages_id, "Contents" => content,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => font } },
        });
        doc.objects.insert(pages_id, Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => vec![page.into()], "Count" => 1 }));
        let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
        doc.trailer.set("Root", catalog);
        doc
    }

    #[test]
    fn encrypted_file_opens_only_with_the_password() {
        let mut doc = text_doc();
        let prot = Protection { user_password: "kamacite".into(), owner_password: "taenite".into(), ..Default::default() };
        encrypt_document(&mut doc, &prot).unwrap();
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        assert!(!bytes.windows(11).any(|w| w == b"Ringwoodite"), "content left in clear");

        assert!(bytes.windows(5).any(|w| w == b"AESV3"), "not AES-256");
        assert!(Document::load_mem_with_options(&bytes, lopdf::LoadOptions::with_password("wrong")).map_or(true, |d| d.is_encrypted()));
        let ok = Document::load_mem_with_options(&bytes, lopdf::LoadOptions::with_password("kamacite")).unwrap();
        assert!(!ok.is_encrypted());
        assert!(ok.extract_text(&[1]).unwrap().contains("Ringwoodite"));
        // The permissions password opens it too.
        assert!(Document::load_mem_with_options(&bytes, lopdf::LoadOptions::with_password("taenite")).is_ok_and(|d| !d.is_encrypted()));
    }

    #[test]
    fn owner_only_protection_still_renders() {
        let mut doc = text_doc();
        encrypt_document(&mut doc, &Protection { owner_password: "taenite".into(), ..Default::default() }).unwrap();
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        let snap = crate::render::RenderSnapshot::from_bytes(bytes).unwrap();
        let img = snap.render_page(1, 1.0).unwrap();
        assert!(img.rgba.chunks(4).any(|px| px[0] < 128), "text did not render");
    }

    #[test]
    fn permissions_map_to_flags() {
        use lopdf::encryption::Permissions as P;
        let none = Permissions { print: false, copy: false, modify: false, annotate: false, fill_forms: false, assemble: false };
        assert!(none.flags().is_empty());
        let p = Permissions::default().flags();
        assert!(p.contains(P::PRINTABLE) && p.contains(P::COPYABLE) && !p.contains(P::MODIFIABLE));
    }
}
