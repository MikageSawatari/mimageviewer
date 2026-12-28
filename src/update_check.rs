//! 起動時 / 定期的なバージョン更新チェック。
//!
//! GitHub Releases API (`/releases/latest`) を叩き、`tag_name` が現バージョンより
//! 新しければユーザーに通知する。通信は **バックグラウンドスレッドで非同期に実行**
//! し、UI スレッドは結果ハンドルを poll するだけ。失敗時は silent fail (オフライン
//! 環境でユーザーを煩わせないため)。
//!
//! ## バージョン比較
//! - mIV のリリースタグは `v0.8.1` 形式 (先頭 `v` + semver)。`semver::Version::parse`
//!   は `v` を受け付けないので strip してから比較する。
//! - リリース名 (`name`) は人間向けで信頼しない。判定は `tag_name` のみで行う。
//!
//! ## レート制限
//! - GitHub の未認証 API は IP あたり 60 req/h。1 ユーザーが 1 起動 + 24h ごとに 1 回
//!   なので余裕がある。`User-Agent` ヘッダ必須 (TOS 規定)。
//!
//! ## ユーザー設定
//! - `settings.update_check_enabled` (既定 ON) で全体 ON/OFF
//! - `settings.update_check_dismissed_version` で「このバージョンの通知は出さない」
//!   ユーザーが skip 選択した tag を覚える
//!
//! ## 「強制チェック」と auto チェックの違い
//! - auto: `update_check_enabled=false` なら走らない。失敗は silent
//! - manual (環境設定の「今すぐ確認」など): フラグ無視で常に走る。失敗を UI で表示

use std::sync::mpsc;
use std::time::Duration;

const RELEASES_LATEST_URL: &str =
    "https://api.github.com/repos/MikageSawatari/mimageviewer/releases/latest";
const RELEASES_PAGE_URL: &str = "https://github.com/MikageSawatari/mimageviewer/releases/latest";

/// 更新チェック結果。
#[derive(Clone, Debug)]
pub struct UpdateInfo {
    /// GitHub の `tag_name` (例: `"v0.8.2"`)
    pub latest_tag: String,
    /// `tag_name` から `v` を剥がして parse した semver
    pub latest_version: semver::Version,
    /// リリースページ URL (ブラウザで開く先)
    pub release_url: String,
    /// changelog 本文 (Markdown)。長い場合があるので UI で折りたたむ
    pub body: String,
    /// 現在の実行中バージョンより新しいか
    pub is_newer: bool,
}

/// バックグラウンドで GitHub に問い合わせる。結果は Receiver で 1 回だけ送信される。
///
/// `current_version` は `env!("CARGO_PKG_VERSION")` の値 (例: `"0.8.1"`) を渡す。
/// 内部で semver parse して比較する。
///
/// スレッド起動自体に失敗した場合は `Err` を返す。manual チェックの呼び出し側は
/// その場でエラー UI を出せるようにするため、silent fail にしない。
pub fn spawn_check(
    current_version: &str,
) -> Result<mpsc::Receiver<Result<UpdateInfo, String>>, String> {
    let (tx, rx) = mpsc::channel();
    let current = current_version.to_string();
    std::thread::Builder::new()
        .name("update-check".into())
        .spawn(move || {
            let result = perform_check(&current);
            let _ = tx.send(result);
        })
        .map_err(|e| format!("spawn update-check thread: {e}"))?;
    Ok(rx)
}

