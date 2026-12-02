//! Zotero on this computer: send a reference to the open Zotero library (through the same
//! local connection the Zotero browser connector uses, 127.0.0.1:23119), and find Zotero's
//! folder of attached PDFs for the Library index. Nothing leaves the computer.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{json, Value};

use crate::error::{GlyphbindError, Result};
use crate::reference::Work;

const ZOTERO: &str = "http://127.0.0.1:23119";

fn bad(m: impl Into<String>) -> GlyphbindError {
    GlyphbindError::InvalidArgument(m.into())
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(5))).build().into()
}

/// The reference as a Zotero item (the format Zotero's translators produce).
pub fn item(w: &Work) -> Value {
    let kind = match w.kind.as_str() {
        "book" | "monograph" => "book",
        "book-chapter" => "bookSection",
        "proceedings-article" => "conferencePaper",
        "dissertation" => "thesis",
        "posted-content" => "preprint",
        _ => "journalArticle",
    };
    let creators: Vec<Value> = w.authors.iter().map(|(family, given)| json!({ "lastName": family, "firstName": given, "creatorType": "author" })).collect();
    json!({
        "itemType": kind,
        "title": w.title,
        "creators": creators,
        "publicationTitle": w.journal,
        "journalAbbreviation": w.journal_short,
        "volume": w.volume,
        "issue": w.issue,
        "pages": w.pages,
        "publisher": w.publisher,
        "date": w.year.map(|y| y.to_string()).unwrap_or_default(),
        "DOI": w.doi,
        "url": format!("https://doi.org/{}", w.doi),
    })
}

/// Adds the reference to the collection selected in Zotero (Zotero must be running).
pub fn save(w: &Work) -> Result<()> {
    let session = format!("glyphbind-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
    let body = json!({ "items": [item(w)], "uri": format!("https://doi.org/{}", w.doi), "sessionID": session });
    agent()
        .post(&format!("{ZOTERO}/connector/saveItems"))
        .header("Content-Type", "application/json")
        .header("X-Zotero-Connector-API-Version", "3")
        .send(body.to_string())
        .map_err(|e| match e {
            ureq::Error::StatusCode(c) => bad(format!("Zotero refused the reference (error {c})")),
            _ => bad("Zotero is not running: start Zotero, then try again"),
        })?;
    Ok(())
}

/// Zotero's folder of attached files (`Zotero/storage` in the home folder), if there is one.
pub fn storage_dir() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    let dir = PathBuf::from(home).join("Zotero").join("storage");
    dir.is_dir().then_some(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_has_zotero_fields() {
        let w = Work { doi: "10.1/x".into(), title: "T".into(), authors: vec![("Tiwari".into(), "Kishan".into())], year: Some(2024), journal: "EPSL".into(), kind: "journal-article".into(), ..Default::default() };
        let v = item(&w);
        assert_eq!(v["itemType"], "journalArticle");
        assert_eq!(v["creators"][0]["lastName"], "Tiwari");
        assert_eq!(v["creators"][0]["creatorType"], "author");
        assert_eq!(v["date"], "2024");
        assert_eq!(v["DOI"], "10.1/x");
    }
}
