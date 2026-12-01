//! Offline mode refuses every online feature without opening a connection.
//! Its own test binary, because the switch is process-wide.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use glyphbind_core::net;

#[test]
fn offline_mode_blocks_network_features() {
    // A listener that records whether anything connects to it.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    net::set_offline(true);

    let err = glyphbind_core::reference::lookup("10.1016/j.epsl.2013.01.001").unwrap_err().to_string();
    assert!(err.contains("Offline mode"), "{err}");
    let err = glyphbind_core::create::web_to_pdf(&url, &std::env::temp_dir().join("glyphbind-offline.pdf")).unwrap_err().to_string();
    assert!(err.contains("Offline mode") || err.contains("Edge or Google Chrome"), "{err}");
    let ca = glyphbind_core::sign::DigitalId::create("Offline CA", "", "").unwrap();
    let st = glyphbind_core::sign::check_revocation(&der::Encode::to_der(&ca.certificate).unwrap(), &[]);
    assert!(matches!(&st, glyphbind_core::sign::Revocation::Unknown(why) if why.contains("Offline mode")), "{st:?}");
    let doc = glyphbind_core::pages::blank_document(100.0, 100.0);
    let opts = glyphbind_core::sign::SignOptions { field: None, page: 1, rect: None, reason: String::new(), location: String::new(), certify: None };
    let err = glyphbind_core::sign::sign_document(&doc, &ca, &opts, Some(&url)).unwrap_err().to_string();
    assert!(err.contains("Offline mode"), "{err}");
    assert!(listener.accept().is_err(), "something connected while offline");

    net::set_offline(false);
    assert!(net::allowed("x").is_ok());
}
