//! Loopback only. The embedded certificate and private key are TEST ONLY.
//! Self-signed RSA certificate, valid 2020-01-01 through 2120-01-01; never install it.
use super::*;
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

const CERT: &[u8] = &[
    48, 130, 3, 41, 48, 130, 2, 17, 160, 3, 2, 1, 2, 2, 20, 88, 252, 189, 188, 4, 117, 121, 111,
    100, 231, 210, 116, 152, 194, 98, 50, 6, 153, 231, 165, 48, 13, 6, 9, 42, 134, 72, 134, 247,
    13, 1, 1, 11, 5, 0, 48, 44, 49, 42, 48, 40, 6, 3, 85, 4, 3, 12, 33, 109, 73, 86, 32, 117, 110,
    116, 114, 117, 115, 116, 101, 100, 32, 108, 111, 99, 97, 108, 104, 111, 115, 116, 32, 84, 69,
    83, 84, 32, 79, 78, 76, 89, 48, 32, 23, 13, 50, 48, 48, 49, 48, 49, 48, 48, 48, 48, 48, 48, 90,
    24, 15, 50, 49, 50, 48, 48, 49, 48, 49, 48, 48, 48, 48, 48, 48, 90, 48, 44, 49, 42, 48, 40, 6,
    3, 85, 4, 3, 12, 33, 109, 73, 86, 32, 117, 110, 116, 114, 117, 115, 116, 101, 100, 32, 108,
    111, 99, 97, 108, 104, 111, 115, 116, 32, 84, 69, 83, 84, 32, 79, 78, 76, 89, 48, 130, 1, 34,
    48, 13, 6, 9, 42, 134, 72, 134, 247, 13, 1, 1, 1, 5, 0, 3, 130, 1, 15, 0, 48, 130, 1, 10, 2,
    130, 1, 1, 0, 226, 134, 255, 106, 156, 238, 225, 105, 70, 252, 75, 95, 53, 49, 252, 186, 93,
    114, 124, 22, 143, 129, 222, 175, 217, 110, 193, 239, 12, 233, 156, 141, 242, 195, 232, 156,
    179, 76, 156, 102, 133, 226, 117, 190, 154, 149, 225, 173, 232, 60, 188, 73, 144, 206, 19, 190,
    194, 70, 192, 58, 190, 185, 35, 32, 148, 46, 59, 100, 132, 151, 100, 26, 0, 231, 255, 209, 126,
    237, 101, 24, 48, 177, 42, 75, 65, 203, 179, 152, 70, 67, 127, 165, 194, 185, 7, 3, 159, 246,
    72, 102, 116, 233, 92, 201, 151, 184, 121, 78, 35, 89, 95, 116, 253, 171, 136, 242, 78, 8, 212,
    23, 253, 210, 171, 27, 92, 193, 24, 74, 163, 133, 255, 203, 30, 206, 218, 128, 37, 125, 135,
    151, 227, 242, 148, 100, 86, 217, 112, 74, 43, 124, 49, 143, 27, 27, 177, 19, 198, 11, 117, 98,
    130, 141, 189, 59, 253, 245, 245, 236, 109, 250, 26, 84, 115, 246, 11, 51, 203, 145, 217, 103,
    78, 31, 67, 159, 167, 193, 200, 42, 87, 148, 22, 29, 134, 129, 104, 73, 27, 252, 42, 165, 232,
    130, 112, 144, 66, 169, 39, 225, 84, 210, 235, 190, 69, 195, 177, 13, 127, 132, 247, 240, 71,
    182, 229, 148, 54, 121, 143, 210, 214, 67, 158, 171, 6, 242, 215, 89, 69, 83, 4, 195, 191, 229,
    96, 105, 7, 219, 107, 96, 23, 24, 123, 141, 108, 46, 182, 241, 2, 3, 1, 0, 1, 163, 65, 48, 63,
    48, 26, 6, 3, 85, 29, 17, 4, 19, 48, 17, 130, 9, 108, 111, 99, 97, 108, 104, 111, 115, 116,
    135, 4, 127, 0, 0, 1, 48, 12, 6, 3, 85, 29, 19, 1, 1, 255, 4, 2, 48, 0, 48, 19, 6, 3, 85, 29,
    37, 4, 12, 48, 10, 6, 8, 43, 6, 1, 5, 5, 7, 3, 1, 48, 13, 6, 9, 42, 134, 72, 134, 247, 13, 1,
    1, 11, 5, 0, 3, 130, 1, 1, 0, 7, 6, 247, 76, 248, 233, 129, 217, 74, 255, 68, 202, 217, 47, 73,
    124, 144, 208, 196, 133, 119, 36, 28, 2, 128, 246, 111, 48, 94, 125, 20, 206, 133, 192, 254,
    67, 85, 230, 109, 36, 216, 66, 187, 51, 102, 164, 161, 229, 22, 132, 128, 130, 58, 108, 30,
    208, 175, 41, 105, 72, 8, 218, 57, 174, 117, 9, 172, 116, 26, 92, 83, 46, 190, 80, 101, 186,
    133, 152, 137, 186, 152, 32, 67, 52, 204, 167, 165, 216, 255, 95, 128, 97, 35, 44, 35, 37, 223,
    249, 183, 64, 58, 98, 147, 177, 129, 158, 245, 93, 72, 202, 114, 72, 34, 48, 1, 71, 151, 210,
    152, 210, 51, 205, 251, 236, 186, 197, 61, 17, 41, 180, 31, 89, 111, 173, 151, 182, 92, 186,
    193, 206, 150, 159, 147, 3, 134, 177, 201, 240, 235, 208, 176, 165, 202, 150, 115, 185, 121,
    112, 95, 140, 205, 170, 225, 109, 10, 90, 122, 144, 224, 42, 26, 79, 73, 89, 233, 18, 101, 206,
    125, 115, 155, 102, 144, 105, 15, 11, 238, 213, 138, 130, 129, 242, 17, 21, 94, 134, 160, 88,
    57, 21, 80, 141, 43, 53, 10, 140, 186, 157, 48, 33, 172, 142, 69, 86, 32, 99, 160, 173, 136,
    22, 237, 214, 119, 43, 37, 59, 69, 101, 41, 247, 162, 126, 37, 123, 106, 183, 61, 14, 62, 52,
    124, 183, 13, 182, 221, 48, 106, 169, 57, 241, 180, 55, 209, 248, 250, 78,
];
const TEST_ONLY_KEY: &[u8] = &[
    48, 130, 4, 191, 2, 1, 0, 48, 13, 6, 9, 42, 134, 72, 134, 247, 13, 1, 1, 1, 5, 0, 4, 130, 4,
    169, 48, 130, 4, 165, 2, 1, 0, 2, 130, 1, 1, 0, 226, 134, 255, 106, 156, 238, 225, 105, 70,
    252, 75, 95, 53, 49, 252, 186, 93, 114, 124, 22, 143, 129, 222, 175, 217, 110, 193, 239, 12,
    233, 156, 141, 242, 195, 232, 156, 179, 76, 156, 102, 133, 226, 117, 190, 154, 149, 225, 173,
    232, 60, 188, 73, 144, 206, 19, 190, 194, 70, 192, 58, 190, 185, 35, 32, 148, 46, 59, 100, 132,
    151, 100, 26, 0, 231, 255, 209, 126, 237, 101, 24, 48, 177, 42, 75, 65, 203, 179, 152, 70, 67,
    127, 165, 194, 185, 7, 3, 159, 246, 72, 102, 116, 233, 92, 201, 151, 184, 121, 78, 35, 89, 95,
    116, 253, 171, 136, 242, 78, 8, 212, 23, 253, 210, 171, 27, 92, 193, 24, 74, 163, 133, 255,
    203, 30, 206, 218, 128, 37, 125, 135, 151, 227, 242, 148, 100, 86, 217, 112, 74, 43, 124, 49,
    143, 27, 27, 177, 19, 198, 11, 117, 98, 130, 141, 189, 59, 253, 245, 245, 236, 109, 250, 26,
    84, 115, 246, 11, 51, 203, 145, 217, 103, 78, 31, 67, 159, 167, 193, 200, 42, 87, 148, 22, 29,
    134, 129, 104, 73, 27, 252, 42, 165, 232, 130, 112, 144, 66, 169, 39, 225, 84, 210, 235, 190,
    69, 195, 177, 13, 127, 132, 247, 240, 71, 182, 229, 148, 54, 121, 143, 210, 214, 67, 158, 171,
    6, 242, 215, 89, 69, 83, 4, 195, 191, 229, 96, 105, 7, 219, 107, 96, 23, 24, 123, 141, 108, 46,
    182, 241, 2, 3, 1, 0, 1, 2, 130, 1, 0, 10, 38, 99, 94, 107, 14, 183, 17, 233, 8, 215, 245, 185,
    163, 246, 63, 129, 125, 102, 58, 250, 142, 38, 164, 185, 120, 225, 126, 173, 20, 240, 155, 89,
    163, 214, 145, 226, 228, 205, 99, 56, 159, 135, 136, 21, 84, 30, 235, 20, 107, 88, 66, 113,
    151, 18, 66, 107, 97, 17, 46, 240, 169, 201, 253, 165, 54, 23, 26, 47, 104, 187, 39, 1, 32,
    100, 17, 134, 126, 235, 151, 52, 99, 83, 210, 80, 109, 232, 171, 171, 134, 77, 187, 103, 40,
    180, 60, 64, 216, 31, 177, 91, 142, 179, 70, 35, 34, 180, 104, 192, 99, 186, 71, 187, 48, 10,
    240, 84, 119, 199, 205, 21, 101, 241, 157, 197, 191, 175, 47, 95, 94, 237, 32, 18, 0, 241, 183,
    10, 247, 52, 70, 135, 71, 137, 252, 165, 108, 85, 77, 247, 36, 215, 231, 233, 44, 245, 146, 22,
    29, 244, 245, 25, 230, 181, 28, 105, 23, 144, 65, 86, 49, 222, 243, 232, 255, 163, 245, 46,
    232, 115, 40, 148, 24, 207, 30, 127, 153, 96, 9, 237, 20, 201, 28, 168, 207, 68, 21, 115, 132,
    121, 16, 157, 143, 214, 4, 11, 91, 46, 89, 62, 109, 22, 130, 192, 242, 30, 190, 4, 224, 37,
    119, 46, 111, 132, 149, 230, 173, 173, 237, 138, 69, 144, 158, 63, 149, 106, 185, 255, 191,
    198, 75, 1, 203, 49, 94, 62, 221, 7, 42, 58, 228, 26, 33, 229, 174, 168, 91, 2, 129, 129, 0,
    252, 35, 205, 33, 38, 151, 239, 139, 7, 129, 86, 61, 210, 245, 193, 24, 126, 96, 253, 133, 81,
    86, 16, 201, 201, 170, 225, 54, 63, 193, 245, 230, 2, 248, 255, 50, 102, 161, 240, 224, 46,
    123, 32, 129, 213, 157, 217, 59, 147, 168, 120, 29, 212, 87, 88, 6, 31, 5, 213, 57, 90, 118,
    123, 99, 229, 38, 82, 132, 237, 24, 89, 27, 239, 157, 131, 176, 246, 97, 245, 114, 165, 183,
    145, 149, 54, 102, 15, 213, 24, 152, 222, 210, 134, 183, 250, 147, 2, 101, 233, 125, 111, 178,
    230, 242, 187, 39, 101, 55, 18, 97, 129, 134, 225, 123, 189, 91, 226, 248, 95, 130, 160, 69,
    237, 217, 1, 134, 166, 67, 2, 129, 129, 0, 229, 254, 208, 139, 114, 33, 238, 169, 232, 234, 87,
    254, 201, 26, 91, 15, 145, 197, 59, 154, 57, 238, 106, 161, 234, 159, 244, 66, 39, 233, 152,
    83, 193, 51, 25, 233, 215, 37, 44, 173, 225, 172, 120, 97, 174, 209, 29, 160, 246, 221, 99, 29,
    131, 242, 113, 211, 247, 229, 222, 176, 141, 163, 171, 19, 110, 92, 225, 168, 126, 192, 140,
    46, 63, 209, 122, 73, 81, 125, 58, 218, 5, 65, 4, 211, 138, 165, 181, 200, 71, 178, 169, 71,
    244, 250, 254, 60, 17, 206, 252, 192, 134, 152, 35, 47, 15, 48, 240, 51, 129, 141, 254, 157,
    83, 10, 75, 1, 157, 199, 160, 78, 202, 157, 162, 82, 147, 37, 108, 187, 2, 129, 129, 0, 148,
    238, 180, 192, 235, 33, 253, 205, 122, 126, 108, 41, 146, 141, 181, 36, 57, 170, 34, 181, 247,
    232, 69, 124, 91, 209, 194, 187, 159, 135, 123, 47, 4, 252, 125, 9, 17, 84, 128, 138, 123, 10,
    33, 150, 111, 78, 144, 189, 63, 39, 216, 227, 141, 196, 149, 234, 239, 178, 43, 83, 120, 90,
    217, 225, 148, 190, 65, 41, 225, 62, 107, 140, 51, 202, 47, 186, 124, 158, 58, 52, 33, 44, 192,
    34, 138, 2, 89, 65, 191, 8, 181, 61, 87, 116, 30, 223, 109, 32, 51, 125, 243, 87, 146, 81, 56,
    57, 57, 241, 0, 187, 117, 157, 237, 92, 128, 234, 96, 179, 226, 254, 174, 154, 255, 182, 25,
    207, 166, 47, 2, 129, 129, 0, 223, 51, 128, 77, 163, 208, 156, 94, 86, 68, 126, 107, 43, 221,
    32, 252, 38, 26, 67, 178, 115, 128, 22, 9, 214, 185, 174, 129, 57, 92, 176, 80, 175, 209, 24,
    215, 223, 204, 26, 229, 16, 122, 161, 69, 35, 51, 155, 206, 103, 101, 8, 88, 79, 129, 204, 199,
    201, 239, 82, 67, 2, 226, 16, 23, 70, 102, 107, 52, 106, 246, 15, 212, 158, 104, 123, 133, 133,
    200, 195, 129, 107, 209, 226, 142, 45, 34, 142, 28, 180, 192, 5, 26, 104, 251, 224, 24, 137,
    171, 215, 140, 59, 210, 143, 106, 143, 18, 142, 57, 94, 4, 96, 81, 107, 146, 52, 162, 119, 237,
    144, 124, 134, 147, 158, 65, 6, 190, 46, 27, 2, 129, 129, 0, 251, 6, 198, 102, 59, 154, 144,
    123, 18, 193, 229, 14, 193, 195, 45, 51, 242, 90, 197, 150, 139, 149, 38, 79, 210, 97, 23, 239,
    221, 191, 228, 92, 147, 211, 141, 158, 121, 2, 32, 170, 25, 91, 181, 222, 108, 45, 167, 123,
    197, 236, 165, 171, 155, 163, 127, 238, 27, 14, 156, 1, 24, 59, 162, 134, 100, 17, 97, 36, 97,
    81, 31, 167, 64, 174, 90, 150, 226, 145, 237, 232, 246, 16, 192, 190, 164, 160, 208, 85, 121,
    7, 87, 228, 63, 213, 149, 210, 33, 8, 139, 57, 73, 187, 126, 141, 116, 36, 59, 173, 196, 142,
    84, 45, 100, 60, 70, 164, 156, 172, 151, 238, 50, 97, 134, 50, 191, 32, 32, 141,
];

