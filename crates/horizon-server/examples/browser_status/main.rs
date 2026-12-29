//! Local browser server-list experiment. See docs/browser-status.md.

mod gateway;

use std::net::{Ipv4Addr, TcpListener};

use gateway::{Gateway, Result};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let usage = "Usage: browser_status CERT.pem KEY.pem NAME=PORT [NAME=PORT ...]";
    let cert = CertificateDer::from_pem_file(args.next().ok_or(usage)?)?;
    let key = PrivateKeyDer::from_pem_file(args.next().ok_or(usage)?)?;
    let gateway = Gateway::new(cert, key, args)?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    println!("https://{}/", listener.local_addr()?);
    for incoming in listener.incoming() {
        let stream = incoming?;
        // Serve one request at a time. A browser may drop a speculative connection.
        if let Err(error) = gateway.serve(stream) {
            eprintln!("Browser status request: {error}");
        }
    }
    Ok(())
}
