//! Checked downloads: a file is only at its path once its bytes match the checksum, so a run that
//! was stopped goes on where it was.

use crate::{Result, at, make_parent};
use sha2::Digest;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// Files downloaded at a time: a version is thousands of small ones.
const JOBS: usize = 8;
const TRIES: u32 = 4;

pub enum Checksum {
    Sha1(String),
    Sha256(String),
}

pub struct Download {
    pub url: String,
    pub checksum: Checksum,
    pub path: PathBuf,
    /// What Mojang lists, for the progress alone.
    pub size: Option<u64>,
}

impl Checksum {
    /// Reads `input` to its end into `output`; whether the bytes were the right ones.
    fn copy(&self, input: &mut dyn Read, output: &mut dyn Write) -> std::io::Result<bool> {
        fn run<D: Digest>(
            input: &mut dyn Read,
            output: &mut dyn Write,
            wanted: &str,
        ) -> std::io::Result<bool> {
            let mut hash = D::new();
            let mut buffer = vec![0; 64 * 1024];
            loop {
                let read = input.read(&mut buffer)?;
                if read == 0 {
                    break;
                }
                hash.update(&buffer[..read]);
                output.write_all(&buffer[..read])?;
            }
            let found: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
            Ok(found.eq_ignore_ascii_case(wanted))
        }
        match self {
            Checksum::Sha1(wanted) => run::<sha1::Sha1>(input, output, wanted),
            Checksum::Sha256(wanted) => run::<sha2::Sha256>(input, output, wanted),
        }
    }

    fn matches(&self, path: &Path) -> bool {
        fs::File::open(path)
            .and_then(|mut file| self.copy(&mut file, &mut std::io::sink()))
            .unwrap_or(false)
    }
}

pub struct Fetcher(ureq::Agent);

impl Fetcher {
    /// `HTTPS_PROXY` and `SSL_CERT_FILE` (more certificate authorities) count, as for other
    /// command-line tools.
    // The other provider, aws-lc-rs, is a large C library; ureq's own default is ring too.
    #[expect(deprecated)]
    pub fn new() -> Result<Self> {
        let mut roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.to_vec());
        if let Some(path) = std::env::var_os("SSL_CERT_FILE").map(PathBuf::from) {
            use rustls::pki_types::{CertificateDer, pem::PemObject};
            let more = CertificateDer::pem_file_iter(&path).map_err(|e| at(&path, e))?;
            roots.add_parsable_certificates(more.filter_map(std::result::Result::ok));
        }
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| e.to_string())?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let mut agent = ureq::AgentBuilder::new()
            .tls_config(Arc::new(tls))
            .timeout_connect(Duration::from_secs(20))
            .timeout_read(Duration::from_secs(60))
            .max_idle_connections_per_host(JOBS);
        if let Ok(proxy) = std::env::var("HTTPS_PROXY") {
            agent = agent.proxy(ureq::Proxy::new(proxy).map_err(|e| e.to_string())?);
        }
        Ok(Self(agent.build()))
    }

    /// Downloads one file, unless it is there already.
    pub fn get(&self, file: &Download) -> Result<()> {
        if file.checksum.matches(&file.path) {
            return Ok(());
        }
        make_parent(&file.path)?;
        let mut tried = 1;
        loop {
            match self.once(file) {
                Err(_) if tried < TRIES => {
                    std::thread::sleep(Duration::from_secs(1 << tried));
                    tried += 1;
                }
                result => return result,
            }
        }
    }

    fn once(&self, file: &Download) -> Result<()> {
        let failed = |e: &dyn std::fmt::Display| format!("{}: {e}", file.url);
        let response = self.0.get(&file.url).call().map_err(|e| failed(&e))?;
        let part = file.path.with_added_extension("part");
        let mut output = fs::File::create(&part).map_err(|e| at(&part, e))?;
        if !file
            .checksum
            .copy(&mut response.into_reader(), &mut output)
            .map_err(|e| failed(&e))?
        {
            let _ = fs::remove_file(&part);
            return Err(failed(&"the downloaded file is not the expected one"));
        }
        drop(output);
        fs::rename(&part, &file.path).map_err(|e| at(&file.path, e))
    }

    /// Downloads `files`, several at a time; `progress` gets the fraction of the bytes done.
    pub fn get_all(&self, files: &[Download], progress: &(dyn Fn(f32) + Sync)) -> Result<()> {
        let total: u64 = files.iter().filter_map(|f| f.size).sum::<u64>().max(1);
        let (next, done, shown) = (AtomicUsize::new(0), AtomicU64::new(0), Mutex::new(0));
        let stop = AtomicBool::new(false);
        let work = || -> Result<()> {
            while !stop.load(Ordering::Relaxed) {
                let Some(file) = files.get(next.fetch_add(1, Ordering::Relaxed)) else {
                    break;
                };
                if let Err(error) = self.get(file) {
                    stop.store(true, Ordering::Relaxed);
                    return Err(error);
                }
                let size = file.size.unwrap_or(0);
                let now = done.fetch_add(size, Ordering::Relaxed) + size;
                // Each half percent once, told while locked so that it never goes back.
                let mark = now * 200 / total;
                let mut shown = shown.lock().unwrap_or_else(PoisonError::into_inner);
                if *shown < mark {
                    *shown = mark;
                    progress(now as f32 / total as f32);
                }
            }
            Ok(())
        };
        std::thread::scope(|scope| {
            let workers: Vec<_> = (0..JOBS).map(|_| scope.spawn(work)).collect();
            workers
                .into_iter()
                .map(|w| {
                    w.join()
                        .unwrap_or_else(|_| Err("a download stopped".into()))
                })
                .collect::<Result<Vec<()>>>()
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// Serves `bodies`, one connection each, in order; returns the address.
    fn serve(bodies: Vec<&'static str>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/file", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for body in bodies {
                let (mut stream, _) = listener.accept().unwrap();
                let _ = stream.read(&mut [0; 4096]);
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        address
    }

    /// A damaged answer never reaches the file's path, the next try repairs it, and a file that is
    /// already right asks no server.
    #[test]
    fn only_the_expected_bytes_are_kept() {
        let dir = std::env::temp_dir().join(format!("horizon-fetch-{}", std::process::id()));
        let file = |url: String| Download {
            url,
            // sha1("hello")
            checksum: Checksum::Sha1("aaf4c61ddcc5e8a2dabede0f3b482cd9aea9434d".into()),
            path: dir.join("a/file"),
            size: None,
        };
        let fetcher = Fetcher(ureq::agent());
        let bad = file(serve(vec!["hacked"]));
        make_parent(&bad.path).unwrap();
        assert!(fetcher.once(&bad).is_err());
        assert!(!bad.path.exists());

        fetcher.get(&file(serve(vec!["hacked", "hello"]))).unwrap();
        assert_eq!(fs::read(&bad.path).unwrap(), b"hello");
        // Nothing listens here.
        fetcher.get(&file("http://127.0.0.1:1/".into())).unwrap();
        fs::remove_dir_all(dir).unwrap();
    }
}
