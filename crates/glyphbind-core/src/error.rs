use thiserror::Error;

#[derive(Debug, Error)]
pub enum GlyphbindError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("PDF engine error: {0}")]
    Pdf(#[from] lopdf::Error),

    #[error("Invalid page number {page} (document has {total} pages)")]
    InvalidPage { page: u32, total: u32 },

    #[error("Operation requires at least {min} input files")]
    InsufficientInputs { min: usize },

    #[error("This PDF is password protected")]
    PasswordRequired,

    /// Encrypted for certificates: it opens with a recipient's digital ID, not a password.
    #[error("This PDF is encrypted for specific certificates: open it with your digital ID")]
    CertificateRequired,

    #[error("{0}")]
    InvalidArgument(String),
}

pub type Result<T> = std::result::Result<T, GlyphbindError>;