fn perform_check(current_version: &str) -> Result<UpdateInfo, String> {
    let current = semver::Version::parse(current_version)
        .map_err(|e| format!("current version parse: {e}"))?;
    let user_agent = format!("mImageViewer/{current_version}");
    // Windows の失効確認に約 10 秒かかる場合に備え、全体の期限に余裕を持たせる。
    // 接続できないときの待ちは従来どおり 10 秒に保つ。
    let resp = crate::https_client::agent_builder()?
        .timeout_connect(Duration::from_secs(10))
        .build()
        .get(RELEASES_LATEST_URL)
        .set("User-Agent", &user_agent)
        .set("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(25))
        .call()
        .map_err(|e| {
            let failure = crate::https_client::classify(&e);
            if matches!(e, ureq::Error::Transport(_)) && !failure.retryable {
                failure.message
            } else {
                format!("http: {e}")
            }
        })?;
    let json: serde_json::Value = resp.into_json().map_err(|e| format!("json: {e}"))?;
    parse_release_json(&current, &json)
}

/// GitHub Releases API のレスポンス JSON から `UpdateInfo` を作る純関数。
/// ネットワーク I/O から切り離しているのは単体テスト容易性のため。
///
/// - `tag_name` 必須 (欠落で Err)。先頭 `v` は剥がして semver parse
/// - `html_url` 欠落時はリリース一覧ページへフォールバック
/// - `body` は 8KB で打ち切り (UTF-8 char 境界で安全に切る)
fn parse_release_json(
    current: &semver::Version,
    json: &serde_json::Value,
) -> Result<UpdateInfo, String> {
    let tag = json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .ok_or("missing tag_name")?
        .to_string();
    let url = json
        .get("html_url")
        .and_then(|v| v.as_str())
        .unwrap_or(RELEASES_PAGE_URL)
        .to_string();
    // 大きい release notes (数十KB級) を全期間メモリに残さないよう先頭 8KB で打ち切る。
    // ダイアログの ScrollArea でも全文を見せる用途ではなく、概要が分かれば十分。
    const BODY_CAP: usize = 8 * 1024;
    let body = json
        .get("body")
        .and_then(|v| v.as_str())
        .map(|s| {
            if s.len() <= BODY_CAP {
                s.to_string()
            } else {
                // char 境界で切る (UTF-8 安全)
                let mut end = BODY_CAP;
                while end > 0 && !s.is_char_boundary(end) {
                    end -= 1;
                }
                let mut t = s[..end].to_string();
                t.push_str("\n…(以下省略、リリースページ参照)");
                t
            }
        })
        .unwrap_or_default();
    let stripped = tag.strip_prefix('v').unwrap_or(&tag);
    let latest = semver::Version::parse(stripped).map_err(|e| format!("tag '{tag}' parse: {e}"))?;
    let is_newer = latest > *current;
    Ok(UpdateInfo {
        latest_tag: tag,
        latest_version: latest,
        release_url: url,
        body,
        is_newer,
    })
}

/// リリースページの URL (失敗時のフォールバック / 環境設定の「リリース履歴」リンク用)。
pub fn releases_page_url() -> &'static str {
    RELEASES_PAGE_URL
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn current_version_parses() {
        // env!() の値が semver として valid であることを担保 (リリースで失敗しないように)
        let v = env!("CARGO_PKG_VERSION");
        semver::Version::parse(v).unwrap();
    }

    #[test]
    fn newer_tag_detection() {
        let cur = semver::Version::parse("0.8.1").unwrap();
        let newer = semver::Version::parse("0.8.2").unwrap();
        let same = semver::Version::parse("0.8.1").unwrap();
        let older = semver::Version::parse("0.7.9").unwrap();
        assert!(newer > cur);
        assert!(!(same > cur));
        assert!(!(older > cur));
    }

    #[test]
    fn tag_with_v_prefix_strips() {
        let tag = "v1.2.3";
        let stripped = tag.strip_prefix('v').unwrap_or(tag);
        semver::Version::parse(stripped).unwrap();
    }

    fn cur(s: &str) -> semver::Version {
        semver::Version::parse(s).unwrap()
    }

    #[test]
    fn parse_v_prefix_newer() {
        let info = parse_release_json(
            &cur("0.8.1"),
            &json!({
                "tag_name": "v0.8.2",
                "html_url": "https://example.com/r/v0.8.2",
                "body": "changelog",
            }),
        )
        .unwrap();
        assert_eq!(info.latest_tag, "v0.8.2");
        assert_eq!(info.latest_version, cur("0.8.2"));
        assert_eq!(info.release_url, "https://example.com/r/v0.8.2");
        assert_eq!(info.body, "changelog");
        assert!(info.is_newer);
    }

    #[test]
    fn parse_no_v_prefix() {
        let info = parse_release_json(
            &cur("0.8.1"),
            &json!({ "tag_name": "0.8.2", "html_url": "x", "body": "" }),
        )
        .unwrap();
        assert_eq!(info.latest_tag, "0.8.2");
        assert!(info.is_newer);
    }

    #[test]
    fn parse_same_version_not_newer() {
        let info = parse_release_json(
            &cur("0.8.1"),
            &json!({ "tag_name": "v0.8.1", "html_url": "x", "body": "" }),
        )
        .unwrap();
        assert!(!info.is_newer);
    }

    #[test]
    fn parse_older_version_not_newer() {
        let info = parse_release_json(
            &cur("0.8.1"),
            &json!({ "tag_name": "v0.7.9", "html_url": "x", "body": "" }),
        )
        .unwrap();
        assert!(!info.is_newer);
    }

    #[test]
    fn parse_missing_tag_name_errs() {
        let err =
            parse_release_json(&cur("0.8.1"), &json!({ "html_url": "x", "body": "" })).unwrap_err();
        assert!(err.contains("tag_name"));
    }

    #[test]
    fn parse_invalid_tag_errs() {
        let err = parse_release_json(
            &cur("0.8.1"),
            &json!({ "tag_name": "not-a-version", "html_url": "x", "body": "" }),
        )
        .unwrap_err();
        assert!(err.contains("not-a-version"));
    }

    #[test]
    fn parse_missing_html_url_falls_back() {
        let info = parse_release_json(&cur("0.8.1"), &json!({ "tag_name": "v0.8.2", "body": "" }))
            .unwrap();
        assert_eq!(info.release_url, RELEASES_PAGE_URL);
    }

    #[test]
    fn parse_long_body_truncated_with_ellipsis() {
        // 9KB の ASCII 本文を投げて 8KB + 省略マーカーに丸まることを確認
        let long = "a".repeat(9 * 1024);
        let info = parse_release_json(
            &cur("0.8.1"),
            &json!({ "tag_name": "v0.8.2", "html_url": "x", "body": long }),
        )
        .unwrap();
        assert!(info.body.len() < 9 * 1024);
        assert!(info.body.ends_with("(以下省略、リリースページ参照)"));
    }

    #[test]
    fn parse_long_body_utf8_safe_truncation() {
        // 4 バイト UTF-8 (絵文字) を 8KB 境界に挟んでも panic しないこと
        let mut s = String::new();
        while s.len() < 9 * 1024 {
            s.push_str("あ"); // 3 バイト UTF-8
        }
        let info = parse_release_json(
            &cur("0.8.1"),
            &json!({ "tag_name": "v0.8.2", "html_url": "x", "body": s }),
        )
        .unwrap();
        // truncate せずに valid UTF-8 であること (str 化できれば OK)
        assert!(info.body.is_char_boundary(info.body.len()));
    }
}