pub(crate) struct UntrustedServer {
    pub url: String,
    requests: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}
impl UntrustedServer {
    pub fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("https://{}", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        // Reuse the client's provider; do not install a process-wide default.
        let _ = agent_builder().unwrap();
        let provider = TLS_CONFIG
            .get()
            .unwrap()
            .as_ref()
            .unwrap()
            .crypto_provider()
            .clone();
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![rustls::pki_types::CertificateDer::from(CERT.to_vec())],
                rustls::pki_types::PrivatePkcs8KeyDer::from(TEST_ONLY_KEY.to_vec()).into(),
            )
            .unwrap();
        let config = Arc::new(config);
        let requests = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let count = requests.clone();
        let stopped = stop.clone();
        let worker = std::thread::spawn(move || {
            while !stopped.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        count.fetch_add(1, Ordering::Relaxed);
                        // Windows では accept した接続が待ち受け側の非ブロッキング設定を引き継ぐ。
                        stream.set_nonblocking(false).unwrap();
                        stream
                            .set_read_timeout(Some(Duration::from_secs(3)))
                            .unwrap();
                        stream
                            .set_write_timeout(Some(Duration::from_secs(3)))
                            .unwrap();
                        let mut connection = rustls::ServerConnection::new(config.clone()).unwrap();
                        while connection.is_handshaking() {
                            if connection.complete_io(&mut stream).is_err() {
                                break;
                            }
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(e) => panic!("loopback accept: {e}"),
                }
            }
        });
        Self {
            url,
            requests,
            stop,
            worker: Some(worker),
        }
    }
    pub fn assert_one_attempt(&self, error: &str) {
        assert_eq!(self.requests.load(Ordering::Relaxed), 1);
        assert_eq!(
            error,
            classify(&certificate_failure(
                rustls::CertificateError::UnknownIssuer
            ))
            .message
        );
    }
}
impl Drop for UntrustedServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.worker.take().unwrap().join().unwrap();
    }
}

