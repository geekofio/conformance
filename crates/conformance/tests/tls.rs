//! Drives the built program over TLS. The certificates are made afresh with `openssl`, and are
//! trusted only through SSL_CERT_FILE.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};

const EXTENSIONS: &str = "\
[req]
distinguished_name = name
[name]
[authority]
basicConstraints = critical,CA:TRUE
keyUsage = critical,keyCertSign
[server]
basicConstraints = CA:FALSE
extendedKeyUsage = serverAuth
subjectAltName = IP:127.0.0.1
";

fn openssl(directory: &Path, args: &str) {
    let output = Command::new("openssl")
        .args(args.split(' '))
        .current_dir(directory)
        .output()
        .unwrap();
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "openssl {args}: {errors}");
}

/// A directory with `ca.pem`, and `server.pem` and `server.key` signed by it for 127.0.0.1.
fn certificates() -> PathBuf {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("tls");
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("extensions"), EXTENSIONS).unwrap();
    let key = "req -newkey rsa:2048 -nodes -config extensions";
    openssl(
        &directory,
        &format!(
            "{key} -x509 -extensions authority -days 2 -subj /CN=test-authority -keyout ca.key \
             -out ca.pem"
        ),
    );
    openssl(
        &directory,
        &format!("{key} -subj /CN=test-server -keyout server.key -out server.csr"),
    );
    openssl(
        &directory,
        "x509 -req -in server.csr -CA ca.pem -CAkey ca.key -set_serial 1 -days 2 \
         -extfile extensions -extensions server -out server.pem",
    );
    directory
}

/// The request line of every HTTP request that arrives.
type Requests = Arc<Mutex<Vec<String>>>;

fn serve(stream: TcpStream, config: Arc<ServerConfig>, requests: &Requests) {
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let mut tls = StreamOwned::new(ServerConnection::new(config).unwrap(), stream);
    let mut received = Vec::new();
    let mut chunk = [0; 1024];
    while !received.windows(4).any(|w| w == b"\r\n\r\n") {
        match tls.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => received.extend_from_slice(&chunk[..n]),
        }
    }
    let text = String::from_utf8_lossy(&received);
    let Some(line) = text.lines().next() else {
        return;
    };
    requests.lock().unwrap().push(line.to_owned());
    let body = r#"{"ok":true}"#;
    let _ = write!(
        tls,
        "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    tls.conn.send_close_notify();
    let _ = tls.flush();
}

/// A TLS listener that serves until the test process ends.
fn listen(directory: &Path) -> (String, Requests) {
    let certificate = CertificateDer::from_pem_file(directory.join("server.pem")).unwrap();
    let key = PrivateKeyDer::from_pem_file(directory.join("server.key")).unwrap();
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![certificate], key)
        .unwrap();
    let config = Arc::new(config);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("https://{}", listener.local_addr().unwrap());
    let requests = Requests::default();
    let seen = requests.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            serve(stream.unwrap(), config.clone(), &seen);
        }
    });
    (url, requests)
}

fn run(url: &str, trusted: Option<&Path>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_geekofio-conformance"));
    command
        .args([url, "--selftest", "--filter", "selftest-pass"])
        .env_remove("SSL_CERT_FILE")
        .env_remove("SSL_CERT_DIR");
    if let Some(authority) = trusted {
        command.env("SSL_CERT_FILE", authority);
    }
    command.output().unwrap()
}

#[test]
fn a_request_arrives_only_over_a_certificate_that_is_trusted() {
    if Command::new("openssl").arg("version").output().is_err() {
        assert!(
            std::env::var_os("CI").is_none(),
            "the TLS test needs the openssl program, and CI must not skip it"
        );
        // The macros' output is captured for a passing test, and this has to be seen.
        let skipped = "SKIPPED: the TLS test needs the openssl program";
        let _ = writeln!(std::io::stderr(), "{skipped}");
        return;
    }
    let directory = certificates();
    let (url, requests) = listen(&directory);

    let refused = run(&url, None);
    let out = String::from_utf8_lossy(&refused.stdout);
    assert_eq!(refused.status.code(), Some(2), "{refused:?}");
    assert!(
        out.contains(
            "could not connect to the gateway: the certificate was not accepted \
             (GET /selftest/ok)"
        ),
        "{out}"
    );
    assert!(requests.lock().unwrap().is_empty());

    let accepted = run(&url, Some(&directory.join("ca.pem")));
    assert_eq!(accepted.status.code(), Some(0), "{accepted:?}");
    assert_eq!(*requests.lock().unwrap(), ["GET /selftest/ok HTTP/1.1"]);
}
