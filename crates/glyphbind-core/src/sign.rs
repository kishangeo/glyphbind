//! Certificate-based digital signatures (PKCS#7 / CMS, `adbe.pkcs7.detached`):
//! digital IDs, signing, and validating signatures already in a file.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::str::FromStr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use cms::builder::{SignedDataBuilder, SignerInfoBuilder};
use cms::cert::{CertificateChoices, IssuerAndSerialNumber};
use cms::content_info::ContentInfo;
use cms::signed_data::{EncapsulatedContentInfo, SignedData, SignerIdentifier};
use der::{Decode, Encode, EncodePem};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat};
use pkcs8::{DecodePrivateKey, EncodePrivateKey, LineEnding};
use rand_core::OsRng;
use rsa::pkcs1v15::{SigningKey, VerifyingKey};
use rsa::pkcs8::DecodePublicKey;
use rsa::{RsaPrivateKey, RsaPublicKey};
use sha2::{Digest, Sha256, Sha384, Sha512};
use rsa::signature::Verifier;
use spki::{AlgorithmIdentifierOwned, SubjectPublicKeyInfoOwned};
use x509_cert::builder::{Builder, CertificateBuilder, Profile};
use x509_cert::name::Name;
use x509_cert::serial_number::SerialNumber;
use x509_cert::time::Validity;
use x509_cert::Certificate;

use crate::error::{GlyphbindError, Result};
use crate::inspect::{decode_text_string, deref, encode_text_string};

/// Bytes reserved for the signature (hex-encoded twice this size in the file).
const SIG_SPACE: usize = 16 * 1024;
const PLACEHOLDER: i64 = 9_999_999_999;

fn bad(msg: impl Into<String>) -> GlyphbindError {
    GlyphbindError::InvalidArgument(msg.into())
}

/// A signing identity: RSA private key and its certificate.
pub struct DigitalId {
    key: Key,
    pub certificate: Certificate,
    /// Intermediate certificates (from a .pfx), embedded with each signature.
    pub chain: Vec<Certificate>,
}

/// Where the private key is: in memory, or kept by Windows (store, smart card, token).
enum Key {
    Rsa(RsaPrivateKey),
    Store { der: Vec<u8>, silent: bool },
}

impl DigitalId {
    fn rsa(&self) -> Result<&RsaPrivateKey> {
        match &self.key {
            Key::Rsa(k) => Ok(k),
            Key::Store { .. } => Err(bad("This digital ID's key is kept by Windows: it can sign, but not be exported, issue IDs or open encrypted files")),
        }
    }

    /// A digital ID from the Windows certificate store (see [`crate::winstore::list_store_ids`]).
    /// With `silent`, Windows may not show a PIN prompt and refuses instead.
    pub fn from_windows_store(der: &[u8], silent: bool) -> Result<Self> {
        let certificate = Certificate::from_der(der).map_err(|e| bad(e.to_string()))?;
        Ok(Self { key: Key::Store { der: der.to_vec(), silent }, certificate, chain: vec![] })
    }

    /// The certificate's common name.
    pub fn name(&self) -> String {
        common_name(&self.certificate.tbs_certificate.subject)
    }

    /// Creates a self-signed ID (RSA-2048, valid 5 years).
    pub fn create(name: &str, email: &str, organization: &str) -> Result<Self> {
        let esc = |s: &str| s.trim().replace('\\', "\\\\").replace(',', "\\,").replace('+', "\\+").replace('=', "\\=");
        if name.trim().is_empty() {
            return Err(bad("Enter a name for the digital ID"));
        }
        let mut dn = format!("CN={}", esc(name));
        if !organization.trim().is_empty() {
            dn.push_str(&format!(",O={}", esc(organization)));
        }
        let subject = Name::from_str(&dn).map_err(|e| bad(format!("Invalid name: {e}")))?;
        let key = RsaPrivateKey::new(&mut OsRng, 2048).map_err(|e| bad(e.to_string()))?;
        let signer = SigningKey::<Sha256>::new(key.clone());
        let spki = SubjectPublicKeyInfoOwned::from_key(key.to_public_key()).map_err(|e| bad(e.to_string()))?;
        let mut serial = [0u8; 16];
        getrandom::fill(&mut serial).map_err(|e| bad(e.to_string()))?;
        serial[0] &= 0x7F; // positive
        let validity = Validity::from_now(Duration::from_secs(5 * 365 * 24 * 3600)).map_err(|e| bad(e.to_string()))?;
        let mut builder = CertificateBuilder::new(Profile::Root, SerialNumber::new(&serial).map_err(|e| bad(e.to_string()))?, validity, subject, spki, &signer)
            .map_err(|e| bad(e.to_string()))?;
        if !email.trim().is_empty() {
            use x509_cert::ext::pkix::name::GeneralName;
            let san = x509_cert::ext::pkix::SubjectAltName(vec![GeneralName::Rfc822Name(der::asn1::Ia5String::new(email.trim()).map_err(|e| bad(e.to_string()))?)]);
            builder.add_extension(&san).map_err(|e| bad(e.to_string()))?;
        }
        let certificate = builder.build::<rsa::pkcs1v15::Signature>().map_err(|e| bad(e.to_string()))?;
        Ok(Self { key: Key::Rsa(key), certificate, chain: vec![] })
    }

    /// Opens a PKCS#12 (.pfx / .p12) digital ID, as exported from Windows,
    /// Acrobat or a certificate authority. RSA keys only.
    pub fn from_pkcs12(data: &[u8], password: &str) -> Result<Self> {
        use p12_keystore::{KeyStore, KeyStoreEntry, Pkcs12ImportPolicy};
        let ks = KeyStore::from_pkcs12(data, password, Pkcs12ImportPolicy::Relaxed).map_err(|e| bad(format!("Could not open the digital ID (wrong password?): {e}")))?;
        let chain = ks
            .entries()
            .find_map(|(_, e)| match e {
                KeyStoreEntry::PrivateKeyChain(c) => Some(c.clone()),
                _ => None,
            })
            .ok_or_else(|| bad("This file holds no private key"))?;
        let key = RsaPrivateKey::from_pkcs8_der(chain.key().as_der()).map_err(|_| bad("Only RSA digital IDs are supported"))?;
        let mut certs = chain.certs().iter().map(|c| Certificate::from_der(c.as_der()).map_err(|e| bad(e.to_string())));
        let certificate = certs.next().ok_or_else(|| bad("This file holds no certificate"))??;
        let chain = certs.collect::<Result<Vec<_>>>()?;
        Ok(Self { key: Key::Rsa(key), certificate, chain })
    }

    /// Issues a new ID for `name`, certified by this one (acting as a small
    /// certificate authority, e.g. for a lab or department). Valid 2 years.
    pub fn issue(&self, name: &str, crl_url: Option<&str>) -> Result<DigitalId> {
        self.issue_with(name, crl_url, None)
    }

    /// [`DigitalId::issue`], optionally naming an OCSP responder in the certificate.
    fn issue_with(&self, name: &str, crl_url: Option<&str>, ocsp_url: Option<&str>) -> Result<DigitalId> {
        let esc = name.trim().replace('\\', "\\\\").replace(',', "\\,");
        let subject = Name::from_str(&format!("CN={esc}")).map_err(|e| bad(format!("Invalid name: {e}")))?;
        let key = RsaPrivateKey::new(&mut OsRng, 2048).map_err(|e| bad(e.to_string()))?;
        let spki = SubjectPublicKeyInfoOwned::from_key(key.to_public_key()).map_err(|e| bad(e.to_string()))?;
        let mut serial = [0u8; 16];
        getrandom::fill(&mut serial).map_err(|e| bad(e.to_string()))?;
        serial[0] &= 0x7F;
        let validity = Validity::from_now(Duration::from_secs(2 * 365 * 24 * 3600)).map_err(|e| bad(e.to_string()))?;
        let ca_signer = SigningKey::<Sha256>::new(self.rsa()?.clone());
        let profile = Profile::Leaf { issuer: self.certificate.tbs_certificate.subject.clone(), enable_key_agreement: false, enable_key_encipherment: false };
        let mut builder = CertificateBuilder::new(profile, SerialNumber::new(&serial).map_err(|e| bad(e.to_string()))?, validity, subject, spki, &ca_signer)
            .map_err(|e| bad(e.to_string()))?;
        if let Some(url) = crl_url.filter(|u| !u.trim().is_empty()) {
            use x509_cert::ext::pkix::crl::dp::DistributionPoint;
            use x509_cert::ext::pkix::name::{DistributionPointName, GeneralName};
            let uri = der::asn1::Ia5String::new(url.trim()).map_err(|e| bad(e.to_string()))?;
            let dp = DistributionPoint { distribution_point: Some(DistributionPointName::FullName(vec![GeneralName::UniformResourceIdentifier(uri)])), reasons: None, crl_issuer: None };
            builder.add_extension(&x509_cert::ext::pkix::CrlDistributionPoints(vec![dp])).map_err(|e| bad(e.to_string()))?;
        }
        if let Some(url) = ocsp_url {
            use x509_cert::ext::pkix::{name::GeneralName, AccessDescription, AuthorityInfoAccessSyntax};
            let uri = der::asn1::Ia5String::new(url.trim()).map_err(|e| bad(e.to_string()))?;
            let ad = AccessDescription { access_method: OCSP_ACCESS, access_location: GeneralName::UniformResourceIdentifier(uri) };
            builder.add_extension(&AuthorityInfoAccessSyntax(vec![ad])).map_err(|e| bad(e.to_string()))?;
        }
        let certificate = builder.build::<rsa::pkcs1v15::Signature>().map_err(|e| bad(e.to_string()))?;
        let mut chain = vec![self.certificate.clone()];
        chain.extend(self.chain.iter().cloned());
        Ok(DigitalId { key: Key::Rsa(key), certificate, chain })
    }

    /// The ID as a password-protected PKCS#12 (.pfx) file.
    pub fn to_pkcs12(&self, password: &str) -> Result<Vec<u8>> {
        use p12_keystore::{KeyStore, KeyStoreEntry, LocalKeyId, PrivateKeyChain};
        let e = |e: &dyn std::fmt::Display| bad(format!("Could not write the .pfx: {e}"));
        let key_der = self.rsa()?.to_pkcs8_der().map_err(|x| e(&x))?;
        let key = p12_keystore::PrivateKey::from_der(key_der.as_bytes()).map_err(|x| e(&x))?;
        let mut certs = vec![p12_keystore::Certificate::from_der(&self.certificate.to_der().map_err(|x| e(&x))?).map_err(|x| e(&x))?];
        for c in &self.chain {
            certs.push(p12_keystore::Certificate::from_der(&c.to_der().map_err(|x| e(&x))?).map_err(|x| e(&x))?);
        }
        let local_id = LocalKeyId(Sha256::digest(self.certificate.to_der().unwrap_or_default())[..20].to_vec());
        let mut ks = KeyStore::new();
        ks.add_entry("glyphbind", KeyStoreEntry::PrivateKeyChain(PrivateKeyChain::new(local_id, key, certs)));
        ks.writer(password).write().map_err(|x| e(&x))
    }

    /// The ID as PEM text: the private key encrypted with `password`, then the certificate.
    pub fn to_pem(&self, password: &str) -> Result<String> {
        if password.len() < 6 {
            return Err(bad("Use a password of at least 6 characters for the digital ID"));
        }
        let key = self.rsa()?.to_pkcs8_encrypted_pem(&mut OsRng, password, LineEnding::LF).map_err(|e| bad(e.to_string()))?;
        let cert = self.certificate.to_pem(LineEnding::LF).map_err(|e| bad(e.to_string()))?;
        Ok(format!("{}{}", key.as_str(), cert))
    }

    pub fn from_pem(pem: &str, password: &str) -> Result<Self> {
        let block = |label: &str| {
            let begin = format!("-----BEGIN {label}-----");
            let end = format!("-----END {label}-----");
            let a = pem.find(&begin)?;
            let b = pem[a..].find(&end)? + a + end.len();
            Some(pem[a..b].to_string())
        };
        let key_pem = block("ENCRYPTED PRIVATE KEY").ok_or_else(|| bad("No private key in this file"))?;
        let cert_pem = block("CERTIFICATE").ok_or_else(|| bad("No certificate in this file"))?;
        let key = RsaPrivateKey::from_pkcs8_encrypted_pem(&key_pem, password).map_err(|_| bad("Wrong password for this digital ID"))?;
        use der::DecodePem;
        let certificate = Certificate::from_pem(cert_pem.as_bytes()).map_err(|e| bad(e.to_string()))?;
        Ok(Self { key: Key::Rsa(key), certificate, chain: vec![] })
    }
}

fn common_name(name: &Name) -> String {
    let s = name.to_string();
    s.split(',').find_map(|p| p.trim().strip_prefix("CN=").map(str::to_string)).unwrap_or(s)
}

/// UTC now as a PDF date string and a human one.
/// The current time as people read it (UTC), e.g. for reports.
pub fn now_text() -> String {
    now().1
}

pub(crate) fn now() -> (String, String) {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil-from-days (H. Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    let (h, mi, s) = (rem / 3600, rem % 3600 / 60, rem % 60);
    (format!("D:{y:04}{m:02}{d:02}{h:02}{mi:02}{s:02}Z"), format!("{y:04}-{m:02}-{d:02} {h:02}:{mi:02} UTC"))
}

pub struct SignOptions {
    pub page: u32,
    /// Where the visible signature goes (user space); None = invisible signature.
    pub rect: Option<[f64; 4]>,
    pub reason: String,
    pub location: String,
    /// Certify instead of approve (must be the document's first signature): which later
    /// changes keep the certification valid. 1 = none, 2 = filling in forms and signing,
    /// 3 = also comments.
    pub certify: Option<u8>,
    /// Sign in this existing, empty signature field (its place and page) instead of making one.
    pub field: Option<String>,
}

/// The certification level of a document (from its catalog's /Perms /DocMDP), if certified.
pub fn certification_level(doc: &Document) -> Option<u8> {
    let perms = doc.catalog().ok()?.get(b"Perms").ok().map(|o| deref(doc, o))?.as_dict().ok()?;
    let sig = deref(doc, perms.get(b"DocMDP").ok()?).as_dict().ok()?;
    let refs = deref(doc, sig.get(b"Reference").ok()?).as_array().ok()?;
    let r = refs.iter().filter_map(|r| deref(doc, r).as_dict().ok()).find(|r| r.get(b"TransformMethod").and_then(Object::as_name).ok() == Some(b"DocMDP".as_slice()))?;
    Some(r.get(b"TransformParams").map(|o| deref(doc, o)).and_then(Object::as_dict).ok().and_then(|t| t.get(b"P").and_then(Object::as_i64).ok()).unwrap_or(2).clamp(1, 3) as u8)
}

/// What each certification level allows after certifying.
pub fn certify_level_label(p: u8) -> &'static str {
    match p {
        1 => "No changes allowed",
        2 => "Filling in forms and signing",
        _ => "Filling in forms, signing and commenting",
    }
}

