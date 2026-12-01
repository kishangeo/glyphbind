//! Signing with a digital ID kept by Windows (the personal certificate store, including
//! smart cards and USB tokens): the private key never leaves Windows; only the hash to be
//! signed is handed to it, and Windows asks for a PIN itself when the card needs one.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

#[cfg(windows)]
use der::Decode;
use x509_cert::Certificate;

use crate::error::{GlyphbindError, Result};

fn bad(m: impl Into<String>) -> GlyphbindError {
    GlyphbindError::InvalidArgument(m.into())
}

/// A certificate in the personal store that has a private key: (display name, DER).
#[derive(Debug, Clone)]
pub struct StoreId {
    pub name: String,
    pub issuer: String,
    pub expires: String,
    pub der: Vec<u8>,
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows_sys::Win32::Security::Cryptography::*;

    const PREFER_NCRYPT: u32 = 0x0002_0000; // CRYPT_ACQUIRE_PREFER_NCRYPT_KEY_FLAG

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    /// Calls `f` with each certificate (DER, context) of the personal store.
    fn each_cert(mut f: impl FnMut(&[u8], *const CERT_CONTEXT) -> bool) -> Result<()> {
        unsafe {
            let store = CertOpenSystemStoreW(0, wide("MY").as_ptr());
            if store.is_null() {
                return Err(bad("Could not open the Windows certificate store"));
            }
            let mut ctx: *const CERT_CONTEXT = std::ptr::null();
            loop {
                ctx = CertEnumCertificatesInStore(store, ctx);
                if ctx.is_null() {
                    break;
                }
                let der = std::slice::from_raw_parts((*ctx).pbCertEncoded, (*ctx).cbCertEncoded as usize);
                if !f(der, ctx) {
                    CertFreeCertificateContext(ctx);
                    break;
                }
            }
            CertCloseStore(store, 0);
        }
        Ok(())
    }

    fn has_private_key(ctx: *const CERT_CONTEXT) -> bool {
        let mut n = 0u32;
        unsafe { CertGetCertificateContextProperty(ctx, CERT_KEY_PROV_INFO_PROP_ID, std::ptr::null_mut(), &mut n) != 0 }
    }

    pub fn list() -> Result<Vec<StoreId>> {
        let mut out = Vec::new();
        each_cert(|der, ctx| {
            if has_private_key(ctx) {
                if let Ok(c) = Certificate::from_der(der) {
                    let cn = |n: &x509_cert::name::Name| {
                        let s = n.to_string();
                        s.split(',').find_map(|p| p.trim().strip_prefix("CN=").map(str::to_string)).unwrap_or(s)
                    };
                    out.push(StoreId {
                        name: cn(&c.tbs_certificate.subject),
                        issuer: cn(&c.tbs_certificate.issuer),
                        expires: c.tbs_certificate.validity.not_after.to_string(),
                        der: der.to_vec(),
                    });
                }
            }
            true
        })?;
        Ok(out)
    }

    /// Signs a SHA-256 `digest` (PKCS#1 v1.5) with the private key of the store
    /// certificate `der`. `silent` refuses instead of showing a PIN prompt.
    pub fn sign_digest(der: &[u8], digest: &[u8], silent: bool) -> Result<Vec<u8>> {
        let mut result: Option<Result<Vec<u8>>> = None;
        each_cert(|d, ctx| {
            if d != der {
                return true;
            }
            result = Some(unsafe { sign_with(ctx, digest, silent) });
            false
        })?;
        result.unwrap_or_else(|| Err(bad("That certificate is no longer in the Windows store")))
    }

