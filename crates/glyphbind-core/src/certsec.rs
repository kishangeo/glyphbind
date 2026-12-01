//! Certificate (public-key) encryption, Acrobat's "Encrypt with Certificate"
//! (`Adobe.PubSec`, `adbe.pkcs7.s5`, AES-256): only the people whose certificates the
//! file is encrypted for can open it, each with their own digital ID; no password is
//! shared. The file key comes from a random 20-byte seed, sealed for every recipient in
//! a CMS envelope (RSA key transport, AES-256-CBC).
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::collections::BTreeMap;
use std::sync::Arc;

use cms::builder::{ContentEncryptionAlgorithm, EnvelopedDataBuilder, KeyEncryptionInfo, KeyTransRecipientInfoBuilder};
use cms::cert::IssuerAndSerialNumber;
use cms::content_info::ContentInfo;
use cms::enveloped_data::{EnvelopedData, RecipientIdentifier, RecipientInfo};
use der::{Decode, Encode};
use lopdf::encryption::crypt_filters::{Aes256CryptFilter, CryptFilter};
use lopdf::{Dictionary, Document, Object, StringFormat};
use rand_core::OsRng;
use rsa::pkcs8::DecodePublicKey;
use rsa::RsaPublicKey;
use sha2::{Digest, Sha256};
use x509_cert::Certificate;

use crate::error::{GlyphbindError, Result};
use crate::sign::DigitalId;

const FILTER: &[u8] = b"DefaultCryptFilter";

fn bad(msg: impl Into<String>) -> GlyphbindError {
    GlyphbindError::InvalidArgument(msg.into())
}

/// The /P value (with the bits that must be set) for `perms`.
fn p_value(perms: lopdf::Permissions) -> u32 {
    0xFFFF_F0C0 | (perms.bits() as u32 & 0x0F3C)
}

/// The file key: SHA-256 of the seed, every recipient blob in order, and FFFFFFFF when
/// metadata is left unencrypted (ISO 32000-2, 7.6.5.3).
fn file_key(seed: &[u8], recipients: &[Vec<u8>], encrypt_metadata: bool) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(seed);
    for r in recipients {
        h.update(r);
    }
    if !encrypt_metadata {
        h.update([0xFF; 4]);
    }
    h.finalize().into()
}

fn standard_state(key: &[u8; 32], filter: &[u8], encrypt_metadata: bool, perms: lopdf::Permissions, owner: &str) -> Result<lopdf::EncryptionState> {
    let f: Arc<dyn CryptFilter> = Arc::new(Aes256CryptFilter);
    lopdf::EncryptionState::try_from(lopdf::EncryptionVersion::V5 {
        encrypt_metadata,
        crypt_filters: BTreeMap::from([(filter.to_vec(), f)]),
        file_encryption_key: key,
        stream_filter: filter.to_vec(),
        string_filter: filter.to_vec(),
        owner_password: owner,
        user_password: "",
        permissions: perms,
    })
    .map_err(|e| bad(format!("Encryption failed: {e:?}")))
}

/// Short name of a certificate's subject, for messages.
pub fn certificate_name(der: &[u8]) -> String {
    crate::sign::certificate_subject(der).unwrap_or_else(|| "unknown certificate".into())
}