fn helv() -> Dictionary {
    Dictionary::from_iter(vec![(
        "Font",
        Object::Dictionary(Dictionary::from_iter(vec![(
            "Helv",
            Object::Dictionary(Dictionary::from_iter(vec![
                ("Type", Object::Name(b"Font".to_vec())),
                ("Subtype", Object::Name(b"Type1".to_vec())),
                ("BaseFont", Object::Name(b"Helvetica".to_vec())),
                ("Encoding", Object::Name(b"WinAnsiEncoding".to_vec())),
            ])),
        )])),
    )])
}

fn lit(text: &str) -> String {
    let mut s = String::from("(");
    for b in crate::stamp::win_ansi(text) {
        match b {
            b'(' | b')' | b'\\' => {
                s.push('\\');
                s.push(b as char);
            }
            32..=126 => s.push(b as char),
            _ => s.push_str(&format!("\\{b:03o}")),
        }
    }
    s + ")"
}

/// Adds the signature dictionary, its widget and appearance to `target`.
/// `reference` is the full document (it differs from `target` for incremental
/// updates, where `target` only holds the objects being changed).
fn place_signature(target: &mut Document, reference: &Document, page_id: ObjectId, id: &DigitalId, opts: &SignOptions) -> Result<()> {
    let (pdf_date, human_date) = now();
    let signer = id.name();
    let mut sig = Dictionary::from_iter(vec![
        ("Type", Object::Name(b"Sig".to_vec())),
        ("Filter", Object::Name(b"Adobe.PPKLite".to_vec())),
        ("SubFilter", Object::Name(b"adbe.pkcs7.detached".to_vec())),
        ("ByteRange", Object::Array(vec![0.into(), PLACEHOLDER.into(), PLACEHOLDER.into(), PLACEHOLDER.into()])),
        ("Contents", Object::String(vec![0u8; SIG_SPACE], StringFormat::Hexadecimal)),
        ("M", Object::string_literal(pdf_date)),
        ("Name", encode_text_string(&signer)),
    ]);
    if !opts.reason.trim().is_empty() {
        sig.set("Reason", encode_text_string(opts.reason.trim()));
    }
    if !opts.location.trim().is_empty() {
        sig.set("Location", encode_text_string(opts.location.trim()));
    }
    let existing = crate::forms::list_fields(reference).into_iter().filter(|f| f.kind == crate::forms::FieldKind::Signature).count();
    if opts.certify.is_none() && certification_level(reference) == Some(1) {
        return Err(bad("This document is certified with no changes allowed, so it cannot be signed again"));
    }
    if let Some(p) = opts.certify {
        if !(1..=3).contains(&p) {
            return Err(bad("Certification level must be 1, 2 or 3"));
        }
        let certified = reference.catalog().ok().and_then(|c| c.get(b"Perms").ok()).map(|o| deref(reference, o)).and_then(|o| o.as_dict().ok()).is_some_and(|d| d.has(b"DocMDP"));
        if existing > 0 || certified {
            return Err(bad("Only an unsigned document can be certified: certify first, then others sign"));
        }
        let params = Dictionary::from_iter(vec![("Type", Object::Name(b"TransformParams".to_vec())), ("P", Object::Integer(p.into())), ("V", Object::Name(b"1.2".to_vec()))]);
        let reference_dict = Dictionary::from_iter(vec![
            ("Type", Object::Name(b"SigRef".to_vec())),
            ("TransformMethod", Object::Name(b"DocMDP".to_vec())),
            ("TransformParams", Object::Dictionary(params)),
        ]);
        sig.set("Reference", Object::Array(vec![Object::Dictionary(reference_dict)]));
    }
    let sig_id = target.add_object(sig);
    if opts.certify.is_some() {
        let mut perms = match target.catalog()?.get(b"Perms").map(|o| deref(target, o)) {
            Ok(Object::Dictionary(d)) => d.clone(),
            _ => Dictionary::new(),
        };
        perms.set("DocMDP", Object::Reference(sig_id));
        target.catalog_mut()?.set("Perms", Object::Dictionary(perms));
    }
    // Signing into an empty signature field prepared earlier.
    if let Some(name) = &opts.field {
        let f = crate::forms::list_fields(reference)
            .into_iter()
            .find(|f| f.kind == crate::forms::FieldKind::Signature && &f.name == name)
            .ok_or_else(|| bad(format!("No signature field called {name}")))?;
        let mut fd = reference.get_dictionary(f.id)?.clone();
        if fd.has(b"V") {
            return Err(bad(format!("{name} is already signed")));
        }
        let r: Vec<f64> = fd.get(b"Rect").and_then(Object::as_array).map(|a| a.iter().filter_map(|v| v.as_float().ok().map(f64::from)).collect()).unwrap_or_default();
        if r.len() == 4 && (r[2] - r[0]).abs() > 1.0 && (r[3] - r[1]).abs() > 1.0 {
            let ap = signature_appearance(target, (r[2] - r[0]).abs(), (r[3] - r[1]).abs(), &signer, &human_date, opts);
            fd.set("AP", Object::Dictionary(Dictionary::from_iter(vec![("N", Object::Reference(ap))])));
        }
        fd.set("V", Object::Reference(sig_id));
        fd.set("F", Object::Integer(4 | 128));
        target.objects.insert(f.id, Object::Dictionary(fd));
        let form = target.catalog()?.get(b"AcroForm").and_then(Object::as_reference).ok();
        match form {
            Some(af) => {
                if let std::collections::btree_map::Entry::Vacant(e) = target.objects.entry(af) {
                    let d = reference.get_dictionary(af)?.clone();
                    e.insert(Object::Dictionary(d));
                }
                target.get_dictionary_mut(af)?.set("SigFlags", Object::Integer(3));
            }
            None => {
                if let Ok(Object::Dictionary(d)) = target.catalog_mut()?.get_mut(b"AcroForm") {
                    d.set("SigFlags", Object::Integer(3));
                }
            }
        }
        return Ok(());
    }
    let rect = opts.rect.unwrap_or([0.0; 4]);
    let mut field = Dictionary::from_iter(vec![
        ("Type", Object::Name(b"Annot".to_vec())),
        ("Subtype", Object::Name(b"Widget".to_vec())),
        ("FT", Object::Name(b"Sig".to_vec())),
        ("T", encode_text_string(&format!("Signature{}", existing + 1))),
        ("V", Object::Reference(sig_id)),
        ("Rect", Object::Array(rect.iter().map(|v| Object::Real(*v as f32)).collect())),
        ("F", Object::Integer(4 | 128)), // Print | Locked
        ("P", Object::Reference(page_id)),
    ]);
    if let Some(r) = opts.rect {
        let form = signature_appearance(target, r[2] - r[0], r[3] - r[1], &signer, &human_date, opts);
        field.set("AP", Object::Dictionary(Dictionary::from_iter(vec![("N", Object::Reference(form))])));
    }
    let field_id = target.add_object(field);
    attach_field(target, page_id, field_id)
}

/// The visible signature: who signed, when, why and where, in a w × h box.
fn signature_appearance(target: &mut Document, w: f64, h: f64, signer: &str, human_date: &str, opts: &SignOptions) -> ObjectId {
    {
        let mut lines = vec![format!("Digitally signed by {signer}"), format!("Date: {human_date}")];
        if !opts.reason.trim().is_empty() {
            lines.push(format!("Reason: {}", opts.reason.trim()));
        }
        if !opts.location.trim().is_empty() {
            lines.push(format!("Location: {}", opts.location.trim()));
        }
        let size = (h / (lines.len() as f64 * 1.3 + 0.6)).clamp(4.0, 10.0);
        let mut ap = format!(
            "0.1 0.2 0.5 RG 1 w 0.5 0.5 {:.2} {:.2} re S BT /Helv {size:.2} Tf 0.1 0.2 0.5 rg {:.2} TL 4 {:.2} Td ",
            w - 1.0,
            h - 1.0,
            size * 1.3,
            h - size * 1.2
        );
        for (i, l) in lines.iter().enumerate() {
            if i > 0 {
                ap.push_str("T* ");
            }
            ap.push_str(&lit(l));
            ap.push_str(" Tj ");
        }
        ap.push_str("ET");
        target.add_object(Stream::new(
            Dictionary::from_iter(vec![
                ("Type", Object::Name(b"XObject".to_vec())),
                ("Subtype", Object::Name(b"Form".to_vec())),
                ("BBox", Object::Array(vec![0.into(), 0.into(), Object::Real(w as f32), Object::Real(h as f32)])),
                ("Resources", Object::Dictionary(helv())),
            ]),
            ap.into_bytes(),
        ))
    }
}

/// Fills in the byte range and the CMS signature in serialized bytes; the
/// placeholders are looked for from `search_from` on (after earlier revisions).
fn finish(bytes: Vec<u8>, search_from: usize, id: &DigitalId, tsa: Option<&str>) -> Result<Vec<u8>> {
    fill(bytes, search_from, |digest| cms_signature(id, digest, tsa))
}

/// Fills the byte range, then `contents(SHA-256 of the covered bytes)` into the placeholder.
fn fill(mut bytes: Vec<u8>, search_from: usize, contents: impl FnOnce(&[u8]) -> Result<Vec<u8>>) -> Result<Vec<u8>> {
    let hex_len = SIG_SPACE * 2;
    let zeros = vec![b'0'; hex_len];
    let tail = bytes.get(search_from..).unwrap_or(&[]);
    let c_start = search_from + find(tail, &[b"<".as_slice(), &zeros, b">"].concat()).ok_or_else(|| bad("Could not place the signature"))?;
    let c_end = c_start + hex_len + 2; // after '>'
    let ph = format!("{PLACEHOLDER} {PLACEHOLDER} {PLACEHOLDER}");
    let br = search_from + find(&bytes[search_from..], ph.as_bytes()).ok_or_else(|| bad("Could not place the byte range"))?;
    let range = format!("{c_start} {c_end} {}", bytes.len() - c_end);
    if range.len() > ph.len() {
        return Err(bad("File too large to sign"));
    }
    bytes[br..br + ph.len()].copy_from_slice(format!("{range:<width$}", width = ph.len()).as_bytes());

    let mut hasher = Sha256::new();
    hasher.update(&bytes[..c_start]);
    hasher.update(&bytes[c_end..]);
    let digest = hasher.finalize().to_vec();
    let cms = contents(&digest)?;
    if cms.len() > SIG_SPACE {
        return Err(bad("Signature larger than the space reserved for it"));
    }
    let hex: String = cms.iter().map(|b| format!("{b:02x}")).collect();
    bytes[c_start + 1..c_start + 1 + hex.len()].copy_from_slice(hex.as_bytes());
    Ok(bytes)
}

/// Signs a copy of `doc` (rewriting the whole file) and returns the signed
/// bytes. Use [`sign_incremental`] for files that are already signed.
pub fn sign_document(doc: &Document, id: &DigitalId, opts: &SignOptions, tsa: Option<&str>) -> Result<Vec<u8>> {
    let mut doc = doc.clone();
    let pages = doc.get_pages();
    let total = pages.len() as u32;
    let page_id = *pages.get(&opts.page).ok_or(GlyphbindError::InvalidPage { page: opts.page, total })?;
    let reference = doc.clone();
    place_signature(&mut doc, &reference, page_id, id, opts)?;
    // Without object streams, so the signature dictionary is plain text we can patch.
    let bytes = crate::save_bytes(&mut doc, false)?;
    finish(bytes, 0, id, tsa)
}

/// Signs an existing, unmodified file by appending an incremental update, so
/// earlier signatures stay valid (co-signing).
pub fn sign_incremental(file: &[u8], id: &DigitalId, opts: &SignOptions, tsa: Option<&str>) -> Result<Vec<u8>> {
    let mut inc = lopdf::IncrementalDocument::load_from(std::io::Cursor::new(file))?;
    let prev = inc.get_prev_documents().clone();
    if prev.is_encrypted() {
        return Err(bad("Signing a password-protected file is not supported"));
    }
    let pages = prev.get_pages();
    let total = pages.len() as u32;
    let page_id = *pages.get(&opts.page).ok_or(GlyphbindError::InvalidPage { page: opts.page, total })?;
    // Bring over every object the new signature changes.
    let root = prev.trailer.get(b"Root").and_then(Object::as_reference)?;
    let mut to_clone = vec![page_id, root];
    if let Ok(Object::Reference(r)) = prev.get_dictionary(page_id)?.get(b"Annots") {
        to_clone.push(*r);
    }
    if let Ok(Object::Reference(af)) = prev.catalog()?.get(b"AcroForm") {
        to_clone.push(*af);
        if let Ok(Object::Reference(f)) = prev.get_dictionary(*af)?.get(b"Fields") {
            to_clone.push(*f);
        }
    }
    for oid in to_clone {
        inc.opt_clone_object_to_new_document(oid)?;
    }
    place_signature(&mut inc.new_document, &prev, page_id, id, opts)?;
    let mut bytes = Vec::new();
    inc.save_to(&mut bytes)?;
    finish(bytes, file.len(), id, tsa)
}

/// Adds a document timestamp (Acrobat's Timestamp Document; PAdES /DocTimeStamp, an RFC 3161
/// token over the whole file) as an incremental update, so earlier signatures stay valid.
/// It proves the file existed, unchanged, at that time, without anyone signing it.
pub fn timestamp_document(file: &[u8], tsa: &str) -> Result<Vec<u8>> {
    let url = tsa.trim();
    if url.is_empty() {
        return Err(bad("Give a timestamp server address"));
    }
    doc_timestamp_with(file, |digest| fetch_timestamp_digest(url, digest))
}

