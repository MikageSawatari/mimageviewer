//! Shared HTTPS certificate policy. Construct and use agents on workers only.
use rustls_platform_verifier::BuilderVerifierExt;
use std::error::Error;
use std::sync::{Arc, OnceLock};

static TLS_CONFIG: OnceLock<Result<Arc<rustls::ClientConfig>, String>> = OnceLock::new();

pub(crate) fn agent_builder() -> Result<ureq::AgentBuilder, String> {
    let config = TLS_CONFIG.get_or_init(|| {
        // Use the same ring provider as ureq 2, keeping a single crypto implementation.
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()
            .map_err(|e| format!("TLS の設定を作成できませんでした: {e}"))?
            .with_platform_verifier()
            .map_err(|e| format!("TLS の設定を作成できませんでした: {e}"))?
            .with_no_client_auth();
        Ok(Arc::new(config))
    });
    Ok(ureq::AgentBuilder::new().tls_config(config.clone()?))
}

pub(crate) struct Failure {
    pub message: String,
    pub retryable: bool,
}

/// Inspect typed causes, including the TLS error wrapped inside an io::Error.
fn certificate_error<'a>(error: &'a (dyn Error + 'static)) -> Option<&'a rustls::CertificateError> {
    if let Some(rustls::Error::InvalidCertificate(reason)) = error.downcast_ref::<rustls::Error>() {
        return Some(reason);
    }
    if let Some(inner) = error
        .downcast_ref::<std::io::Error>()
        .and_then(|e| e.get_ref())
    {
        if let Some(reason) = certificate_error(inner) {
            return Some(reason);
        }
    }
    error.source().and_then(certificate_error)
}

pub(crate) fn classify(error: &ureq::Error) -> Failure {
    if let Some(reason) = certificate_error(error) {
        use rustls::CertificateError;
        let message = match reason {
            CertificateError::UnknownIssuer => "接続先の証明書を確認できませんでした。会社や学校のネットワークでは、管理者が配布する証明書がこの PC に入っているか確認してください。(UnknownIssuer)".into(),
            CertificateError::Expired | CertificateError::NotValidYet
            | CertificateError::ExpiredContext { .. } | CertificateError::NotValidYetContext { .. } => "接続先の証明書の有効期限を確認できませんでした。PC の日付と時刻が正しいか確認してください。(Expired)".into(),
            other => format!("接続先の証明書に問題があるため、接続を中止しました。({})", certificate_reason(other)),
        };
        return Failure {
            message,
            retryable: false,
        };
    }
    Failure {
        message: error.to_string(),
        retryable: match error {
            ureq::Error::Transport(_) => true,
            ureq::Error::Status(code, _) => (500..600).contains(code) || *code == 429,
        },
    }
}

fn certificate_reason(reason: &rustls::CertificateError) -> String {
    // Debug contains the stable variant name; omit potentially long context details.
    format!("{reason:?}")
        .split([' ', '(', '{'])
        .next()
        .unwrap_or("InvalidCertificate")
        .to_owned()
}

#[cfg(test)]
pub(crate) mod tests;