/// Encrypts `doc` in place so that only the holders of `recipients` (DER certificates
/// with RSA keys) can open it; `perms` is what they may do once it is open.
pub fn encrypt_for_certificates(doc: &mut Document, recipients: &[Vec<u8>], perms: lopdf::Permissions) -> Result<()> {
    if recipients.is_empty() {
        return Err(bad("Add at least one certificate"));
    }
    let mut seed = [0u8; 20];
    getrandom::fill(&mut seed).map_err(|e| bad(format!("No secure random source: {e}")))?;
    let mut content = seed.to_vec();
    content.extend(p_value(perms).to_be_bytes());

    // One envelope holding a key-transport entry for every recipient.
    let mut keys = Vec::new();
    for der in recipients {
        let cert = Certificate::from_der(der).map_err(|e| bad(format!("Not a certificate: {e}")))?;
        let spki = cert.tbs_certificate.subject_public_key_info.to_der().map_err(|e| bad(e.to_string()))?;
        let key = RsaPublicKey::from_public_key_der(&spki).map_err(|_| bad(format!("{}: only RSA certificates can be used for encryption", certificate_name(der))))?;
        let rid = RecipientIdentifier::IssuerAndSerialNumber(IssuerAndSerialNumber { issuer: cert.tbs_certificate.issuer.clone(), serial_number: cert.tbs_certificate.serial_number.clone() });
        keys.push((rid, key));
    }
    let mut rngs = vec![OsRng; keys.len()];
    let mut builder = EnvelopedDataBuilder::new(None, &content, ContentEncryptionAlgorithm::Aes256Cbc, None).map_err(|e| bad(e.to_string()))?;
    for ((rid, key), rng) in keys.into_iter().zip(rngs.iter_mut()) {
        let ktri = KeyTransRecipientInfoBuilder::new(rid, KeyEncryptionInfo::Rsa(key), rng).map_err(|e| bad(e.to_string()))?;
        builder.add_recipient_info(ktri).map_err(|e| bad(e.to_string()))?;
    }
    let env = builder.build_with_rng(&mut OsRng).map_err(|e| bad(format!("Could not build the envelope: {e}")))?;
    let info = ContentInfo { content_type: const_oid::db::rfc5911::ID_ENVELOPED_DATA, content: der::Any::encode_from(&env).map_err(|e| bad(e.to_string()))? };
    let blob = info.to_der().map_err(|e| bad(e.to_string()))?;

    let key = file_key(&seed, std::slice::from_ref(&blob), true);
    let mut owner = [0u8; 16];
    getrandom::fill(&mut owner).map_err(|e| bad(e.to_string()))?;
    let owner: String = owner.iter().map(|b| format!("{b:02x}")).collect();
    let state = standard_state(&key, FILTER, true, perms, &owner)?;
    if !doc.trailer.has(b"ID") {
        let mut id = [0u8; 16];
        getrandom::fill(&mut id).map_err(|e| bad(e.to_string()))?;
        let s = Object::String(id.to_vec(), StringFormat::Hexadecimal);
        doc.trailer.set("ID", Object::Array(vec![s.clone(), s]));
    }
    doc.encrypt(&state)?;
    // The objects are encrypted with the file key exactly as the standard AES-256 handler
    // would; only the dictionary that tells a reader how to get the key differs.
    let enc_id = doc.trailer.get(b"Encrypt").and_then(Object::as_reference)?;
    let cf = Dictionary::from_iter(vec![
        ("Type", Object::Name(b"CryptFilter".to_vec())),
        ("CFM", Object::Name(b"AESV3".to_vec())),
        ("Length", Object::Integer(256)),
        ("EncryptMetadata", Object::Boolean(true)),
        ("Recipients", Object::Array(vec![Object::String(blob, StringFormat::Hexadecimal)])),
    ]);
    let dict = Dictionary::from_iter(vec![
        ("Filter", Object::Name(b"Adobe.PubSec".to_vec())),
        ("SubFilter", Object::Name(b"adbe.pkcs7.s5".to_vec())),
        ("V", Object::Integer(5)),
        ("Length", Object::Integer(256)),
        ("EncryptMetadata", Object::Boolean(true)),
        ("CF", Object::Dictionary(Dictionary::from_iter(vec![(FILTER, Object::Dictionary(cf))]))),
        ("StmF", Object::Name(FILTER.to_vec())),
        ("StrF", Object::Name(FILTER.to_vec())),
    ]);
    doc.objects.insert(enc_id, Object::Dictionary(dict));
    Ok(())
}

/// The encryption dictionary of a certificate-encrypted file (None for any other file).
fn pubsec_dict(raw: &Document) -> Option<(lopdf::ObjectId, Dictionary)> {
    let id = raw.trailer.get(b"Encrypt").and_then(Object::as_reference).ok()?;
    let d = raw.get_dictionary(id).ok()?;
    (d.get(b"Filter").and_then(Object::as_name).ok() == Some(b"Adobe.PubSec".as_slice())).then(|| (id, d.clone()))
}

/// Whether the file is encrypted for certificates (opened with a digital ID, not a password).
pub fn is_certificate_encrypted(file: &[u8]) -> bool {
    Document::load_mem(file).ok().is_some_and(|d| pubsec_dict(&d).is_some())
}