fn doc_timestamp_with(file: &[u8], token: impl FnOnce(&[u8]) -> Result<Vec<u8>>) -> Result<Vec<u8>> {
    let mut inc = lopdf::IncrementalDocument::load_from(std::io::Cursor::new(file))?;
    let prev = inc.get_prev_documents().clone();
    if prev.is_encrypted() {
        return Err(bad("Timestamping a password-protected file is not supported"));
    }
    let page_id = *prev.get_pages().get(&1).ok_or_else(|| bad("The document has no pages"))?;
    let root = prev.trailer.get(b"Root").and_then(Object::as_reference)?;
    let mut to_clone = vec![page_id, root];
    if let Ok(Object::Reference(r)) = prev.get_dictionary(page_id)?.get(b"Annots") {
        to_clone.push(*r);
    }
    if let Ok(Object::Reference(af)) = prev.catalog()?.get(b"AcroForm") {
        to_clone.push(*af);
        if let Ok(Object::Reference(f)) = prev.get_dictionary(*af)?.get(b"Fields") {
            to_clone.push(*f);
        }
    }
    for oid in to_clone {
        inc.opt_clone_object_to_new_document(oid)?;
    }
    let doc = &mut inc.new_document;
    let sig = doc.add_object(Dictionary::from_iter(vec![
        ("Type", Object::Name(b"DocTimeStamp".to_vec())),
        ("Filter", Object::Name(b"Adobe.PPKLite".to_vec())),
        ("SubFilter", Object::Name(b"ETSI.RFC3161".to_vec())),
        ("ByteRange", Object::Array(vec![0.into(), PLACEHOLDER.into(), PLACEHOLDER.into(), PLACEHOLDER.into()])),
        ("Contents", Object::String(vec![0u8; SIG_SPACE], StringFormat::Hexadecimal)),
    ]));
    let n = crate::forms::list_fields(&prev).len() + 1;
    let field = doc.add_object(Dictionary::from_iter(vec![
        ("Type", Object::Name(b"Annot".to_vec())),
        ("Subtype", Object::Name(b"Widget".to_vec())),
        ("FT", Object::Name(b"Sig".to_vec())),
        ("T", Object::string_literal(format!("DocTimeStamp{n}"))),
        ("Rect", Object::Array(vec![0.into(), 0.into(), 0.into(), 0.into()])),
        ("F", Object::Integer(132)),
        ("P", Object::Reference(page_id)),
        ("V", Object::Reference(sig)),
    ]));
    attach_field(doc, page_id, field)?;
    let mut bytes = Vec::new();
    inc.save_to(&mut bytes)?;
    fill(bytes, file.len(), token)
}

fn attach_field(doc: &mut Document, page_id: ObjectId, field_id: ObjectId) -> Result<()> {
    let mut annots = match doc.get_dictionary(page_id)?.get(b"Annots").map(|o| deref(doc, o)) {
        Ok(Object::Array(a)) => a.clone(),
        _ => vec![],
    };
    annots.push(Object::Reference(field_id));
    doc.get_dictionary_mut(page_id)?.set("Annots", Object::Array(annots));
    let form_ref = doc.catalog()?.get(b"AcroForm").and_then(Object::as_reference).ok();
    let mut form = match form_ref {
        Some(id) => doc.get_dictionary(id)?.clone(),
        None => match doc.catalog()?.get(b"AcroForm") {
            Ok(Object::Dictionary(d)) => d.clone(),
            _ => Dictionary::new(),
        },
    };
    let mut fields = match form.get(b"Fields").map(|o| deref(doc, o)) {
        Ok(Object::Array(a)) => a.clone(),
        _ => vec![],
    };
    fields.push(Object::Reference(field_id));
    form.set("Fields", Object::Array(fields));
    form.set("SigFlags", Object::Integer(3));
    match form_ref {
        Some(id) => {
            doc.objects.insert(id, Object::Dictionary(form));
        }
        None => doc.catalog_mut()?.set("AcroForm", Object::Dictionary(form)),
    }
    Ok(())
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn fail<E: std::fmt::Display>(e: E) -> GlyphbindError {
    bad(format!("Signing failed: {e}"))
}

/// id-aa-timeStampToken (RFC 3161 token as an unsigned signer attribute).
const TIMESTAMP_TOKEN: const_oid::ObjectIdentifier = const_oid::ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.16.2.14");

/// A DER element: tag, length, body (bodies up to 16 MB).
fn tlv(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    match body.len() {
        n if n < 0x80 => out.push(n as u8),
        n if n < 0x100 => out.extend([0x81, n as u8]),
        n if n < 0x10000 => out.extend([0x82, (n >> 8) as u8, n as u8]),
        n => out.extend([0x83, (n >> 16) as u8, (n >> 8) as u8, n as u8]),
    }
    out.extend_from_slice(body);
    out
}

/// Splits off the first DER element: (tag, body, rest).
fn take(b: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let total = der_len(b)?;
    let hdr = if b[1] < 0x80 { 2 } else { 2 + (b[1] & 0x7F) as usize };
    Some((b[0], b.get(hdr..total)?, &b[total..]))
}

/// DER of an RFC 3161 TimeStampReq for a SHA-256 digest (certReq = true).
fn timestamp_request(digest: &[u8]) -> Vec<u8> {
    let sha256_alg = tlv(0x30, &[tlv(0x06, &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01]), vec![0x05, 0x00]].concat());
    let imprint = tlv(0x30, &[sha256_alg, tlv(0x04, digest)].concat());
    let mut nonce = [0u8; 8];
    let _ = getrandom::fill(&mut nonce);
    nonce[0] &= 0x7F;
    tlv(0x30, &[tlv(0x02, &[1]), imprint, tlv(0x02, &nonce), tlv(0x01, &[0xFF])].concat())
}

/// Asks a timestamp authority to timestamp `signature` (RFC 3161 over HTTP).
fn fetch_timestamp(url: &str, signature: &[u8]) -> Result<Vec<u8>> {
    crate::net::allowed("a trusted timestamp")?;
    let req = timestamp_request(&Sha256::digest(signature));
    let mut resp = ureq::post(url)
        .header("Content-Type", "application/timestamp-query")
        .send(&req[..])
        .map_err(|e| bad(format!("Timestamp server: {e}")))?;
    let body = resp.body_mut().read_to_vec().map_err(|e| bad(format!("Timestamp server: {e}")))?;
    timestamp_token(&body)
}

/// Asks a timestamp authority to timestamp a SHA-256 `digest` directly.
fn fetch_timestamp_digest(url: &str, digest: &[u8]) -> Result<Vec<u8>> {
    crate::net::allowed("a trusted timestamp")?;
    let req = timestamp_request(digest);
    let mut resp = ureq::post(url)
        .header("Content-Type", "application/timestamp-query")
        .send(&req[..])
        .map_err(|e| bad(format!("Timestamp server: {e}")))?;
    let body = resp.body_mut().read_to_vec().map_err(|e| bad(format!("Timestamp server: {e}")))?;
    timestamp_token(&body)
}

/// The TimeStampToken (a ContentInfo) from a TimeStampResp, if the status is granted.
fn timestamp_token(resp: &[u8]) -> Result<Vec<u8>> {
    // TimeStampResp ::= SEQUENCE { status PKIStatusInfo, timeStampToken ContentInfo OPTIONAL }
    let outer_len = der_len(resp).ok_or_else(|| bad("Bad timestamp response"))?;
    let hdr = if resp.get(1).is_some_and(|b| *b >= 0x80) { 2 + (resp[1] & 0x7F) as usize } else { 2 };
    let body = resp.get(hdr..outer_len).ok_or_else(|| bad("Bad timestamp response"))?;
    let status_len = der_len(body).ok_or_else(|| bad("Bad timestamp response"))?;
    let status = &body[..status_len];
    // PKIStatus INTEGER is the first thing inside; 0 = granted, 1 = granted with mods.
    let code = status.iter().skip(2).position(|b| *b == 0x02).and_then(|i| status.get(2 + i + 2)).copied().unwrap_or(2);
    if code > 1 {
        return Err(bad("The timestamp server refused the request"));
    }
    let token = &body[status_len..];
    let len = der_len(token).ok_or_else(|| bad("No timestamp token in the response"))?;
    Ok(token[..len].to_vec())
}

fn cms_signature(id: &DigitalId, digest: &[u8], tsa: Option<&str>) -> Result<Vec<u8>> {
    match &id.key {
        Key::Rsa(k) => cms_with(&SigningKey::<Sha256>::new(k.clone()), id, digest, tsa),
        Key::Store { der, silent } => cms_with(&crate::winstore::StoreSigner::new(&id.certificate, der.clone(), *silent)?, id, digest, tsa),
    }
}

fn cms_with<S>(signer: &S, id: &DigitalId, digest: &[u8], tsa: Option<&str>) -> Result<Vec<u8>>
where
    S: rsa::signature::Keypair + spki::DynSignatureAlgorithmIdentifier + rsa::signature::Signer<rsa::pkcs1v15::Signature>,
{
    let econtent = EncapsulatedContentInfo { econtent_type: const_oid::db::rfc5911::ID_DATA, econtent: None };
    let sid = SignerIdentifier::IssuerAndSerialNumber(IssuerAndSerialNumber {
        issuer: id.certificate.tbs_certificate.issuer.clone(),
        serial_number: id.certificate.tbs_certificate.serial_number.clone(),
    });
    let sha256 = AlgorithmIdentifierOwned { oid: const_oid::db::rfc5912::ID_SHA_256, parameters: None };
    let info = SignerInfoBuilder::new(signer, sid, sha256.clone(), &econtent, Some(digest)).map_err(fail)?;
    let mut builder = SignedDataBuilder::new(&econtent);
    builder.add_digest_algorithm(sha256).map_err(fail)?.add_certificate(CertificateChoices::Certificate(id.certificate.clone())).map_err(fail)?;
    for extra in &id.chain {
        builder.add_certificate(CertificateChoices::Certificate(extra.clone())).map_err(fail)?;
    }
    let ci: ContentInfo = builder.add_signer_info::<_, rsa::pkcs1v15::Signature>(info).map_err(fail)?.build().map_err(fail)?;
    let Some(url) = tsa.filter(|u| !u.trim().is_empty()) else {
        return ci.to_der().map_err(fail);
    };
    // Timestamp the signature value and attach the token as an unsigned attribute.
    let mut sd: SignedData = ci.content.decode_as().map_err(fail)?;
    let mut infos: Vec<cms::signed_data::SignerInfo> = sd.signer_infos.0.iter().cloned().collect();
    let token = fetch_timestamp(url.trim(), infos[0].signature.as_bytes())?;
    let value = der::Any::from_der(&token).map_err(fail)?;
    let attr = x509_cert::attr::Attribute { oid: TIMESTAMP_TOKEN, values: der::asn1::SetOfVec::try_from(vec![value]).map_err(fail)? };
    infos[0].unsigned_attrs = Some(der::asn1::SetOfVec::try_from(vec![attr]).map_err(fail)?);
    sd.signer_infos = cms::signed_data::SignerInfos(der::asn1::SetOfVec::try_from(infos).map_err(fail)?);
    let ci = ContentInfo { content_type: const_oid::db::rfc5911::ID_SIGNED_DATA, content: der::Any::encode_from(&sd).map_err(fail)? };
    ci.to_der().map_err(fail)
}

/// What validating one signature found.
#[derive(Debug, Clone)]
pub struct SignatureStatus {
    pub signer: String,
    pub date: String,
    pub reason: String,
    /// The signed bytes are unchanged and the signature matches the certificate.
    pub valid: bool,
    /// The signature covers the whole file (no changes appended after signing).
    pub covers_whole_file: bool,
    /// The certificate signed itself, so the identity is not vouched for by anyone.
    pub self_signed: bool,
    /// Time from an embedded RFC 3161 timestamp (UTC), if any.
    pub timestamp: Option<String>,
    /// A later revision adds another signature (normal when co-signing).
    pub later_signed: bool,
    /// A certification signature and its level (1 = no changes, 2 = forms and signing,
    /// 3 = also comments); None for an approval signature.
    pub certification: Option<u8>,
    /// A later revision adds long-term validation data (/DSS).
    pub validation_added: bool,
    /// What later revisions changed beyond adding signatures (empty = nothing).
    pub changes_after: Vec<String>,
    /// The certificate chains up to a certificate in the trusted list.
    pub trusted: bool,
    /// Why the identity is (not) trusted.
    pub trust_note: String,
    /// The certificate was outside its validity period when the document was signed.
    pub expired: bool,
    /// The signer's certificate (DER), e.g. to add it to the trusted list.
    pub certificate: Vec<u8>,
    /// Other certificates embedded in the signature (DER), e.g. the issuer.
    pub embedded: Vec<Vec<u8>>,
    pub problem: Option<String>,
    /// Where the signed revision ends in the file (its bytes are the signed version).
    pub signed_end: usize,
}

impl SignatureStatus {
    /// Intact, the certificate was valid when signing, and anything added
    /// afterwards is only further signatures or validation data.
    pub fn ok(&self) -> bool {
        // Level 1 forbids even later signatures (validation data may still be added);
        // levels 2 and 3 accept the changes they allow on their own (changes_after is
        // judged by that level).
        let locked = self.certification == Some(1) && self.later_signed;
        self.valid && !self.expired && !locked && (self.covers_whole_file || ((self.later_signed || self.validation_added || self.certification.is_some_and(|p| p >= 2)) && self.changes_after.is_empty()))
    }
}

/// Verifies an RSA (SHA-2) signature over `data` with `issuer`'s public key.
fn rsa_signed(alg: &const_oid::ObjectIdentifier, data: &[u8], signature: &[u8], issuer: &Certificate) -> bool {
    let Ok(spki) = issuer.tbs_certificate.subject_public_key_info.to_der() else { return false };
    let Ok(pk) = RsaPublicKey::from_public_key_der(&spki) else { return false };
    let Ok(sig) = rsa::pkcs1v15::Signature::try_from(signature) else { return false };
    let tbs = data;
    match alg.to_string().as_str() {
        "1.2.840.113549.1.1.11" => VerifyingKey::<Sha256>::new(pk).verify(tbs, &sig).is_ok(),
        "1.2.840.113549.1.1.12" => VerifyingKey::<Sha384>::new(pk).verify(tbs, &sig).is_ok(),
        "1.2.840.113549.1.1.13" => VerifyingKey::<Sha512>::new(pk).verify(tbs, &sig).is_ok(),
        _ => false,
    }
}