fn certificate_failure(reason: rustls::CertificateError) -> ureq::Error {
    std::io::Error::other(rustls::Error::InvalidCertificate(reason)).into()
}

#[test]
fn platform_agent_rejects_untrusted_loopback_certificate() {
    let server = UntrustedServer::new();
    let agent = agent_builder()
        .unwrap()
        .try_proxy_from_env(false)
        .timeout(Duration::from_secs(15))
        .build();
    let error = agent.get(&server.url).call().unwrap_err();
    assert!(matches!(
        certificate_error(&error),
        Some(rustls::CertificateError::UnknownIssuer)
    ));
    let failure = classify(&error);
    assert!(!failure.retryable);
    server.assert_one_attempt(&failure.message);
}

#[test]
fn certificate_failure_classification_table() {
    use rustls::CertificateError::*;
    const ISSUER: &str = "接続先の証明書を確認できませんでした。会社や学校のネットワークでは、管理者が配布する証明書がこの PC に入っているか確認してください。(UnknownIssuer)";
    const TIME: &str = "接続先の証明書の有効期限を確認できませんでした。PC の日付と時刻が正しいか確認してください。(Expired)";
    let cases = [
        (UnknownIssuer, ISSUER),
        (Expired, TIME),
        (NotValidYet, TIME),
        (
            NotValidForName,
            "接続先の証明書に問題があるため、接続を中止しました。(NotValidForName)",
        ),
        (
            Revoked,
            "接続先の証明書に問題があるため、接続を中止しました。(Revoked)",
        ),
        (
            ExpiredContext {
                time: rustls::pki_types::UnixTime::since_unix_epoch(Duration::from_secs(2)),
                not_after: rustls::pki_types::UnixTime::since_unix_epoch(Duration::from_secs(1)),
            },
            TIME,
        ),
        (
            NotValidYetContext {
                time: rustls::pki_types::UnixTime::since_unix_epoch(Duration::from_secs(1)),
                not_before: rustls::pki_types::UnixTime::since_unix_epoch(Duration::from_secs(2)),
            },
            TIME,
        ),
    ];
    for (reason, expected) in cases {
        let failure = classify(&certificate_failure(reason));
        assert!(!failure.retryable);
        assert_eq!(failure.message, expected);
    }
    let transport: ureq::Error =
        std::io::Error::new(std::io::ErrorKind::ConnectionReset, "test reset").into();
    let failure = classify(&transport);
    assert!(failure.retryable);
    assert_eq!(failure.message, transport.to_string());
    for (code, retryable) in [
        (400, false),
        (404, false),
        (429, true),
        (500, true),
        (503, true),
    ] {
        let error = ureq::Error::Status(code, ureq::Response::new(code, "test", "").unwrap());
        let failure = classify(&error);
        assert_eq!(failure.retryable, retryable);
        assert_eq!(failure.message, error.to_string());
    }
}