    unsafe fn sign_with(ctx: *const CERT_CONTEXT, digest: &[u8], silent: bool) -> Result<Vec<u8>> {
        let mut handle: HCRYPTPROV_OR_NCRYPT_KEY_HANDLE = 0;
        let mut spec: CERT_KEY_SPEC = 0;
        let mut must_free = 0;
        let flags = PREFER_NCRYPT | if silent { CRYPT_ACQUIRE_SILENT_FLAG } else { 0 };
        if CryptAcquireCertificatePrivateKey(ctx, flags, std::ptr::null(), &mut handle, &mut spec, &mut must_free) == 0 {
            return Err(bad("Windows would not give access to this ID's private key (cancelled, wrong PIN, or the card is not inserted)"));
        }
        let out = if spec == CERT_NCRYPT_KEY_SPEC {
            let alg = wide("SHA256");
            let pad = BCRYPT_PKCS1_PADDING_INFO { pszAlgId: alg.as_ptr() };
            let mut len = 0u32;
            let pad_ptr = &pad as *const _ as *const core::ffi::c_void;
            let silent_flag = if silent { NCRYPT_SILENT_FLAG } else { 0 };
            let mut r = NCryptSignHash(handle, pad_ptr, digest.as_ptr(), digest.len() as u32, std::ptr::null_mut(), 0, &mut len, BCRYPT_PAD_PKCS1 | silent_flag);
            let mut sig = vec![0u8; len as usize];
            if r == 0 {
                r = NCryptSignHash(handle, pad_ptr, digest.as_ptr(), digest.len() as u32, sig.as_mut_ptr(), len, &mut len, BCRYPT_PAD_PKCS1 | silent_flag);
            }
            if must_free != 0 {
                NCryptFreeObject(handle);
            }
            if r != 0 {
                return Err(bad(format!("Windows could not sign (error 0x{:08X})", r as u32)));
            }
            sig.truncate(len as usize);
            sig
        } else {
            // An older (CryptoAPI) key: hash object, then sign; the result is little-endian.
            let mut hash = 0usize;
            let ok = CryptCreateHash(handle, CALG_SHA_256, 0, 0, &mut hash) != 0 && CryptSetHashParam(hash, HP_HASHVAL, digest.as_ptr(), 0) != 0;
            let mut len = 0u32;
            let mut sig = Vec::new();
            let ok = ok && CryptSignHashW(hash, spec, std::ptr::null(), 0, std::ptr::null_mut(), &mut len) != 0 && {
                sig = vec![0u8; len as usize];
                CryptSignHashW(hash, spec, std::ptr::null(), 0, sig.as_mut_ptr(), &mut len) != 0
            };
            if hash != 0 {
                CryptDestroyHash(hash);
            }
            if must_free != 0 {
                CryptReleaseContext(handle, 0);
            }
            if !ok {
                return Err(bad("Windows could not sign with this older-style key"));
            }
            sig.truncate(len as usize);
            sig.reverse();
            sig
        };
        Ok(out)
    }
}

/// Digital IDs in the Windows personal store that can sign (have a private key).
pub fn list_store_ids() -> Result<Vec<StoreId>> {
    #[cfg(windows)]
    return imp::list();
    #[cfg(not(windows))]
    Err(bad("The Windows certificate store is only on Windows"))
}

/// PKCS#1 v1.5 RSA signature of a SHA-256 digest by a store ID's private key.
pub fn sign_digest(der: &[u8], digest: &[u8], silent: bool) -> Result<Vec<u8>> {
    #[cfg(windows)]
    return imp::sign_digest(der, digest, silent);
    #[cfg(not(windows))]
    {
        let _ = (der, digest, silent);
        Err(bad("The Windows certificate store is only on Windows"))
    }
}

/// A CMS signer backed by a store ID, for the cms crate's builder.
pub(crate) struct StoreSigner {
    pub der: Vec<u8>,
    pub silent: bool,
    pub verifying: rsa::pkcs1v15::VerifyingKey<sha2::Sha256>,
}

impl StoreSigner {
    pub fn new(cert: &Certificate, der: Vec<u8>, silent: bool) -> Result<Self> {
        use rsa::pkcs8::DecodePublicKey;
        use der::Encode;
        let spki = cert.tbs_certificate.subject_public_key_info.to_der().map_err(|e| bad(e.to_string()))?;
        let public = rsa::RsaPublicKey::from_public_key_der(&spki).map_err(|_| bad("Only RSA digital IDs from the Windows store are supported"))?;
        Ok(StoreSigner { der, silent, verifying: rsa::pkcs1v15::VerifyingKey::new(public) })
    }
}

impl rsa::signature::Keypair for StoreSigner {
    type VerifyingKey = rsa::pkcs1v15::VerifyingKey<sha2::Sha256>;
    fn verifying_key(&self) -> Self::VerifyingKey {
        self.verifying.clone()
    }
}

impl spki::DynSignatureAlgorithmIdentifier for StoreSigner {
    fn signature_algorithm_identifier(&self) -> spki::Result<spki::AlgorithmIdentifierOwned> {
        Ok(spki::AlgorithmIdentifierOwned { oid: const_oid::db::rfc5912::SHA_256_WITH_RSA_ENCRYPTION, parameters: Some(der::asn1::Null.into()) })
    }
}

impl rsa::signature::Signer<rsa::pkcs1v15::Signature> for StoreSigner {
    fn try_sign(&self, msg: &[u8]) -> std::result::Result<rsa::pkcs1v15::Signature, rsa::signature::Error> {
        use sha2::Digest;
        let digest = sha2::Sha256::digest(msg);
        let sig = sign_digest(&self.der, &digest, self.silent).map_err(rsa::signature::Error::from_source)?;
        rsa::pkcs1v15::Signature::try_from(sig.as_slice())
    }
}