/// Verifies `cert`'s signature with `issuer`'s public key (RSA with SHA-2).
fn cert_signed_by(cert: &Certificate, issuer: &Certificate) -> bool {
    let Ok(tbs) = cert.tbs_certificate.to_der() else { return false };
    rsa_signed(&cert.signature_algorithm.oid, &tbs, cert.signature.raw_bytes(), issuer)
}

/// Result of an online revocation check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Revocation {
    /// Listed as revoked on the given date.
    Revoked(String),
    /// The issuer's current revocation list does not list it.
    Good,
    /// Could not be decided, and why.
    Unknown(String),
}

/// The CRL distribution point URLs named in a certificate.
fn crl_urls(cert: &Certificate) -> Vec<String> {
    use x509_cert::ext::pkix::name::{DistributionPointName, GeneralName};
    use x509_cert::ext::pkix::CrlDistributionPoints;
    let mut out = Vec::new();
    for ext in cert.tbs_certificate.extensions.iter().flatten() {
        if ext.extn_id.to_string() != "2.5.29.31" {
            continue;
        }
        let Ok(points) = CrlDistributionPoints::from_der(ext.extn_value.as_bytes()) else { continue };
        for dp in points.0 {
            if let Some(DistributionPointName::FullName(names)) = dp.distribution_point {
                for n in names {
                    if let GeneralName::UniformResourceIdentifier(u) = n {
                        out.push(u.to_string());
                    }
                }
            }
        }
    }
    out
}

fn human_time(t: &x509_cert::time::Time) -> String {
    let secs = t.to_unix_duration().as_secs() as i64;
    let days = secs.div_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{:04}-{m:02}-{d:02}", yoe + era * 400 + i64::from(m <= 2))
}

/// id-ad-ocsp (access method in the Authority Information Access extension).
const OCSP_ACCESS: const_oid::ObjectIdentifier = const_oid::ObjectIdentifier::new_unwrap("1.3.6.1.5.5.7.48.1");

/// OCSP responder URLs from the certificate's Authority Information Access extension.
fn ocsp_urls(cert: &Certificate) -> Vec<String> {
    use x509_cert::ext::pkix::{name::GeneralName, AuthorityInfoAccessSyntax};
    let mut out = Vec::new();
    for ext in cert.tbs_certificate.extensions.iter().flatten().filter(|e| e.extn_id.to_string() == "1.3.6.1.5.5.7.1.1") {
        let Ok(aia) = AuthorityInfoAccessSyntax::from_der(ext.extn_value.as_bytes()) else { continue };
        for ad in aia.0.into_iter().filter(|ad| ad.access_method == OCSP_ACCESS) {
            if let GeneralName::UniformResourceIdentifier(u) = ad.access_location {
                out.push(u.to_string());
            }
        }
    }
    out
}

/// OCSP CertID of `cert`, with SHA-1 hashes as RFC 5019 responders expect.
fn ocsp_cert_id(cert: &Certificate, issuer: &Certificate) -> Option<Vec<u8>> {
    use sha1::Sha1;
    let name = cert.tbs_certificate.issuer.to_der().ok()?;
    let key = issuer.tbs_certificate.subject_public_key_info.subject_public_key.raw_bytes();
    let serial = cert.tbs_certificate.serial_number.to_der().ok()?;
    let sha1_alg = tlv(0x30, &[tlv(0x06, &[0x2B, 0x0E, 0x03, 0x02, 0x1A]), vec![0x05, 0x00]].concat());
    Some(tlv(0x30, &[sha1_alg, tlv(0x04, &Sha1::digest(&name)), tlv(0x04, &Sha1::digest(key)), serial].concat()))
}

/// OCSPRequest { tbsRequest { requestList { Request { reqCert } } } } for one certificate.
fn ocsp_request(cert_id: &[u8]) -> Vec<u8> {
    tlv(0x30, &tlv(0x30, &tlv(0x30, &tlv(0x30, cert_id))))
}

/// Whether a responder certificate carries the OCSP-signing extended key usage.
fn ocsp_signer(c: &Certificate) -> bool {
    c.tbs_certificate.extensions.iter().flatten().any(|e| {
        e.extn_id.to_string() == "2.5.29.37" && x509_cert::ext::pkix::ExtendedKeyUsage::from_der(e.extn_value.as_bytes()).is_ok_and(|k| k.0.iter().any(|o| o.to_string() == "1.3.6.1.5.5.7.3.9"))
    })
}

/// The certificate's status in a DER OCSPResponse. The answer is believed only when it
/// is signed by the issuer, or by a responder certificate the issuer authorised for OCSP.
// Answers past their nextUpdate (or, without one, older than a week) are refused as stale, so an old
// recorded "good" cannot be replayed indefinitely.
// ponytail: no request nonce (most responders ignore it and serve cached answers); RSA signatures only (as for CRLs).
fn ocsp_status(resp: &[u8], cert: &Certificate, issuer: &Certificate, fresh: bool) -> std::result::Result<Revocation, String> {
    let unreadable = || "Unreadable OCSP response".to_string();
    let (_, outer, _) = take(resp).ok_or_else(unreadable)?;
    let (tag, status, rest) = take(outer).ok_or_else(unreadable)?;
    if tag != 0x0A || status != [0] {
        return Err(format!("The OCSP responder refused the request (status {})", status.first().copied().unwrap_or(255)));
    }
    let (_, explicit, _) = take(rest).ok_or_else(unreadable)?;
    let (_, response_bytes, _) = take(explicit).ok_or_else(unreadable)?;
    let (_, _kind, rest) = take(response_bytes).ok_or_else(unreadable)?;
    let (_, basic_der, _) = take(rest).ok_or_else(unreadable)?;
    // BasicOCSPResponse { tbsResponseData, signatureAlgorithm, signature, [0] certs }
    let (_, basic, _) = take(basic_der).ok_or_else(unreadable)?;
    let tbs_raw = basic.get(..der_len(basic).ok_or_else(unreadable)?).ok_or_else(unreadable)?;
    let (_, tbs, rest) = take(basic).ok_or_else(unreadable)?;
    let alg = AlgorithmIdentifierOwned::from_der(rest.get(..der_len(rest).ok_or_else(unreadable)?).ok_or_else(unreadable)?).map_err(|_| unreadable())?;
    let (_, _, rest) = take(rest).ok_or_else(unreadable)?;
    let (_, sig, rest) = take(rest).ok_or_else(unreadable)?;
    let sig = sig.get(1..).ok_or_else(unreadable)?; // past the unused-bits byte
    let mut signers = vec![issuer.clone()];
    if let Some((0xA0, certs, _)) = take(rest) {
        if let Some((_, mut list, _)) = take(certs) {
            while let Some(n) = der_len(list).filter(|n| *n <= list.len()) {
                if let Ok(c) = Certificate::from_der(&list[..n]) {
                    if cert_signed_by(&c, issuer) && ocsp_signer(&c) {
                        signers.push(c);
                    }
                }
                list = &list[n..];
            }
        }
    }
    if !signers.iter().any(|s| rsa_signed(&alg.oid, tbs_raw, sig, s)) {
        return Err("The OCSP answer is not signed by the certificate's issuer".into());
    }
    // ResponseData { [0] version, responderID ([1]/[2]), producedAt, responses, [1] extensions }
    let mut items = tbs;
    let mut responses = None;
    while let Some((tag, body, rest)) = take(items) {
        if tag == 0x30 {
            responses = Some(body);
            break;
        }
        items = rest;
    }
    let serial = cert.tbs_certificate.serial_number.to_der().map_err(|_| unreadable())?;
    let mut list = responses.ok_or_else(unreadable)?;
    while let Some((_, single, rest)) = take(list) {
        list = rest;
        // SingleResponse { certID { hashAlg, nameHash, keyHash, serial }, certStatus, thisUpdate, ... }
        let Some((_, cert_id, after)) = take(single) else { continue };
        let Some((_, _, id_rest)) = take(cert_id).and_then(|(_, _, r)| take(r)).and_then(|(_, _, r)| take(r)) else { continue };
        if !id_rest.starts_with(&serial) {
            continue;
        }
        // certStatus, then thisUpdate and an optional [0] nextUpdate.
        let Some((status_tag, status_body, times)) = take(after) else { return Err(unreadable()) };
        let secs = |tlv: &[u8]| der::asn1::GeneralizedTime::from_der(tlv).ok().map(|t| t.to_unix_duration().as_secs());
        let this_update = take(times).and_then(|(_, _, _)| secs(&times[..der_len(times)?]));
        let next_update = take(times).and_then(|(_, _, rest)| take(rest)).and_then(|(tag, body, _)| if tag == 0xA0 { secs(body) } else { None });
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        match (this_update, next_update) {
            (None, _) => return Err(unreadable()),
            _ if !fresh => {}
            (Some(t), _) if t > now + 600 => return Err("The OCSP answer is dated in the future (check the computer's clock)".into()),
            (_, Some(n)) if n + 600 < now => return Err("The OCSP answer is out of date (past its next update)".into()),
            (Some(t), None) if now.saturating_sub(t) > 7 * 86_400 => return Err("The OCSP answer is more than a week old".into()),
            _ => {}
        }
        return match (status_tag, status_body) {
            (0x80, _) => Ok(Revocation::Good),
            (0xA1, info) => {
                let when = take(info).map(|(_, t, _)| String::from_utf8_lossy(t).into_owned()).unwrap_or_default();
                Ok(Revocation::Revoked(if when.len() >= 8 { format!("{}-{}-{}", &when[..4], &when[4..6], &when[6..8]) } else { "an unknown date".into() }))
            }
            _ => Ok(Revocation::Unknown("The OCSP responder does not know this certificate".into())),
        };
    }
    Err("The OCSP answer does not cover this certificate".into())
}

/// A signed revocation answer as fetched: an OCSP response or a revocation list (DER).
#[derive(Debug, Clone)]
pub enum Evidence {
    Ocsp(Vec<u8>),
    Crl(Vec<u8>),
}

/// The issuer of `cert` among `pool` (DER), or the certificate itself when self-signed.
fn issuer_of(cert: &Certificate, pool: &[Vec<u8>]) -> Option<Certificate> {
    if cert.tbs_certificate.issuer == cert.tbs_certificate.subject {
        return Some(cert.clone());
    }
    pool.iter().filter_map(|d| Certificate::from_der(d).ok()).find(|c| c.tbs_certificate.subject == cert.tbs_certificate.issuer && cert_signed_by(cert, c))
}

/// Status of `cert` in a DER revocation list, believed only when the issuer signed it.
fn crl_status(bytes: &[u8], cert: &Certificate, issuer: &Certificate) -> std::result::Result<Revocation, String> {
    let crl = x509_cert::crl::CertificateList::from_der(bytes).map_err(|_| "Not a revocation list".to_string())?;
    let tbs = crl.tbs_cert_list.to_der().map_err(|e| e.to_string())?;
    if crl.tbs_cert_list.issuer != issuer.tbs_certificate.subject || !rsa_signed(&crl.signature_algorithm.oid, &tbs, crl.signature.raw_bytes(), issuer) {
        return Err("The revocation list is not signed by the certificate's issuer".into());
    }
    let serial = &cert.tbs_certificate.serial_number;
    Ok(match crl.tbs_cert_list.revoked_certificates.iter().flatten().find(|r| r.serial_number == *serial) {
        Some(r) => Revocation::Revoked(human_time(&r.revocation_date)),
        None => Revocation::Good,
    })
}

/// Asks online: the issuer's OCSP responder first, then its revocation list. Returns
/// the status and the signed answer it came from.
fn fetch_revocation(cert: &Certificate, issuer: &Certificate) -> (Revocation, Option<Evidence>) {
    let (ocsp, urls) = (ocsp_urls(cert), crl_urls(cert));
    if ocsp.is_empty() && urls.is_empty() {
        return (Revocation::Unknown("The certificate names no revocation service (OCSP or revocation list)".into()), None);
    }
    let mut last_err = String::new();
    if let Some(id) = ocsp_cert_id(cert, issuer) {
        for url in ocsp.iter().filter(|u| u.starts_with("http://") || u.starts_with("https://")) {
            let body = ureq::post(url)
                .header("Content-Type", "application/ocsp-request")
                .send(&ocsp_request(&id)[..])
                .map_err(|e| e.to_string())
                .and_then(|mut r| r.body_mut().read_to_vec().map_err(|e| e.to_string()))
                .map_err(|e| format!("Could not reach {url}: {e}"));
            match body.and_then(|b| ocsp_status(&b, cert, issuer, true).map(|r| (r, b))) {
                Ok((r, b)) => return (r, Some(Evidence::Ocsp(b))),
                Err(e) => last_err = e,
            }
        }
    }
    for url in urls.iter().filter(|u| u.starts_with("http://") || u.starts_with("https://")) {
        let body = ureq::get(url).call().map_err(|e| e.to_string()).and_then(|mut r| r.body_mut().read_to_vec().map_err(|e| e.to_string()));
        match body.map_err(|e| format!("Could not download {url}: {e}")).and_then(|b| crl_status(&b, cert, issuer).map(|r| (r, b))) {
            Ok((r, b)) => return (r, Some(Evidence::Crl(b))),
            Err(e) => last_err = e,
        }
    }
    (Revocation::Unknown(if last_err.is_empty() { "No downloadable revocation list".into() } else { last_err }), None)
}

/// Checks the signer's certificate online: first with the issuer's OCSP responder,
/// then against the issuer's certificate revocation list (both named in the
/// certificate). `pool` holds candidate issuer certificates (DER): those embedded in
/// the signature and trusted ones.
pub fn check_revocation(cert_der: &[u8], pool: &[Vec<u8>]) -> Revocation {
    if let Err(e) = crate::net::allowed("checking revocation online") {
        return Revocation::Unknown(e.to_string());
    }
    let Ok(cert) = Certificate::from_der(cert_der) else { return Revocation::Unknown("Unreadable certificate".into()) };
    if ocsp_urls(&cert).is_empty() && crl_urls(&cert).is_empty() {
        return Revocation::Unknown("The certificate names no revocation service (OCSP or revocation list)".into());
    }
    let Some(issuer) = issuer_of(&cert, pool) else { return Revocation::Unknown("The issuer's certificate is not available to check revocation".into()) };
    fetch_revocation(&cert, &issuer).0
}