/// The 24 bytes (seed + permissions) sealed for `id` in one recipient blob, if any.
fn open_envelope(blob: &[u8], id: &DigitalId) -> Option<Vec<u8>> {
    use aes::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
    let info = ContentInfo::from_der(blob).ok()?;
    let env: EnvelopedData = info.content.decode_as().ok()?;
    let tbs = &id.certificate.tbs_certificate;
    let cek = env.recip_infos.0.iter().find_map(|ri| match ri {
        RecipientInfo::Ktri(k) => match &k.rid {
            RecipientIdentifier::IssuerAndSerialNumber(ias) if ias.issuer == tbs.issuer && ias.serial_number == tbs.serial_number => id.decrypt_key(k.enc_key.as_bytes()),
            _ => None,
        },
        _ => None,
    })?;
    let eci = &env.encrypted_content;
    let iv: der::asn1::OctetString = eci.content_enc_alg.parameters.as_ref()?.decode_as().ok()?;
    let mut data = eci.encrypted_content.as_ref()?.as_bytes().to_vec();
    let oid = eci.content_enc_alg.oid;
    use const_oid::db::rfc5911::{ID_AES_128_CBC, ID_AES_192_CBC, ID_AES_256_CBC};
    let out = if oid == ID_AES_256_CBC {
        cbc::Decryptor::<aes::Aes256>::new_from_slices(&cek, iv.as_bytes()).ok()?.decrypt_padded_mut::<Pkcs7>(&mut data).ok()?.to_vec()
    } else if oid == ID_AES_192_CBC {
        cbc::Decryptor::<aes::Aes192>::new_from_slices(&cek, iv.as_bytes()).ok()?.decrypt_padded_mut::<Pkcs7>(&mut data).ok()?.to_vec()
    } else if oid == ID_AES_128_CBC {
        cbc::Decryptor::<aes::Aes128>::new_from_slices(&cek, iv.as_bytes()).ok()?.decrypt_padded_mut::<Pkcs7>(&mut data).ok()?.to_vec()
    } else {
        // ponytail: RC2 / 3DES envelopes (very old Acrobat versions) are not read.
        return None;
    };
    (out.len() >= 24).then_some(out)
}

/// A PDF object written as PDF syntax (enough for an encryption dictionary and trailer).
fn pdf_syntax(o: &Object) -> String {
    match o {
        Object::Null => "null".into(),
        Object::Boolean(b) => b.to_string(),
        Object::Integer(i) => i.to_string(),
        Object::Real(r) => format!("{r}"),
        Object::Name(n) => format!("/{}", n.iter().map(|&b| if b.is_ascii_alphanumeric() || b"-_.".contains(&b) { (b as char).to_string() } else { format!("#{b:02X}") }).collect::<String>()),
        Object::String(s, _) => format!("<{}>", s.iter().map(|b| format!("{b:02X}")).collect::<String>()),
        Object::Array(a) => format!("[{}]", a.iter().map(pdf_syntax).collect::<Vec<_>>().join(" ")),
        Object::Dictionary(d) => format!("<<{}>>", d.iter().map(|(k, v)| format!("{} {}", pdf_syntax(&Object::Name(k.clone())), pdf_syntax(v))).collect::<Vec<_>>().join(" ")),
        Object::Reference((n, g)) => format!("{n} {g} R"),
        Object::Stream(_) => "null".into(),
    }
}