#[test]
fn agents_share_one_tls_configuration() {
    agent_builder().unwrap();
    let first = TLS_CONFIG.get().unwrap().as_ref().unwrap().clone();
    agent_builder().unwrap();
    assert!(Arc::ptr_eq(
        &first,
        TLS_CONFIG.get().unwrap().as_ref().unwrap()
    ));
}

struct Exemption {
    path: &'static str,
    anchor: &'static str,
    occurrences: usize,
    reason: &'static str,
}
const EXEMPTIONS: &[Exemption] = &[
    Exemption {
        path: "src/https_client.rs",
        anchor: concat!("Ok(ureq::", "AgentBuilder::new().tls_config("),
        occurrences: 1,
        reason: "shared certificate policy owner",
    },
    Exemption {
        path: "src/clipboard_capture/fetch_tests.rs",
        anchor: concat!("ureq::", "AgentBuilder::new()"),
        occurrences: 1,
        reason: "plain HTTP loopback fixture",
    },
];

#[test]
fn raw_http_clients_require_explicit_exemptions() {
    fn collect(dir: &std::path::Path, files: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                collect(&path, files);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                files.push(path);
            }
        }
    }
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    collect(&root.join("src"), &mut files);
    collect(&root.join("tests"), &mut files);
    files.sort();
    let patterns: Vec<String> = [
        "AgentBuilder::new(",
        "AgentBuilder::default(",
        "Agent::new(",
        "Agent::default(",
        "agent(",
        "builder(",
        "get(",
        "post(",
        "put(",
        "delete(",
        "head(",
        "patch(",
        "request(",
        "request_url(",
    ]
    .iter()
    .map(|tail| ["ureq", "::", tail].concat())
    .collect();
    let mut counts = vec![0; EXEMPTIONS.len()];
    let mut violations = Vec::new();
    for path in files {
        let relative = path
            .strip_prefix(&root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        for (index, line) in std::fs::read_to_string(&path).unwrap().lines().enumerate() {
            if !patterns.iter().any(|pattern| line.contains(pattern)) {
                continue;
            }
            let matching: Vec<_> = EXEMPTIONS
                .iter()
                .enumerate()
                .filter(|(_, exemption)| {
                    relative == exemption.path
                        && line.contains(exemption.anchor)
                        && !exemption.reason.is_empty()
                })
                .collect();
            match matching.as_slice() {
                [(i, _)] => counts[*i] += 1,
                _ => violations.push(format!("{relative}:{}: {line}", index + 1)),
            }
        }
    }
    for (i, exemption) in EXEMPTIONS.iter().enumerate() {
        assert_eq!(
            counts[i], exemption.occurrences,
            "stale exemption: {} ({})",
            exemption.path, exemption.reason
        );
    }
    assert!(
        violations.is_empty(),
        "HTTP clients must use https_client:\n{}",
        violations.join("\n")
    );
}