/// Streams listed under `key` in the document's /DSS (validation data), decoded.
fn dss_streams(doc: &Document, key: &[u8]) -> Vec<Vec<u8>> {
    let Some(dss) = doc.catalog().ok().and_then(|c| c.get(b"DSS").ok()).and_then(|o| deref(doc, o).as_dict().ok()) else { return vec![] };
    let Ok(Object::Array(items)) = dss.get(key).map(|o| deref(doc, o)) else { return vec![] };
    items
        .iter()
        .filter_map(|o| deref(doc, o).as_stream().ok())
        .map(|s| if s.dict.has(b"Filter") { s.decompressed_content().unwrap_or_else(|_| s.content.clone()) } else { s.content.clone() })
        .collect()
}

/// The revocation status recorded in the file's own validation data (an earlier
/// "Add validation data"), so a signature can be checked offline and after the
/// certificate expired. `None` when the file holds no answer for this certificate.
pub fn embedded_revocation(file: &[u8], cert_der: &[u8], pool: &[Vec<u8>]) -> Option<Revocation> {
    let doc = Document::load_mem(file).ok()?;
    let cert = Certificate::from_der(cert_der).ok()?;
    let mut pool = pool.to_vec();
    pool.extend(dss_streams(&doc, b"Certs"));
    let issuer = issuer_of(&cert, &pool)?;
    dss_streams(&doc, b"OCSPs")
        .iter()
        .find_map(|b| ocsp_status(b, &cert, &issuer, false).ok())
        .or_else(|| dss_streams(&doc, b"CRLs").iter().find_map(|b| crl_status(b, &cert, &issuer).ok()))
}

/// What [`add_validation_data`] embedded.
#[derive(Debug, Clone, Default)]
pub struct LtvReport {
    pub certificates: usize,
    pub ocsp: usize,
    pub crls: usize,
    /// Certificates whose status could not be fetched (with the reason) or that are revoked.
    pub problems: Vec<String>,
}

/// Adds long-term validation data (PAdES-LTV) as an incremental update: a /DSS
/// dictionary holding each signer's certificate chain and the OCSP answers or
/// revocation lists showing the certificates were not revoked. The signatures can then
/// be validated offline, and after the certificates expire. Earlier signatures stay valid.
/// `trusted` (DER) helps complete the chains.
// ponytail: no per-signature /VRI entries (optional in PAdES); readers search the DSS arrays.
pub fn add_validation_data(file: &[u8], trusted: &[Vec<u8>]) -> Result<(Vec<u8>, LtvReport)> {
    crate::net::allowed("fetching validation data")?;
    let statuses = verify_signatures_trusted(file, trusted);
    if statuses.is_empty() {
        return Err(bad("The document has no signatures"));
    }
    let mut report = LtvReport::default();
    let (mut certs, mut ocsps, mut crls): (Vec<Vec<u8>>, Vec<Vec<u8>>, Vec<Vec<u8>>) = (vec![], vec![], vec![]);
    for st in statuses.iter().filter(|s| !s.certificate.is_empty()) {
        let pool: Vec<Vec<u8>> = st.embedded.iter().chain(trusted).cloned().collect();
        let mut der = st.certificate.clone();
        // Walk up the chain: signer, intermediates, root.
        for _ in 0..8 {
            let Ok(cert) = Certificate::from_der(&der) else { break };
            if !certs.contains(&der) {
                certs.push(der.clone());
            }
            let name = common_name(&cert.tbs_certificate.subject);
            let Some(issuer) = issuer_of(&cert, &pool) else {
                report.problems.push(format!("{name}: the issuer's certificate is not available"));
                break;
            };
            if issuer == cert {
                break; // self-signed root: nothing above it to ask
            }
            match fetch_revocation(&cert, &issuer) {
                (Revocation::Revoked(d), ev) => {
                    report.problems.push(format!("{name}: revoked on {d}"));
                    ev.into_iter().for_each(|e| match e { Evidence::Ocsp(b) => ocsps.push(b), Evidence::Crl(b) => crls.push(b) });
                }
                (_, Some(Evidence::Ocsp(b))) => ocsps.push(b),
                (_, Some(Evidence::Crl(b))) => {
                    if !crls.contains(&b) {
                        crls.push(b);
                    }
                }
                (Revocation::Unknown(why), None) => report.problems.push(format!("{name}: {why}")),
                _ => {}
            }
            der = issuer.to_der().map_err(fail)?;
        }
    }
    let mut inc = lopdf::IncrementalDocument::load_from(std::io::Cursor::new(file))?;
    let prev = inc.get_prev_documents().clone();
    let root = prev.trailer.get(b"Root").and_then(Object::as_reference)?;
    // Keep what an earlier update already stored.
    let old = |key: &[u8]| -> Vec<Object> {
        prev.catalog().ok().and_then(|c| c.get(b"DSS").ok()).and_then(|o| deref(&prev, o).as_dict().ok()).and_then(|d| d.get(key).ok()).and_then(|o| deref(&prev, o).as_array().ok()).cloned().unwrap_or_default()
    };
    let mut add = |items: Vec<Vec<u8>>, key: &[u8]| -> Object {
        let mut list = old(key);
        for b in items {
            let mut st = Stream::new(Dictionary::new(), b);
            let _ = st.compress();
            list.push(Object::Reference(inc.new_document.add_object(st)));
        }
        Object::Array(list)
    };
    report.certificates = certs.len();
    report.ocsp = ocsps.len();
    report.crls = crls.len();
    let dss = Dictionary::from_iter(vec![("Certs", add(certs, b"Certs")), ("OCSPs", add(ocsps, b"OCSPs")), ("CRLs", add(crls, b"CRLs"))]);
    inc.opt_clone_object_to_new_document(root)?;
    inc.new_document.get_dictionary_mut(root)?.set("DSS", Object::Dictionary(dss));
    let mut out = Vec::new();
    inc.save_to(&mut out)?;
    Ok((out, report))
}

/// Root certificates trusted by Windows (current user and machine stores), DER.
pub fn windows_root_certificates() -> Vec<Vec<u8>> {
    if !cfg!(windows) {
        return vec![];
    }
    let mut cmd = std::process::Command::new("powershell");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        "Get-ChildItem Cert:\\CurrentUser\\Root, Cert:\\LocalMachine\\Root | ForEach-Object { [Convert]::ToBase64String($_.RawData) }",
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let Ok(out) = cmd.output() else { return vec![] };
    let mut certs: Vec<Vec<u8>> = String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| base64_decode(l.trim())).filter(|d| Certificate::from_der(d).is_ok()).collect();
    certs.sort();
    certs.dedup();
    certs
}

fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let bytes: Vec<u8> = s.bytes().filter(|b| *b != b'=').collect();
    if bytes.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for chunk in bytes.chunks(4) {
        let mut n = 0u32;
        for (i, c) in chunk.iter().enumerate() {
            n |= val(*c)? << (18 - 6 * i);
        }
        out.push((n >> 16) as u8);
        if chunk.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(n as u8);
        }
    }
    Some(out)
}

/// Walks from the signer's certificate up through `pool` and decides whether it
/// reaches a certificate in `trusted`. Returns (trusted, note).
fn chain_trust(signer: &Certificate, pool: &[Certificate], trusted: &[Vec<u8>]) -> (bool, String) {
    let is_trusted = |c: &Certificate| c.to_der().is_ok_and(|d| trusted.contains(&d));
    let trusted_certs: Vec<Certificate> = trusted.iter().filter_map(|d| Certificate::from_der(d).ok()).collect();
    let mut current = signer.clone();
    for _ in 0..8 {
        if is_trusted(&current) {
            return (true, format!("Chains to trusted certificate \"{}\"", common_name(&current.tbs_certificate.subject)));
        }
        let tbs = &current.tbs_certificate;
        if tbs.subject == tbs.issuer {
            return (false, "Self-signed and not in your trusted certificates".into());
        }
        let Some(issuer) = pool.iter().chain(trusted_certs.iter()).find(|c| c.tbs_certificate.subject == tbs.issuer).cloned() else {
            return (false, format!("Issuer \"{}\" is unknown", common_name(&tbs.issuer)));
        };
        if !cert_signed_by(&current, &issuer) {
            return (false, "The certificate chain does not verify".into());
        }
        current = issuer;
    }
    (false, "Certificate chain too long".into())
}

/// Whether `obj` (in `doc`) is a signature widget/field.
fn is_sig_field(doc: &Document, obj: &Object) -> bool {
    let Ok(d) = deref(doc, obj).as_dict() else { return false };
    let ft = d.get(b"FT").ok().or_else(|| {
        d.get(b"Parent").ok().and_then(|p| deref(doc, p).as_dict().ok()).and_then(|p| p.get(b"FT").ok())
    });
    ft.and_then(|f| f.as_name().ok()) == Some(b"Sig".as_slice())
}

/// Additions to an array, if it only grew; None if items were removed or changed.
fn added_items<'a>(old: &[Object], new: &'a [Object]) -> Option<Vec<&'a Object>> {
    old.iter().all(|o| new.contains(o)).then(|| new.iter().filter(|n| !old.contains(n)).collect())
}

/// Whether `obj` is a form field or widget other than a signature.
fn is_form_field(doc: &Document, obj: &Object) -> bool {
    let Ok(d) = deref(doc, obj).as_dict() else { return false };
    let has_ft = d.has(b"FT") || d.get(b"Parent").ok().and_then(|p| deref(doc, p).as_dict().ok()).is_some_and(|p| p.has(b"FT"));
    has_ft && !is_sig_field(doc, obj)
}

fn is_comment(doc: &Document, obj: &Object) -> bool {
    deref(doc, obj).as_dict().ok().is_some_and(|d| d.get(b"Type").and_then(Object::as_name).ok() != Some(b"Page".as_slice()) && d.has(b"Subtype") && d.has(b"Rect") && d.get(b"Subtype").and_then(Object::as_name).ok() != Some(b"Widget".as_slice()))
}

/// What the revisions after byte `end` changed, other than adding signatures
/// (a DocMDP-style check: new signature fields, widgets and form entries are allowed).
/// `level` is the certification level the changes are judged by: 2 also allows filling
/// in form fields, 3 also comments; 0 or 1 allow only signatures.
fn changes_after(file: &[u8], end: usize, level: u8) -> Vec<String> {
    let (Ok(old), Ok(new)) = (Document::load_mem(&file[..end.min(file.len())]), Document::load_mem(file)) else {
        return vec!["The earlier revision could not be read".into()];
    };
    let page_numbers: std::collections::HashMap<ObjectId, u32> = old.get_pages().into_iter().map(|(n, id)| (id, n)).collect();
    if old.get_pages().len() != new.get_pages().len() {
        return vec![format!("Pages changed from {} to {}", old.get_pages().len(), new.get_pages().len())];
    }
    let mut out = Vec::new();
    if old.trailer.get(b"Root").ok() != new.trailer.get(b"Root").ok() {
        out.push("The document catalog was replaced".into());
    }
    for (id, before) in &old.objects {
        let Some(after) = new.objects.get(id) else { continue };
        if before == after {
            continue;
        }
        let allowed = match (before, after) {
            (Object::Array(a), Object::Array(b)) => added_items(a, b).is_some_and(|add| add.iter().all(|o| is_sig_field(&new, o) || (level >= 3 && is_comment(&new, o)))),
            (Object::Dictionary(a), Object::Dictionary(b)) => {
                let keys: std::collections::BTreeSet<&[u8]> = a.iter().chain(b.iter()).map(|(k, _)| k.as_slice()).collect();
                let changed: Vec<&[u8]> = keys.into_iter().filter(|k| a.get(k).ok() != b.get(k).ok()).collect();
                let typ = a.get(b"Type").and_then(Object::as_name).unwrap_or(b"");
                let grew_with_sigs = |k: &[u8]| match (a.get(k).map(|o| deref(&old, o)), b.get(k).map(|o| deref(&new, o))) {
                    (Ok(Object::Array(x)), Ok(Object::Array(y))) => added_items(x, y).is_some_and(|add| add.iter().all(|o| is_sig_field(&new, o) || (level >= 3 && is_comment(&new, o)))),
                    (Err(_), Ok(Object::Array(y))) => y.iter().all(|o| is_sig_field(&new, o) || (level >= 3 && is_comment(&new, o))),
                    _ => a.get(k).ok() == b.get(k).ok() || matches!((a.get(k), b.get(k)), (Ok(Object::Reference(x)), Ok(Object::Reference(y))) if x == y),
                };
                if typ == b"Catalog" {
                    changed.iter().all(|k| matches!(*k, b"AcroForm" | b"DSS" | b"Perms"))
                } else if typ == b"Page" {
                    changed.iter().all(|k| *k == b"Annots" && grew_with_sigs(k))
                } else if a.has(b"Fields") {
                    changed.iter().all(|k| matches!(*k, b"SigFlags" | b"DR" | b"DA") || (*k == b"Fields" && grew_with_sigs(k)))
                } else if is_sig_field(&old, before) {
                    // Signing an empty signature field fills in its value and appearance.
                    changed.iter().all(|k| matches!(*k, b"V" | b"AP" | b"AS" | b"F"))
                } else if level >= 2 && is_form_field(&old, before) {
                    // Filling in a field: its value, check state and appearance.
                    changed.iter().all(|k| matches!(*k, b"V" | b"AP" | b"AS" | b"I"))
                } else { level >= 3 && is_comment(&old, before) }
            }
            _ => false,
        };
        if !allowed {
            let what = match before.as_dict().ok().and_then(|d| d.get(b"Type").and_then(Object::as_name).ok()) {
                Some(b"Page") => format!("page {}", page_numbers.get(id).copied().unwrap_or(0)),
                Some(t) => String::from_utf8_lossy(t).into_owned(),
                None if before.as_stream().is_ok() => "content stream".into(),
                None => "object".into(),
            };
            out.push(format!("{what} (object {}) was modified", id.0));
        }
    }
    out.sort();
    out.dedup();
    out.truncate(20);
    out
}

/// Length of a DER element from its header.
fn der_len(b: &[u8]) -> Option<usize> {
    let first = *b.get(1)?;
    if first < 0x80 {
        return Some(2 + first as usize);
    }
    let n = (first & 0x7F) as usize;
    let len = b.get(2..2 + n)?.iter().fold(0usize, |a, x| a << 8 | *x as usize);
    Some(2 + n + len)
}