/// Opens a certificate-encrypted file with a digital ID. Returns the decrypted document
/// and the permissions it was encrypted with.
pub fn open_with_id(file: &[u8], id: &DigitalId) -> Result<(Document, lopdf::Permissions)> {
    let raw = Document::load_mem(file)?;
    let (enc_id, dict) = pubsec_dict(&raw).ok_or_else(|| bad("This file is not encrypted with certificates"))?;
    let stmf = dict.get(b"StmF").and_then(Object::as_name).map(<[u8]>::to_vec).unwrap_or_else(|_| FILTER.to_vec());
    let cf = dict.get(b"CF").and_then(Object::as_dict).ok().and_then(|c| c.get(&stmf).and_then(Object::as_dict).ok());
    let method = cf.and_then(|c| c.get(b"CFM").and_then(Object::as_name).ok()).unwrap_or(b"");
    if method != b"AESV3" {
        return Err(bad(format!(
            "This file uses older certificate encryption ({}); only AES-256 (Acrobat X and later) is supported",
            if method.is_empty() { "RC4".to_string() } else { String::from_utf8_lossy(method).into_owned() }
        )));
    }
    let recipients: Vec<Vec<u8>> = cf
        .and_then(|c| c.get(b"Recipients").ok())
        .or_else(|| dict.get(b"Recipients").ok())
        .map(|r| match r {
            Object::Array(a) => a.iter().filter_map(|s| s.as_str().ok().map(<[u8]>::to_vec)).collect(),
            Object::String(s, _) => vec![s.clone()],
            _ => vec![],
        })
        .unwrap_or_default();
    let sealed = recipients.iter().find_map(|r| open_envelope(r, id)).ok_or_else(|| bad(format!("This file is not encrypted for your digital ID ({})", id.name())))?;
    let encrypt_metadata = cf.and_then(|c| c.get(b"EncryptMetadata").and_then(Object::as_bool).ok()).or_else(|| dict.get(b"EncryptMetadata").and_then(Object::as_bool).ok()).unwrap_or(true);
    let key = file_key(&sealed[..20], &recipients, encrypt_metadata);
    let p = u32::from_be_bytes([sealed[20], sealed[21], sealed[22], sealed[23]]);
    let perms = lopdf::Permissions::from_bits_truncate(u64::from(p) & 0x0F3C);

    // The same key behind a standard-handler dictionary with an empty open password,
    // appended as an incremental update, lets the normal reader decrypt every object
    // (object streams included).
    let mut owner = [0u8; 16];
    getrandom::fill(&mut owner).map_err(|e| bad(e.to_string()))?;
    let owner: String = owner.iter().map(|b| format!("{b:02x}")).collect();
    let std_dict = standard_state(&key, &stmf, encrypt_metadata, perms, &owner)?.encode().map_err(|e| bad(format!("{e:?}")))?;
    let prev = file.windows(9).rposition(|w| w == b"startxref").and_then(|i| std::str::from_utf8(&file[i + 9..(i + 40).min(file.len())]).ok()?.split_whitespace().next()?.parse::<usize>().ok()).ok_or_else(|| bad("No cross-reference table"))?;
    let mut out = file.to_vec();
    out.extend_from_slice(b"\n");
    let obj_at = out.len();
    out.extend_from_slice(format!("{} {} obj\n{}\nendobj\n", enc_id.0, enc_id.1, pdf_syntax(&Object::Dictionary(std_dict))).as_bytes());
    let xref_at = out.len();
    let mut trailer = Dictionary::new();
    for k in [b"Root".as_slice(), b"Info", b"ID", b"Encrypt"] {
        if let Ok(v) = raw.trailer.get(k) {
            trailer.set(k, v.clone());
        }
    }
    trailer.set("Size", Object::Integer(raw.trailer.get(b"Size").and_then(Object::as_i64).unwrap_or(i64::from(raw.max_id) + 1).max(i64::from(enc_id.0) + 1)));
    trailer.set("Prev", Object::Integer(prev as i64));
    out.extend_from_slice(format!("xref\n{} 1\n{obj_at:010} {:05} n \ntrailer\n{}\nstartxref\n{xref_at}\n%%EOF\n", enc_id.0, enc_id.1, pdf_syntax(&Object::Dictionary(trailer))).as_bytes());
    let doc = Document::load_mem_with_options(&out, lopdf::LoadOptions::with_password("")).map_err(|e| bad(format!("Could not decrypt the file: {e}")))?;
    if doc.is_encrypted() {
        return Err(bad("Could not decrypt the file"));
    }
    Ok((doc, perms))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_recipients_can_open_and_the_content_survives() {
        let alice = DigitalId::create("Alice Example", "", "").unwrap();
        let bob = DigitalId::create("Bob Example", "", "").unwrap();
        let eve = DigitalId::create("Eve Example", "", "").unwrap();
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        let style = crate::stamp::TextStyle::default();
        crate::stamp::stamp_pages(&mut doc, &[], crate::stamp::Anchor::Center, &style, |_, _| "Secret ringwoodite data".into()).unwrap();
        let perms = lopdf::Permissions::PRINTABLE | lopdf::Permissions::COPYABLE;
        encrypt_for_certificates(&mut doc, &[alice.certificate_der(), bob.certificate_der()], perms).unwrap();
        for compact in [false, true] {
            let bytes = crate::save_bytes(&mut doc.clone(), compact).unwrap();
            assert!(is_certificate_encrypted(&bytes));
            assert!(!bytes.windows(6).any(|w| w == b"Secret"), "text must not be readable in the file");
            for id in [&alice, &bob] {
                let (opened, p) = open_with_id(&bytes, id).unwrap();
                assert!(crate::text::page_text(&opened, 1).contains("Secret ringwoodite data"));
                assert!(p.contains(lopdf::Permissions::PRINTABLE) && !p.contains(lopdf::Permissions::MODIFIABLE));
            }
            let err = open_with_id(&bytes, &eve).unwrap_err().to_string();
            assert!(err.contains("not encrypted for your digital ID"), "{err}");
        }
        let plain = crate::save_bytes(&mut crate::pages::blank_document(10.0, 10.0), false).unwrap();
        assert!(!is_certificate_encrypted(&plain));
    }
}