/// Validates every signature in a PDF file's bytes (no trusted certificates).
/// The document exactly as it was signed (Acrobat's "View Signed Version").
pub fn signed_version<'a>(file: &'a [u8], st: &SignatureStatus) -> Option<&'a [u8]> {
    (st.signed_end > 0 && st.signed_end <= file.len()).then(|| &file[..st.signed_end])
}

/// Removes every signature value, leaving empty signature fields to sign again (Acrobat's
/// "Clear All Signature Fields"). The file is then no longer signed. Returns how many.
pub fn clear_signatures(doc: &mut Document) -> Result<usize> {
    let mut n = 0;
    for f in crate::forms::list_fields(doc).into_iter().filter(|f| f.kind == crate::forms::FieldKind::Signature) {
        let Ok(d) = doc.get_dictionary_mut(f.id) else { continue };
        let Some(v) = d.remove(b"V") else { continue };
        // The signature dictionary itself goes too (saving would keep it otherwise).
        if let Object::Reference(r) = v {
            doc.objects.remove(&r);
        }
        n += 1;
        // An empty appearance in place of the drawn signature.
        let blank = doc.add_object(lopdf::Stream::new(lopdf::dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 1.into(), 1.into()] }, Vec::new()));
        let widgets: Vec<ObjectId> = match doc.get_dictionary(f.id)?.get(b"Kids") {
            Ok(Object::Array(k)) if !k.is_empty() => k.iter().filter_map(|o| o.as_reference().ok()).collect(),
            _ => vec![f.id],
        };
        for w in widgets {
            if let Ok(wd) = doc.get_dictionary_mut(w) {
                wd.set("AP", lopdf::dictionary! { "N" => blank });
            }
        }
    }
    // Certification and its permissions go with the signatures.
    if n > 0 {
        let cat = doc.catalog_mut()?;
        cat.remove(b"Perms");
        if let Ok(Object::Dictionary(af)) = cat.get_mut(b"AcroForm") {
            af.remove(b"SigFlags");
        }
    }
    Ok(n)
}

pub fn verify_signatures(file: &[u8]) -> Vec<SignatureStatus> {
    verify_signatures_trusted(file, &[])
}

/// Validates every signature, treating `trusted` (DER certificates) as trust anchors.
pub fn verify_signatures_trusted(file: &[u8], trusted: &[Vec<u8>]) -> Vec<SignatureStatus> {
    let Ok(doc) = Document::load_mem(file) else { return vec![] };
    let mut out = Vec::new();
    for obj in doc.objects.values() {
        let Ok(d) = obj.as_dict() else { continue };
        let (Ok(br), Ok(Object::String(contents, _))) = (d.get(b"ByteRange").map(|o| deref(&doc, o)), d.get(b"Contents").map(|o| deref(&doc, o))) else {
            continue;
        };
        let text = |k: &[u8]| match d.get(k).map(|o| deref(&doc, o)) {
            Ok(Object::String(s, _)) => decode_text_string(s),
            _ => String::new(),
        };
        let mut st = SignatureStatus {
            signer: text(b"Name"),
            date: text(b"M"),
            reason: text(b"Reason"),
            valid: false,
            covers_whole_file: false,
            self_signed: false,
            timestamp: None,
            later_signed: false,
            certification: d.get(b"Reference").map(|o| deref(&doc, o)).and_then(Object::as_array).ok().and_then(|refs| {
                refs.iter().filter_map(|r| deref(&doc, r).as_dict().ok()).find(|r| r.get(b"TransformMethod").and_then(Object::as_name).ok() == Some(b"DocMDP".as_slice())).map(|r| {
                    r.get(b"TransformParams").map(|o| deref(&doc, o)).and_then(Object::as_dict).ok().and_then(|t| t.get(b"P").and_then(Object::as_i64).ok()).unwrap_or(2).clamp(1, 3) as u8
                })
            }),
            validation_added: false,
            changes_after: vec![],
            trusted: false,
            trust_note: String::new(),
            expired: false,
            certificate: vec![],
            embedded: vec![],
            problem: None,
            signed_end: 0,
        };
        let r: Vec<usize> = br.as_array().map(|a| a.iter().map(|v| v.as_i64().unwrap_or(-1).max(0) as usize).collect()).unwrap_or_default();
        match check(file, &r, contents, &mut st, trusted) {
            Ok(()) => {}
            Err(p) => st.problem = Some(p),
        }
        let end = r.get(2).zip(r.get(3)).map(|(a, b)| a + b).unwrap_or(0);
        st.signed_end = end.min(file.len());
        out.push((end, st));
    }
    // Earliest signature first; mark those followed by a later signature.
    out.sort_by_key(|(end, _)| *end);
    let ends: Vec<usize> = out.iter().map(|(e, _)| *e).collect();
    out.into_iter()
        .map(|(end, mut st)| {
            st.later_signed = ends.iter().any(|e| *e > end);
            if st.valid && !st.covers_whole_file {
                st.changes_after = changes_after(file, end, st.certification.unwrap_or(0));
                let dss = |d: &Document| d.catalog().ok().and_then(|c| c.get(b"DSS").ok()).map(|o| deref(d, o).clone());
                st.validation_added = Document::load_mem(&file[..end.min(file.len())]).ok().and_then(|old| dss(&old)) != dss(&doc) && dss(&doc).is_some();
            }
            st
        })
        .collect()
}

fn check(file: &[u8], r: &[usize], contents: &[u8], st: &mut SignatureStatus, trusted: &[Vec<u8>]) -> std::result::Result<(), String> {
    if r.len() != 4 || r[0] + r[1] > file.len() || r[2] + r[3] > file.len() {
        return Err("Malformed byte range".into());
    }
    st.covers_whole_file = r[0] == 0 && r[2] + r[3] == file.len();
    let len = der_len(contents).ok_or("Empty signature")?;
    let ci = ContentInfo::from_der(contents.get(..len).ok_or("Truncated signature")?).map_err(|e| format!("Unreadable signature: {e}"))?;
    let sd: SignedData = ci.content.decode_as().map_err(|e| format!("Unreadable signature: {e}"))?;
    let si = sd.signer_infos.0.iter().next().ok_or("No signer in the signature")?;
    let cert = sd
        .certificates
        .as_ref()
        .and_then(|c| {
            c.0.iter().find_map(|c| match c {
                CertificateChoices::Certificate(cert) => match &si.sid {
                    SignerIdentifier::IssuerAndSerialNumber(ias) if ias.serial_number == cert.tbs_certificate.serial_number => Some(cert.clone()),
                    _ => None,
                },
                _ => None,
            })
        })
        .or_else(|| {
            sd.certificates.as_ref()?.0.iter().find_map(|c| match c {
                CertificateChoices::Certificate(cert) => Some(cert.clone()),
                _ => None,
            })
        })
        .ok_or("The signer's certificate is not embedded")?;
    if st.signer.is_empty() {
        st.signer = common_name(&cert.tbs_certificate.subject);
    }
    st.self_signed = cert.tbs_certificate.subject == cert.tbs_certificate.issuer;
    st.certificate = cert.to_der().unwrap_or_default();
    let pool: Vec<Certificate> = sd
        .certificates
        .as_ref()
        .map(|c| {
            c.0.iter()
                .filter_map(|c| match c {
                    CertificateChoices::Certificate(x) => Some(x.clone()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    (st.trusted, st.trust_note) = chain_trust(&cert, &pool, trusted);
    st.embedded = pool.iter().filter_map(|c| c.to_der().ok()).filter(|d| *d != st.certificate).collect();
    // Validity at signing time (the signed signing-time attribute).
    let signing_time = si
        .signed_attrs
        .as_ref()
        .and_then(|a| a.iter().find(|a| a.oid.to_string() == "1.2.840.113549.1.9.5"))
        .and_then(|a| a.values.iter().next())
        .and_then(|v| v.to_der().ok())
        .and_then(|d| x509_cert::time::Time::from_der(&d).ok())
        .map(|t| t.to_unix_duration());
    if let Some(t) = signing_time {
        let v = &cert.tbs_certificate.validity;
        st.expired = t < v.not_before.to_unix_duration() || t > v.not_after.to_unix_duration();
    }

    let signed = [&file[r[0]..r[0] + r[1]], &file[r[2]..r[2] + r[3]]];
    let oid = si.digest_alg.oid;
    let digest: Vec<u8> = if oid == const_oid::db::rfc5912::ID_SHA_256 {
        signed.iter().fold(Sha256::new(), |h, p| h.chain_update(p)).finalize().to_vec()
    } else if oid == const_oid::db::rfc5912::ID_SHA_384 {
        signed.iter().fold(Sha384::new(), |h, p| h.chain_update(p)).finalize().to_vec()
    } else if oid == const_oid::db::rfc5912::ID_SHA_512 {
        signed.iter().fold(Sha512::new(), |h, p| h.chain_update(p)).finalize().to_vec()
    } else {
        return Err(format!("Unsupported digest algorithm {oid}"));
    };
    // A document timestamp: the token's TSTInfo holds the file's digest; what the TSA
    // signed is the TSTInfo itself.
    let tst_oid = const_oid::ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.16.1.4");
    let digest = if sd.encap_content_info.econtent_type == tst_oid {
        let tst = sd.encap_content_info.econtent.as_ref().and_then(|e| e.decode_as::<der::asn1::OctetString>().ok()).ok_or("Empty timestamp")?;
        let tst = tst.as_bytes();
        // The imprint uses the algorithm asked for (SHA-256), whatever the TSA signs with.
        let imprint = signed.iter().fold(Sha256::new(), |h, p| h.chain_update(p)).finalize();
        if !tst.windows(imprint.len()).any(|w| w == imprint.as_slice()) && !tst.windows(digest.len()).any(|w| w == digest.as_slice()) {
            return Err("The document was changed after it was timestamped".into());
        }
        if let Some(i) = tst.iter().position(|b| *b == 0x18) {
            let len = tst.get(i + 1).copied().unwrap_or(0) as usize;
            if let Some(t) = tst.get(i + 2..i + 2 + len).and_then(|t| std::str::from_utf8(t).ok()).filter(|t| t.len() >= 14) {
                st.timestamp = Some(format!("{}-{}-{} {}:{}:{} UTC", &t[0..4], &t[4..6], &t[6..8], &t[8..10], &t[10..12], &t[12..14]));
            }
        }
        st.signer = format!("Document timestamp by {}", st.signer);
        if oid == const_oid::db::rfc5912::ID_SHA_384 {
            Sha384::digest(tst).to_vec()
        } else if oid == const_oid::db::rfc5912::ID_SHA_512 {
            Sha512::digest(tst).to_vec()
        } else {
            Sha256::digest(tst).to_vec()
        }
    } else {
        digest
    };
    let attrs = si.signed_attrs.as_ref().ok_or("Signature without signed attributes is not supported")?;
    let md = attrs
        .iter()
        .find(|a| a.oid == const_oid::db::rfc5911::ID_MESSAGE_DIGEST)
        .and_then(|a| a.values.iter().next())
        .and_then(|v| v.decode_as::<der::asn1::OctetString>().ok())
        .ok_or("No message digest in the signature")?;
    if md.as_bytes() != digest.as_slice() {
        return Err("The document was changed after it was signed".into());
    }
    let spki_der = cert.tbs_certificate.subject_public_key_info.to_der().map_err(|e| e.to_string())?;
    let data = attrs.to_der().map_err(|e| e.to_string())?;
    let ok = match RsaPublicKey::from_public_key_der(&spki_der) {
        Ok(pk) => {
            let sig = rsa::pkcs1v15::Signature::try_from(si.signature.as_bytes()).map_err(|e| e.to_string())?;
            if oid == const_oid::db::rfc5912::ID_SHA_256 {
                VerifyingKey::<Sha256>::new(pk).verify(&data, &sig).is_ok()
            } else if oid == const_oid::db::rfc5912::ID_SHA_384 {
                VerifyingKey::<Sha384>::new(pk).verify(&data, &sig).is_ok()
            } else {
                VerifyingKey::<Sha512>::new(pk).verify(&data, &sig).is_ok()
            }
        }
        // Elliptic-curve keys (timestamp authorities and newer IDs often use them).
        Err(_) => ecdsa_verify(&spki_der, &data, si.signature.as_bytes(), &oid).ok_or("Only RSA and ECDSA (P-256, P-384) signatures can be checked")?,
    };
    if !ok {
        return Err("The signature does not match the signer's certificate".into());
    }
    st.valid = true;
    if let Some(token) = si.unsigned_attrs.as_ref().and_then(|u| u.iter().find(|a| a.oid == TIMESTAMP_TOKEN)).and_then(|a| a.values.iter().next()) {
        st.timestamp = timestamp_time(token, si.signature.as_bytes());
    }
    Ok(())
}

/// ECDSA (P-256 or P-384) verification of `data` hashed with `oid`; None if the key is
/// neither curve.
fn ecdsa_verify(spki_der: &[u8], data: &[u8], sig_der: &[u8], oid: &const_oid::ObjectIdentifier) -> Option<bool> {
    use p256::ecdsa::signature::hazmat::PrehashVerifier;
    let hash: Vec<u8> = if *oid == const_oid::db::rfc5912::ID_SHA_384 {
        Sha384::digest(data).to_vec()
    } else if *oid == const_oid::db::rfc5912::ID_SHA_512 {
        Sha512::digest(data).to_vec()
    } else {
        Sha256::digest(data).to_vec()
    };
    if let Ok(k) = p256::ecdsa::VerifyingKey::from_public_key_der(spki_der) {
        let sig = p256::ecdsa::Signature::from_der(sig_der).ok()?;
        return Some(k.verify_prehash(&hash, &sig).is_ok());
    }
    if let Ok(k) = p384::ecdsa::VerifyingKey::from_public_key_der(spki_der) {
        let sig = p384::ecdsa::Signature::from_der(sig_der).ok()?;
        return Some(k.verify_prehash(&hash, &sig).is_ok());
    }
    None
}

/// The time in a timestamp token, if the token is for this signature value.
fn timestamp_time(token: &der::Any, signature: &[u8]) -> Option<String> {
    let ci: ContentInfo = token.decode_as().ok()?;
    let sd: SignedData = ci.content.decode_as().ok()?;
    let tst = sd.encap_content_info.econtent?.decode_as::<der::asn1::OctetString>().ok()?;
    let tst = tst.as_bytes();
    // TSTInfo holds the digest of the signature value it timestamps.
    let digest = Sha256::digest(signature);
    if !tst.windows(digest.len()).any(|w| w == digest.as_slice()) {
        return None;
    }
    // genTime is the first GeneralizedTime (tag 0x18) in TSTInfo: YYYYMMDDhhmmss[.f]Z
    let i = tst.iter().position(|b| *b == 0x18)?;
    let len = *tst.get(i + 1)? as usize;
    let t = std::str::from_utf8(tst.get(i + 2..i + 2 + len)?).ok()?;
    (t.len() >= 14).then(|| format!("{}-{}-{} {}:{}:{} UTC", &t[0..4], &t[4..6], &t[6..8], &t[8..10], &t[10..12], &t[12..14]))
}

/// The subject (e.g. "CN=Kishan Tiwari") of a DER certificate.
pub fn certificate_subject(der: &[u8]) -> Option<String> {
    Certificate::from_der(der).ok().map(|c| c.tbs_certificate.subject.to_string())
}

/// A certificate file (DER or PEM) as DER, if it is a certificate.
pub fn certificate_der(file: &[u8]) -> Option<Vec<u8>> {
    use der::DecodePem;
    if file.starts_with(b"-----BEGIN") {
        Certificate::from_pem(file).ok()?.to_der().ok()
    } else {
        Certificate::from_der(file).ok().map(|_| file.to_vec())
    }
}

/// Public-key fingerprint shown to users so they can compare IDs out of band.
pub fn fingerprint(cert: &Certificate) -> String {
    let der = cert.to_der().unwrap_or_default();
    Sha256::digest(&der)[..8].iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
}

impl DigitalId {
    /// Unwraps a key that was RSA-encrypted (PKCS #1 v1.5) for this ID's certificate.
    pub(crate) fn decrypt_key(&self, wrapped: &[u8]) -> Option<Vec<u8>> {
        self.rsa().ok()?.decrypt(rsa::Pkcs1v15Encrypt, wrapped).ok()
    }

    pub fn fingerprint(&self) -> String {
        fingerprint(&self.certificate)
    }

    /// The public certificate (DER), for others' trusted lists.
    pub fn certificate_der(&self) -> Vec<u8> {
        self.certificate.to_der().unwrap_or_default()
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_verify_and_detect_tampering() {
        let id = DigitalId::create("Kishan Tiwari", "kishantiwari@iitkgp.ac.in", "IIT Kharagpur").unwrap();
        assert_eq!(id.name(), "Kishan Tiwari");
        // The ID survives a save/load round trip, and only with its password.
        let pem = id.to_pem("olivine-123").unwrap();
        assert!(DigitalId::from_pem(&pem, "wrong-pass").is_err());
        let id = DigitalId::from_pem(&pem, "olivine-123").unwrap();

        let doc = crate::pages::blank_document(300.0, 300.0);
        let opts = SignOptions { field: None, page: 1, rect: Some([20.0, 20.0, 220.0, 70.0]), reason: "Approved".into(), location: "Kharagpur".into(), certify: None };
        let signed = sign_document(&doc, &id, &opts, None).unwrap();
        let st = verify_signatures(&signed);
        assert_eq!(st.len(), 1);
        assert!(st[0].valid && st[0].covers_whole_file && st[0].self_signed, "{:?}", st[0]);
        assert_eq!((st[0].signer.as_str(), st[0].reason.as_str()), ("Kishan Tiwari", "Approved"));

        // The visible appearance renders.
        let img = crate::render::RenderSnapshot::from_bytes(signed.clone()).unwrap().render_page(1, 1.0).unwrap();
        assert!(img.rgba.chunks(4).filter(|p| p[2] as i32 > p[0] as i32 + 40).count() > 50, "signature box not drawn");

        // Flip one byte inside the signed range: the signature must fail.
        let mut tampered = signed.clone();
        let at = tampered.windows(7).position(|w| w == b"/Type /").unwrap_or(20) + 1;
        tampered[at] ^= 0x01;
        let st = verify_signatures(&tampered);
        assert!(st.iter().all(|s| !s.valid), "{st:?}");

        // Appending data after signing is reported.
        let mut appended = signed;
        appended.extend_from_slice(b"\n% appended\n");
        let st = verify_signatures(&appended);
        assert!(st[0].valid && !st[0].covers_whole_file && !st[0].ok());
    }

    #[test]
    #[ignore = "online: asks freetsa.org for a timestamp"]
    fn document_timestamp_from_a_real_tsa() {
        let mut file = Vec::new();
        crate::pages::blank_document(200.0, 200.0).save_to(&mut file).unwrap();
        let stamped = timestamp_document(&file, "https://freetsa.org/tsr").unwrap();
        let st = verify_signatures(&stamped);
        assert_eq!(st.len(), 1);
        assert!(st[0].valid, "{st:?}");
        assert!(st[0].signer.starts_with("Document timestamp by"), "{}", st[0].signer);
        assert!(st[0].timestamp.is_some());
        // Changing a byte inside the covered range breaks it.
        let mut bad_copy = stamped.clone();
        bad_copy[20] ^= 1;
        assert!(!verify_signatures(&bad_copy).first().is_some_and(|s| s.valid));
    }

    #[test]
    #[ignore = "uses a digital ID from the Windows personal store"]
    fn signing_with_a_windows_store_id() {
        let ids = crate::winstore::list_store_ids().unwrap();
        let Some(id) = ids.iter().find(|i| i.name == "Kishan Tiwari") else { return };
        let id = DigitalId::from_windows_store(&id.der, true).unwrap();
        let mut file = Vec::new();
        crate::pages::blank_document(200.0, 200.0).save_to(&mut file).unwrap();
        let opts = SignOptions { field: None, page: 1, rect: None, reason: String::new(), location: String::new(), certify: None };
        let signed = sign_incremental(&file, &id, &opts, None).unwrap();
        let st = verify_signatures(&signed);
        assert!(st[0].valid, "{st:?}");
        assert!(id.to_pkcs12("x").is_err(), "store keys cannot be exported");
    }

    #[test]
    fn signing_into_a_prepared_signature_field() {
        let author = DigitalId::create("Kishan Tiwari", "", "").unwrap();
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        crate::forms::add_signature_field(&mut doc, 1, (0.1, 0.7), (0.6, 0.85), "Examiner").unwrap();
        let f = crate::forms::list_fields(&doc).remove(0);
        assert_eq!((f.kind, f.name.as_str()), (crate::forms::FieldKind::Signature, "Examiner"));
        let mut file = Vec::new();
        doc.save_to(&mut file).unwrap();
        let opts = SignOptions { page: 1, rect: None, reason: "Thesis approved".into(), location: String::new(), certify: None, field: Some("Examiner".into()) };
        let signed = sign_incremental(&file, &author, &opts, None).unwrap();
        let st = verify_signatures(&signed);
        assert_eq!(st.len(), 1);
        assert!(st[0].ok(), "{st:?}");
        let back = Document::load_mem(&signed).unwrap();
        let fields = crate::forms::list_fields(&back);
        assert_eq!(fields.len(), 1, "the prepared field is used, not a new one");
        assert!(back.get_dictionary(fields[0].id).unwrap().has(b"V"));
        assert!(sign_incremental(&signed, &author, &opts, None).is_err(), "already signed");
    }

    #[test]
    fn co_signing_keeps_the_first_signature_valid() {
        let alice = DigitalId::create("Alice", "", "").unwrap();
        let bob = DigitalId::create("Bob", "", "").unwrap();
        let doc = crate::pages::blank_document(300.0, 300.0);
        let first = sign_document(&doc, &alice, &SignOptions { field: None, page: 1, rect: Some([10.0, 10.0, 140.0, 50.0]), reason: String::new(), location: String::new(), certify: None }, None).unwrap();
        let both = sign_incremental(&first, &bob, &SignOptions { field: None, page: 1, rect: Some([150.0, 10.0, 290.0, 50.0]), reason: String::new(), location: String::new(), certify: None }, None).unwrap();
        assert!(both.starts_with(&first), "earlier revision was rewritten");
        let st = verify_signatures(&both);
        assert_eq!(st.iter().map(|s| s.signer.as_str()).collect::<Vec<_>>(), ["Alice", "Bob"]);
        assert!(st.iter().all(|s| s.ok()), "{st:?}");
        assert!(st[0].later_signed && !st[0].covers_whole_file && st[1].covers_whole_file);
        assert_eq!(crate::forms::list_fields(&Document::load_mem(&both).unwrap()).len(), 2);
        // Alice's signed version is the file as she signed it.
        assert_eq!(signed_version(&both, &st[0]).unwrap(), &first[..]);
        let mut d = Document::load_mem(&both).unwrap();
        assert_eq!(clear_signatures(&mut d).unwrap(), 2);
        let mut out = Vec::new();
        d.save_to(&mut out).unwrap();
        assert!(verify_signatures(&out).is_empty());
        assert_eq!(crate::forms::list_fields(&d).iter().filter(|f| f.kind == crate::forms::FieldKind::Signature).count(), 2);
    }

    #[test]
    fn trust_chains_and_changes_after_signing() {
        let ca = DigitalId::create("Meteorite Lab CA", "", "").unwrap();
        let member = ca.issue("Kishan Tiwari", None).unwrap();
        let doc = crate::pages::blank_document(200.0, 200.0);
        let o = SignOptions { field: None, page: 1, rect: None, reason: String::new(), location: String::new(), certify: None };
        let signed = sign_document(&doc, &member, &o, None).unwrap();
        let untrusted = verify_signatures(&signed);
        assert!(untrusted[0].ok() && !untrusted[0].trusted, "{:?}", untrusted[0]);
        let ca_der = ca.certificate.to_der().unwrap();
        let st = verify_signatures_trusted(&signed, &[ca_der.clone()]);
        assert!(st[0].trusted, "{:?}", st[0].trust_note);
        // A different "CA" with the same name must not be accepted.
        let impostor = DigitalId::create("Meteorite Lab CA", "", "").unwrap();
        assert!(!verify_signatures_trusted(&signed, &[impostor.certificate.to_der().unwrap()])[0].trusted);

        // Co-signing only adds a signature: allowed.
        let both = sign_incremental(&signed, &ca, &o, None).unwrap();
        let st = verify_signatures(&both);
        assert!(st[0].ok() && st[0].changes_after.is_empty(), "{:?}", st[0].changes_after);

        // An incremental update that changes the page content is caught.
        let mut inc = lopdf::IncrementalDocument::load_from(std::io::Cursor::new(&signed[..])).unwrap();
        let page = inc.get_prev_documents().get_pages()[&1];
        inc.opt_clone_object_to_new_document(page).unwrap();
        let c = inc.new_document.add_object(Stream::new(Dictionary::new(), b"BT /F1 12 Tf 10 10 Td (forged) Tj ET".to_vec()));
        inc.new_document.get_dictionary_mut(page).unwrap().set("Contents", Object::Reference(c));
        let mut forged = Vec::new();
        inc.save_to(&mut forged).unwrap();
        let st = verify_signatures(&forged);
        assert!(st[0].valid && !st[0].ok(), "{:?}", st[0]);
        assert!(st[0].changes_after.iter().any(|c| c.contains("page 1")), "{:?}", st[0].changes_after);
    }


    /// Appends an incremental update made by `f` (which gets the previous revision and
    /// the new one) and returns the whole file.
    fn update(file: &[u8], f: impl FnOnce(&Document, &mut Document)) -> Vec<u8> {
        let mut inc = lopdf::IncrementalDocument::load_from(std::io::Cursor::new(file)).unwrap();
        let prev = inc.get_prev_documents().clone();
        f(&prev, &mut inc.new_document);
        let mut out = Vec::new();
        inc.save_to(&mut out).unwrap();
        out
    }

    #[test]
    fn certification_levels_decide_which_later_changes_are_allowed() {
        let author = DigitalId::create("Thesis Author", "", "").unwrap();
        let reviewer = DigitalId::create("Reviewer", "", "").unwrap();
        let mut doc = crate::pages::blank_document(300.0, 300.0);
        crate::forms::add_field(&mut doc, 1, (0.1, 0.1), (0.5, 0.2), crate::forms::NewField::Text, "Name").unwrap();
        let certify = |p| SignOptions { field: None, page: 1, rect: None, reason: "Final version".into(), location: String::new(), certify: Some(p) };
        let plain = SignOptions { field: None, page: 1, rect: None, reason: String::new(), location: String::new(), certify: None };

        // Filling in the field after certifying.
        let fill = |file: &[u8]| {
            update(file, |prev, new| {
                let (id, _) = prev.objects.iter().find(|(_, o)| o.as_dict().ok().and_then(|d| d.get(b"T").ok()).and_then(|t| t.as_str().ok()) == Some(b"Name".as_slice())).unwrap();
                let mut d = prev.get_dictionary(*id).unwrap().clone();
                d.set("V", Object::string_literal("Kishan"));
                new.objects.insert(*id, Object::Dictionary(d));
            })
        };
        // Adding a comment after certifying.
        let comment = |file: &[u8]| {
            update(file, |prev, new| {
                let page = prev.get_pages()[&1];
                let mut pd = prev.get_dictionary(page).unwrap().clone();
                let note = new.add_object(Dictionary::from_iter(vec![("Type", Object::Name(b"Annot".to_vec())), ("Subtype", Object::Name(b"Text".to_vec())), ("Rect", Object::Array(vec![10.into(), 10.into(), 30.into(), 30.into()])), ("Contents", Object::string_literal("typo"))]));
                let mut annots = match pd.get(b"Annots").map(|o| deref(prev, o)) {
                    Ok(Object::Array(a)) => a.clone(),
                    _ => vec![],
                };
                annots.push(Object::Reference(note));
                pd.set("Annots", Object::Array(annots));
                new.objects.insert(page, Object::Dictionary(pd));
            })
        };

        for p in 1..=3u8 {
            let certified = sign_document(&doc, &author, &certify(p), None).unwrap();
            let st = verify_signatures(&certified);
            assert_eq!(st[0].certification, Some(p));
            assert!(st[0].ok());
            assert_eq!(certification_level(&Document::load_mem(&certified).unwrap()), Some(p));

            let filled = verify_signatures(&fill(&certified));
            assert_eq!(filled[0].ok(), p >= 2, "level {p}, form filled: {:?}", filled[0].changes_after);
            let commented = verify_signatures(&comment(&certified));
            assert_eq!(commented[0].ok(), p >= 3, "level {p}, commented: {:?}", commented[0].changes_after);

            // A reviewer's approval signature after certifying: refused at level 1.
            let cosigned = sign_incremental(&certified, &reviewer, &plain, None);
            if p == 1 {
                assert!(cosigned.is_err());
            } else {
                let st = verify_signatures(&cosigned.unwrap());
                assert!(st[0].ok() && st[1].ok(), "{:?}", st[0].changes_after);
            }
        }
        // Only an unsigned document can be certified.
        let signed = sign_document(&doc, &reviewer, &plain, None).unwrap();
        assert!(sign_incremental(&signed, &author, &certify(2), None).is_err());
    }
    /// A local HTTP server answering every request with the current `body`.
    fn serve() -> (String, std::sync::Arc<std::sync::Mutex<Vec<u8>>>) {
        let body = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/ca.crl", listener.local_addr().unwrap());
        let shared = body.clone();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                use std::io::{Read, Write};
                // Read the whole request (headers and any POST body) before answering.
                let mut req = Vec::new();
                let mut buf = [0u8; 2048];
                while let Ok(n) = stream.read(&mut buf) {
                    req.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&req).to_ascii_lowercase();
                    let Some(end) = text.find("\r\n\r\n") else {
                        if n == 0 { break } else { continue }
                    };
                    let len = text.split("content-length:").nth(1).and_then(|v| v.lines().next()?.trim().parse::<usize>().ok()).unwrap_or(0);
                    if n == 0 || req.len() >= end + 4 + len {
                        break;
                    }
                }
                let b = shared.lock().unwrap().clone();
                let head = ["HTTP/1.1 200 OK", "Content-Type: application/pkix-crl", &format!("Content-Length: {}", b.len()), "Connection: close", "", ""].join("\r\n");
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&b);
            }
        });
        (url, body)
    }

    fn crl(ca: &DigitalId, revoked: &[&SerialNumber]) -> Vec<u8> {
        use rsa::signature::{SignatureEncoding, Signer};
        use x509_cert::crl::{CertificateList, RevokedCert, TbsCertList};
        let now = x509_cert::time::Time::UtcTime(der::asn1::UtcTime::from_unix_duration(SystemTime::now().duration_since(UNIX_EPOCH).unwrap()).unwrap());
        let alg = AlgorithmIdentifierOwned { oid: "1.2.840.113549.1.1.11".parse().unwrap(), parameters: Some(der::Any::null()) };
        let tbs = TbsCertList {
            version: x509_cert::Version::V2,
            signature: alg.clone(),
            issuer: ca.certificate.tbs_certificate.subject.clone(),
            this_update: now,
            next_update: None,
            revoked_certificates: (!revoked.is_empty()).then(|| revoked.iter().map(|s| RevokedCert { serial_number: (*s).clone(), revocation_date: now, crl_entry_extensions: None }).collect()),
            crl_extensions: None,
        };
        let sig = SigningKey::<Sha256>::new(ca.rsa().unwrap().clone()).sign(&tbs.to_der().unwrap()).to_vec();
        CertificateList { tbs_cert_list: tbs, signature_algorithm: alg, signature: der::asn1::BitString::from_bytes(&sig).unwrap() }.to_der().unwrap()
    }

    #[test]
    fn revocation_lists_are_checked() {
        let ca = DigitalId::create("Lab CA", "", "").unwrap();
        let pool = vec![ca.certificate.to_der().unwrap()];
        let (url, body) = serve();
        let alice = ca.issue("Alice", Some(&url)).unwrap();
        let bob = ca.issue("Bob", Some(&url)).unwrap();
        // The list names Bob only.
        *body.lock().unwrap() = crl(&ca, &[&bob.certificate.tbs_certificate.serial_number]);
        assert_eq!(check_revocation(&alice.certificate.to_der().unwrap(), &pool), Revocation::Good);
        assert!(matches!(check_revocation(&bob.certificate.to_der().unwrap(), &pool), Revocation::Revoked(_)));
        // A list signed by an impostor with the same name is not believed.
        let mallory = DigitalId::create("Lab CA", "", "").unwrap();
        *body.lock().unwrap() = crl(&mallory, &[]);
        assert!(matches!(check_revocation(&bob.certificate.to_der().unwrap(), &pool), Revocation::Unknown(_)));
        // No distribution point: undecided.
        assert!(matches!(check_revocation(&ca.certificate.to_der().unwrap(), &[]), Revocation::Unknown(_)));
        assert_eq!(base64_decode("aGk="), Some(b"hi".to_vec()));
    }

    /// A BasicOCSPResponse for `leaf` (status element given), signed by `signer`.
    fn ocsp_response(signer: &DigitalId, leaf: &DigitalId, issuer: &DigitalId, status: Vec<u8>) -> Vec<u8> {
        ocsp_response_at(signer, leaf, issuer, status, 0, Some(86_400))
    }

    /// As [`ocsp_response`], with thisUpdate `age` seconds ago and nextUpdate `next` seconds after it.
    fn ocsp_response_at(signer: &DigitalId, leaf: &DigitalId, issuer: &DigitalId, status: Vec<u8>, age: u64, next: Option<u64>) -> Vec<u8> {
        use rsa::signature::{SignatureEncoding, Signer};
        let at = |secs: u64| der::asn1::GeneralizedTime::from_unix_duration(Duration::from_secs(secs)).unwrap().to_der().unwrap();
        let this = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() - age;
        let id = ocsp_cert_id(&leaf.certificate, &issuer.certificate).unwrap();
        let mut single = [id, status, at(this)].concat();
        if let Some(n) = next {
            single.extend(tlv(0xA0, &at(this + n)));
        }
        let single = tlv(0x30, &single);
        let tbs = tlv(0x30, &[tlv(0xA2, &tlv(0x04, &[1u8; 20])), at(this), tlv(0x30, &single)].concat());
        let sig = SigningKey::<Sha256>::new(signer.rsa().unwrap().clone()).sign(&tbs).to_vec();
        let alg = tlv(0x30, &[tlv(0x06, &[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x01, 0x0B]), vec![0x05, 0x00]].concat());
        let basic = tlv(0x30, &[tbs, alg, tlv(0x03, &[&[0u8][..], &sig].concat())].concat());
        let kind = tlv(0x06, &[0x2B, 0x06, 0x01, 0x05, 0x05, 0x07, 0x30, 0x01, 0x01]);
        tlv(0x30, &[tlv(0x0A, &[0]), tlv(0xA0, &tlv(0x30, &[kind, tlv(0x04, &basic)].concat()))].concat())
    }

    #[test]
    fn ocsp_answers_are_checked() {
        let ca = DigitalId::create("Lab CA", "", "").unwrap();
        let pool = vec![ca.certificate.to_der().unwrap()];
        let (url, body) = serve();
        let alice = ca.issue_with("Alice", None, Some(&url)).unwrap();
        assert_eq!(ocsp_urls(&alice.certificate), [url.clone()]);
        let req = ocsp_request(&ocsp_cert_id(&alice.certificate, &ca.certificate).unwrap());
        assert_eq!(der_len(&req), Some(req.len()));
        let check = || check_revocation(&alice.certificate.to_der().unwrap(), &pool);
        *body.lock().unwrap() = ocsp_response(&ca, &alice, &ca, vec![0x80, 0x00]);
        assert_eq!(check(), Revocation::Good);
        *body.lock().unwrap() = ocsp_response(&ca, &alice, &ca, tlv(0xA1, &tlv(0x18, b"20260101120000Z")));
        assert_eq!(check(), Revocation::Revoked("2026-01-01".into()));
        // An answer that is not "fresh" is still read when it comes from the file itself.
        let old = ocsp_response_at(&ca, &alice, &ca, vec![0x80, 0x00], 400 * 86_400, Some(86_400));
        assert!(ocsp_status(&old, &alice.certificate, &ca.certificate, true).is_err());
        assert_eq!(ocsp_status(&old, &alice.certificate, &ca.certificate, false), Ok(Revocation::Good));
        // An answer signed by someone else is not believed.
        let mallory = DigitalId::create("Lab CA", "", "").unwrap();
        *body.lock().unwrap() = ocsp_response(&mallory, &alice, &ca, vec![0x80, 0x00]);
        assert!(matches!(check(), Revocation::Unknown(why) if why.contains("not signed")));
        // Stale answers are refused: past nextUpdate, or a week old without one.
        *body.lock().unwrap() = ocsp_response_at(&ca, &alice, &ca, vec![0x80, 0x00], 3 * 86_400, Some(86_400));
        assert!(matches!(check(), Revocation::Unknown(why) if why.contains("out of date")));
        *body.lock().unwrap() = ocsp_response_at(&ca, &alice, &ca, vec![0x80, 0x00], 8 * 86_400, None);
        assert!(matches!(check(), Revocation::Unknown(why) if why.contains("week old")));
        *body.lock().unwrap() = ocsp_response_at(&ca, &alice, &ca, vec![0x80, 0x00], 3_600, None);
        assert_eq!(check(), Revocation::Good);
        // A refusal (status 6, unauthorized) is reported, not taken as "good".
        *body.lock().unwrap() = vec![0x30, 0x03, 0x0A, 0x01, 0x06];
        let r = check();
        assert!(matches!(&r, Revocation::Unknown(why) if why.contains("refused")), "{r:?}");
    }

    #[test]
    fn validation_data_is_embedded_and_used_offline() {
        let ca = DigitalId::create("Lab CA", "", "").unwrap();
        let (url, body) = serve();
        let alice = ca.issue_with("Alice", None, Some(&url)).unwrap();
        *body.lock().unwrap() = ocsp_response(&ca, &alice, &ca, vec![0x80, 0x00]);
        let o = SignOptions { field: None, page: 1, rect: None, reason: String::new(), location: String::new(), certify: None };
        let signed = sign_document(&crate::pages::blank_document(200.0, 200.0), &alice, &o, None).unwrap();
        let trusted = vec![ca.certificate.to_der().unwrap()];
        let (ltv, report) = add_validation_data(&signed, &trusted).unwrap();
        assert_eq!((report.certificates, report.ocsp, report.crls), (2, 1, 0), "{report:?}");
        assert!(report.problems.is_empty(), "{:?}", report.problems);
        assert!(ltv.starts_with(&signed), "appended as an update");
        // The signature is still intact, and adding validation data is not a "change".
        let st = &verify_signatures_trusted(&ltv, &trusted)[0];
        assert!(st.ok() && st.trusted && st.changes_after.is_empty(), "{st:?}");
        // Later, with the responder gone, the embedded answer still tells the status.
        *body.lock().unwrap() = vec![];
        let pool: Vec<Vec<u8>> = vec![];
        assert_eq!(embedded_revocation(&ltv, &st.certificate, &pool), Some(Revocation::Good));
        assert_eq!(embedded_revocation(&signed, &st.certificate, &pool), None);
        // Doing it twice keeps the earlier data.
        *body.lock().unwrap() = ocsp_response(&ca, &alice, &ca, vec![0x80, 0x00]);
        let (again, _) = add_validation_data(&ltv, &trusted).unwrap();
        let doc = Document::load_mem(&again).unwrap();
        assert_eq!(dss_streams(&doc, b"OCSPs").len(), 2);
        assert!(verify_signatures_trusted(&again, &trusted)[0].ok());

        // An update that swaps in a whole new document (new catalog, same old objects
        // untouched) is caught, even when it also carries validation data.
        let mut inc = lopdf::IncrementalDocument::load_from(std::io::Cursor::new(&again[..])).unwrap();
        let prev = inc.get_prev_documents().clone();
        let mut fake = crate::pages::blank_document(200.0, 200.0);
        crate::stamp::add_text_at(&mut fake, 1, 0.1, 0.5, "forged", &crate::stamp::TextStyle::default()).unwrap();
        fake.renumber_objects_with(prev.max_id + 1);
        let fake_root = fake.trailer.get(b"Root").unwrap().as_reference().unwrap();
        let mut cat = fake.get_dictionary(fake_root).unwrap().clone();
        cat.set("DSS", prev.catalog().unwrap().get(b"DSS").unwrap().clone());
        for (id, o) in fake.objects {
            inc.new_document.objects.insert(id, o);
        }
        inc.new_document.objects.insert(fake_root, Object::Dictionary(cat));
        inc.new_document.max_id = inc.new_document.max_id.max(fake.max_id);
        inc.new_document.trailer.set("Root", Object::Reference(fake_root));
        let mut forged = Vec::new();
        inc.save_to(&mut forged).unwrap();
        let st = &verify_signatures_trusted(&forged, &trusted)[0];
        assert!(!st.ok() && st.changes_after.iter().any(|c| c.contains("catalog")), "{st:?}");
    }

    #[test]
    fn pkcs12_round_trip() {
        let id = DigitalId::create("Kishan Tiwari", "kishantiwari@iitkgp.ac.in", "").unwrap();
        let pfx = id.to_pkcs12("taenite-77").unwrap();
        assert!(DigitalId::from_pkcs12(&pfx, "wrong").is_err());
        let back = DigitalId::from_pkcs12(&pfx, "taenite-77").unwrap();
        assert_eq!((back.name(), back.fingerprint()), (id.name(), id.fingerprint()));
        let signed = sign_document(&crate::pages::blank_document(100.0, 100.0), &back, &SignOptions { field: None, page: 1, rect: None, reason: String::new(), location: String::new(), certify: None }, None).unwrap();
        assert!(verify_signatures(&signed)[0].ok());
    }

    #[test]
    fn timestamp_request_and_response_parsing() {
        let req = timestamp_request(&[7u8; 32]);
        assert_eq!(req[0], 0x30);
        assert_eq!(der_len(&req), Some(req.len()));
        // A refused response (status 2) yields an error, not a token.
        let refused = [0x30, 0x05, 0x30, 0x03, 0x02, 0x01, 0x02];
        assert!(timestamp_token(&refused).is_err());
        // Granted: status 0 followed by a token element.
        let granted = [0x30, 0x09, 0x30, 0x03, 0x02, 0x01, 0x00, 0x30, 0x02, 0x05, 0x00];
        assert_eq!(timestamp_token(&granted).unwrap(), [0x30, 0x02, 0x05, 0x00]);
    }
}
