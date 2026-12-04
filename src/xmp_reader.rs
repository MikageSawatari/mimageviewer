//! XMP メタデータ読み取り (mXD との連携用)。
//!
//! mXD (mxdownloader) が X/Twitter から保存したメディアファイルには、XMP RDF/XML
//! パケットに `xtw:` カスタム名前空間 (`https://mXDownloader.app/ns/x-twitter/1.0/`)
//! で tweet URL / 投稿者 / 本文 / スレッド情報等が埋め込まれている。
//!
//! このモジュールは JPEG APP1 / PNG iTXt・tEXt / WebP XMP chunk から XMP パケットを取り出し、`xtw:*`
//! と必要最小限の `dc:*` プロパティだけを拾って [`XmpTweetInfo`] を返す。
//! フル機能の汎用 XMP パーサーではない。詳細仕様は
//! `C:/home/mxdownloader/docs/miv-integration.md` 参照。
//! path は見出し・keyword・XMP payload を部分読みし、画像本体は seek で飛ばす。
//! bytes も Cursor 経由で同じ走査を使う。fallback は先頭 512KB 以内、かつ
//! JPEG/PNG/WebP では探索中に到達した最初の画像データの手前に限定する。
//! PNG tEXt は iTXt と範囲限定 fallback の後で、本文全体から packet を切り出す。

use quick_xml::XmlVersion;
use quick_xml::events::Event;
use quick_xml::reader::NsReader;
use std::collections::HashMap;
use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::path::Path;

/// mXD が `xtw:` 名前空間で埋め込む X/Twitter 情報。
///
/// 全フィールド optional — mXD が書き忘れたり、将来追加されるフィールドを
/// 互換性を壊さず受け入れるため。UI は `tweet_id` の有無でセクション表示を判定。
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct XmpTweetInfo {
    pub tweet_id: Option<String>,
    pub tweet_url: Option<String>,
    pub author_screen_name: Option<String>,
    pub author_id: Option<String>,
    pub author_display_name: Option<String>,
    pub author_url: Option<String>,
    /// ISO-8601 w/ offset (例: "2026:04:16 04:09:58.0000000+00:00")。整形は UI 側。
    pub posted_at: Option<String>,
    pub discovered_at: Option<String>,
    /// "Likes" または "Bookmarks"
    pub source: Option<String>,
    pub conversation_id: Option<String>,
    pub thread_part: Option<u32>,
    pub media_index: Option<u32>,
    pub media_count: Option<u32>,
    pub quoted_by_tweet_id: Option<String>,
    pub quoted_by_url: Option<String>,
    pub quoted_by_screen_name: Option<String>,
    pub quoted_by_author_id: Option<String>,
    pub quoted_by_author_display_name: Option<String>,
    /// `dc:description` (本文)
    pub description: Option<String>,
    /// `dc:creator` (投稿者表記、通常は `"{DisplayName} (@{screen})"`)
    pub creator: Option<String>,
}

impl XmpTweetInfo {
    /// 少なくとも `tweet_id` があれば有効。
    pub fn is_populated(&self) -> bool {
        self.tweet_id.is_some()
    }
}

/// mXD の xtw 名前空間 URI。**case-sensitive で完全一致**。
const XTW_NAMESPACE: &[u8] = b"https://mXDownloader.app/ns/x-twitter/1.0/";
#[cfg(test)]
pub(crate) fn post_packet_for_agent_test() -> Vec<u8> {
    format!(
        "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"><rdf:Description xmlns:xtw=\"{}\" xtw:TweetId=\"123\" xtw:TweetUrl=\"https://example.com/post/123\" xtw:AuthorDisplayName=\"Author\"/></rdf:RDF></x:xmpmeta>",
        std::str::from_utf8(XTW_NAMESPACE).unwrap()
    ).into_bytes()
}
/// dc の名前空間 URI。
const DC_NAMESPACE: &[u8] = b"http://purl.org/dc/elements/1.1/";
const XMP_NAMESPACE: &[u8] = b"http://ns.adobe.com/xap/1.0/";

// ---------------------------------------------------------------------------
// 公開 API
// ---------------------------------------------------------------------------

/// 拡張子を小文字 ASCII で取り出す。拡張子なし / 非 UTF-8 なら None。
fn lowercase_ext(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
}

/// mXD が出力し得るコンテナ形式 — XMP が入っている可能性がある拡張子だけ許可。
/// BMP / RAW / AVIF 等は mXD の出力対象外 + 当モジュールで解釈できないので
/// 無駄なファイル読み出しを避けるため早期に弾く。
fn extension_might_have_xmp(path: &Path) -> bool {
    matches!(
        lowercase_ext(path).as_deref(),
        // webp: writer は WebP に XMP を書ける (xmp_writer の RIFF/VP8X 経路) ので、reader も
        // 受け付けないと書いたタグ/レーティングを読み戻せない (v1.0.0 データ整合性レビュー DI-3)。
        Some("jpg" | "jpeg" | "jfif" | "png" | "tif" | "tiff" | "mp4" | "mov" | "m4v" | "webp")
    )
}

/// パスから読み取って [`XmpTweetInfo`] を返す。
/// XMP パケットが無い / `xtw:*` プロパティが無い場合は None。
///
/// **フォーマット別の読み込み戦略**:
/// - Magic が JPEG / PNG / WebP: 見出しと XMP payload を部分読みし、他は seek。
///   JPEG は SOS で終了し、PNG / WebP は画像データより後ろの XMP も探す。
///   fallback は最初に到達した画像データの手前、最大 512KB。
/// - MP4 / MOV / M4V / TIFF: 先頭 [`FALLBACK_SCAN_LIMIT`] バイトだけを fallback で探す。
/// 部分読みでも I/O を伴うため worker から呼ぶこと。
pub fn read_tweet_info(path: &Path) -> Option<XmpTweetInfo> {
    read_tweet_info_counted(path).info
}

/// Agent-only bounded reader. Unlike the UI entrance, I/O, cancellation and
/// budget failures remain errors, so they cannot be cached as "no post".
pub(crate) fn read_tweet_info_for_agent(
    path: &Path,
    interrupted: &impl Fn() -> bool,
) -> io::Result<Option<XmpTweetInfo>> {
    if interrupted() {
        return Err(io::ErrorKind::Interrupted.into());
    }
    if !extension_might_have_xmp(path) {
        return Ok(None);
    }
    let file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    read_agent_tweet(file, len, interrupted)
}

pub(crate) fn read_tweet_info_from_bytes_for_agent(
    bytes: &[u8],
    interrupted: &impl Fn() -> bool,
) -> io::Result<Option<XmpTweetInfo>> {
    read_agent_tweet(Cursor::new(bytes), bytes.len() as u64, interrupted)
}

fn read_agent_tweet(
    inner: impl Read + Seek,
    len: u64,
    interrupted: &impl Fn() -> bool,
) -> io::Result<Option<XmpTweetInfo>> {
    let mut reader = XmpPacketReader {
        inner,
        len,
        bytes_read: 0,
        limits: Some(AgentXmpLimits {
            interrupted,
            candidates: 0,
        }),
    };
    let packet = reader.extract(true)?;
    reader.check_interrupted()?;
    Ok(packet
        .as_deref()
        .and_then(parse_xmp)
        .filter(XmpTweetInfo::is_populated))
}

pub(crate) struct XmpTweetRead {
    pub info: Option<XmpTweetInfo>,
    pub bytes_read: u64,
}

/// `read_tweet_info` と同じ読み取りを行い、perf 計装用に実際にバッファへ
/// 読み込んだバイト数も返す。
/// 共通入口が I/O エラーを返した場合は XMP なし・計数 0 とする。
pub(crate) fn read_tweet_info_counted(path: &Path) -> XmpTweetRead {
    if !extension_might_have_xmp(path) {
        return XmpTweetRead {
            info: None,
            bytes_read: 0,
        };
    }
    let read = read_xmp_packet_from_path(path).unwrap_or_default();
    XmpTweetRead {
        info: read.packet.as_deref().and_then(parse_xmp),
        bytes_read: read.bytes_read,
    }
}

/// バイト列版 (ZIP 内画像などで使用)。拡張子で事前フィルタできないので、
/// マジックバイトで JPEG / PNG / ISO BMFF 系かどうかを判別してから parse に進む。
pub fn read_tweet_info_from_bytes(bytes: &[u8]) -> Option<XmpTweetInfo> {
    let xmp = read_xmp_packet_from_bytes(bytes)?;
    let info = parse_xmp(&xmp)?;
    if info.is_populated() {
        Some(info)
    } else {
        None
    }
}

/// XMP 由来の各パース結果をまとめて返す bundle 型。
/// `xtw:*` (mXD X/Twitter) と GPano パノラマプロパティはどちらも同じ XMP packet を
/// 参照するため、1 回の部分読み・パケット抽出で両方を取り出して
/// I/O を半減する (Codex P2 第 19 ラウンド)。
#[derive(Clone, Debug, Default)]
pub struct XmpReadBundle {
    pub tweet: Option<XmpTweetInfo>,
    pub panorama: Option<XmpPanoramaInfo>,
}

/// パスから XMP 関連情報をまとめて読む。`read_tweet_info` + `read_panorama_info`
/// と等価だが、I/O とパケット抽出を **1 回** で済ます (Codex P2 第 19 ラウンド)。
///
/// 戦略は [`read_tweet_info`] と同じ:
/// - Magic が JPEG / PNG / WebP: 見出し・XMP payload の部分読み
/// - MP4 / MOV / M4V / TIFF: 先頭 [`FALLBACK_SCAN_LIMIT`] バイトの fallback
pub fn read_xmp_bundle(path: &Path) -> XmpReadBundle {
    if !extension_might_have_xmp(path) {
        return XmpReadBundle::default();
    }
    let read = read_xmp_packet_from_path(path).unwrap_or_default();
    read.packet
        .as_deref()
        .map(parse_xmp_bundle)
        .unwrap_or_default()
}

/// バイト列版。共通の `read_xmp_packet_from_bytes` で magic 判定・抽出を 1 回だけ行い、
/// tweet と panorama の両パーサへ同じ packet を渡す。
pub fn read_xmp_bundle_from_bytes(bytes: &[u8]) -> XmpReadBundle {
    let Some(packet) = read_xmp_packet_from_bytes(bytes) else {
        return XmpReadBundle::default();
    };
    // 各パーサに XMP packet を共有させる
    parse_xmp_bundle(&packet)
}

fn parse_xmp_bundle(packet: &[u8]) -> XmpReadBundle {
    let tweet = parse_xmp(packet).filter(|t| t.is_populated());
    let panorama = parse_gpano(packet).filter(|p| p.is_populated());
    XmpReadBundle { tweet, panorama }
}

/// XMP が入り得るコンテナのマジックバイトか判定。
pub(crate) fn has_xmp_capable_magic(bytes: &[u8]) -> bool {
    if bytes.starts_with(&[0xFF, 0xD8]) {
        return true; // JPEG
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return true; // PNG
    }
    // ISO BMFF (MP4/MOV/HEIC): 4バイト長 + "ftyp"
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        return true;
    }
    // TIFF: "II*\0" (LE) or "MM\0*" (BE)
    if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        return true;
    }
    // WebP (RIFF container): "RIFF" + 4byte size + "WEBP" (v1.0.0 データ整合性レビュー DI-3)
    if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        return true;
    }
    false
}

// ---------------------------------------------------------------------------
// XMP パケット抽出 (JPEG APP1 / PNG iTXt / fallback)
// ---------------------------------------------------------------------------

/// 部分読みで抽出した packet と、実際に読んだバイト数。
#[derive(Default)]
pub(crate) struct XmpPacketRead {
    pub packet: Option<Vec<u8>>,
    pub bytes_read: u64,
}

/// Magic で形式を判定し、見出しと XMP payload だけを読む共通 path 入口。
/// ファイル長は open 直後に固定し、壊れた範囲は I/O 前に判定する。
/// open / seek / read の失敗は呼び出し側へ返す。
pub(crate) fn read_xmp_packet_from_path(path: &Path) -> io::Result<XmpPacketRead> {
    let file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let mut reader = XmpPacketReader {
        inner: file,
        len,
        bytes_read: 0,
        limits: None,
    };
    let packet = reader.extract(true)?;
    Ok(XmpPacketRead {
        packet,
        bytes_read: reader.bytes_read,
    })
}

/// bytes 版も path 版と同じ Read + Seek の走査を使う。
/// この内部抽出関数は従来どおり未知 magic の raw fallback も許可する。
/// 公開 API の magic ゲートは `read_xmp_packet_from_bytes` が同じ走査内で行う。
#[cfg(test)]
pub(crate) fn extract_xmp_packet(bytes: &[u8]) -> Option<Vec<u8>> {
    extract_xmp_packet_from_bytes(bytes, false)
}

fn read_xmp_packet_from_bytes(bytes: &[u8]) -> Option<Vec<u8>> {
    extract_xmp_packet_from_bytes(bytes, true)
}

fn extract_xmp_packet_from_bytes(bytes: &[u8], gate_magic: bool) -> Option<Vec<u8>> {
    XmpPacketReader {
        inner: Cursor::new(bytes),
        len: bytes.len() as u64,
        bytes_read: 0,
        limits: None,
    }
    .extract(gate_magic)
    .ok()
    .flatten()
}

/// packet が無ければ image_start より前だけを fallback で探す。
/// 画像の見出しへ到達する前に探索終了した場合はファイル長を使う。
#[derive(Default)]
struct XmpScan {
    packet: Option<Vec<u8>>,
    image_start: Option<u64>,
    /// File order; read these bodies only after the bounded fallback misses.
    png_text_ranges: Vec<(u64, u64)>,
}

const AGENT_XMP_READ_BUDGET: u64 = 8 * 1024 * 1024;
const AGENT_XMP_PACKET_LIMIT: u64 = 4 * 1024 * 1024;
const AGENT_XMP_CANDIDATE_LIMIT: usize = 64;

struct AgentXmpLimits<'a> {
    interrupted: &'a dyn Fn() -> bool,
    candidates: usize,
}

struct XmpPacketReader<'a, R> {
    inner: R,
    len: u64,
    bytes_read: u64,
    limits: Option<AgentXmpLimits<'a>>,
}

impl<R: Read + Seek> XmpPacketReader<'_, R> {
    fn check_interrupted(&self) -> io::Result<()> {
        if self
            .limits
            .as_ref()
            .is_some_and(|limits| (limits.interrupted)())
        {
            return Err(io::ErrorKind::Interrupted.into());
        }
        Ok(())
    }

    fn candidate(&mut self) -> io::Result<()> {
        self.check_interrupted()?;
        if let Some(limits) = &mut self.limits {
            limits.candidates += 1;
            if limits.candidates > AGENT_XMP_CANDIDATE_LIMIT {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "XMP candidate budget exceeded",
                ));
            }
        }
        Ok(())
    }

    /// seek で飛ばした分を含めず、実際の Read の戻り値だけを数える。
    fn read_at(&mut self, pos: u64, mut buf: &mut [u8]) -> io::Result<()> {
        self.check_interrupted()?;
        if self.limits.is_some()
            && buf.len() as u64 > AGENT_XMP_READ_BUDGET.saturating_sub(self.bytes_read)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "XMP read budget exceeded",
            ));
        }
        self.inner.seek(SeekFrom::Start(pos))?;
        while !buf.is_empty() {
            self.check_interrupted()?;
            match self.inner.read(buf) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => {
                    self.bytes_read += n as u64;
                    buf = &mut buf[n..];
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    fn read_vec_at(&mut self, pos: u64, len: u64) -> io::Result<Vec<u8>> {
        self.check_interrupted()?;
        if self.limits.is_some()
            && (len > AGENT_XMP_PACKET_LIMIT
                || len > AGENT_XMP_READ_BUDGET.saturating_sub(self.bytes_read))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "XMP packet/read budget exceeded",
            ));
        }
        let len = usize::try_from(len).map_err(|_| io::ErrorKind::OutOfMemory)?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(len)
            .map_err(|_| io::ErrorKind::OutOfMemory)?;
        bytes.resize(len, 0);
        self.read_at(pos, &mut bytes)?;
        Ok(bytes)
    }

    fn extract(&mut self, gate_magic: bool) -> io::Result<Option<Vec<u8>>> {
        let mut head = [0; 12];
        let head_len = self.len.min(12) as usize;
        self.read_at(0, &mut head[..head_len])?;
        let head = &head[..head_len];
        if gate_magic && !has_xmp_capable_magic(head) {
            return Ok(None);
        }
        let scan = if head.starts_with(&[0xff, 0xd8]) {
            self.scan_jpeg()?
        } else if head.starts_with(b"\x89PNG\r\n\x1a\n") {
            self.scan_png()?
        } else if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP") {
            self.scan_webp()?
        } else {
            XmpScan::default()
        };
        if scan.packet.is_some() {
            return Ok(scan.packet);
        }
        let end = scan
            .image_start
            .unwrap_or(self.len)
            .min(FALLBACK_SCAN_LIMIT as u64);
        let bytes = self.read_vec_at(0, end)?;
        if let Some(packet) = extract_xmp_fallback(&bytes) {
            return Ok(Some(packet));
        }
        for (start, length) in scan.png_text_ranges {
            self.check_interrupted()?;
            let text = self.read_vec_at(start, length)?;
            if let Some(packet) = extract_xmp_xml(&text) {
                return Ok(Some(packet));
            }
        }
        Ok(None)
    }

    fn scan_jpeg(&mut self) -> io::Result<XmpScan> {
        const XMP_ID: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
        let mut pos = 2;
        while self.len - pos >= 4 {
            let mut marker = [0; 2];
            self.read_at(pos, &mut marker)?;
            if marker[0] != 0xff {
                break;
            }
            if marker[1] == 0xda {
                return Ok(XmpScan {
                    image_start: Some(pos),
                    ..XmpScan::default()
                });
            }
            pos += 2;
            if matches!(marker[1], 0xd8 | 0xd9 | 0xd0..=0xd7) {
                continue;
            }
            let mut length = [0; 2];
            self.read_at(pos, &mut length)?;
            let length = u64::from(u16::from_be_bytes(length));
            if length < 2 || length > self.len - pos {
                break;
            }
            if marker[1] == 0xe1 && length - 2 >= XMP_ID.len() as u64 {
                let mut id = [0; 29];
                self.read_at(pos + 2, &mut id)?;
                if id == XMP_ID {
                    self.candidate()?;
                    return Ok(XmpScan {
                        packet: Some(self.read_vec_at(
                            pos + 2 + id.len() as u64,
                            length - 2 - id.len() as u64,
                        )?),
                        ..XmpScan::default()
                    });
                }
            }
            pos += length;
        }
        Ok(XmpScan::default())
    }

    fn scan_png(&mut self) -> io::Result<XmpScan> {
        let mut pos = 8;
        let mut scan = XmpScan::default();
        // Record tEXt locations without making them a structural result.
        // iTXt and the legacy bounded fallback both take priority over tEXt.
        while self.len - pos >= 8 {
            let mut header = [0; 8];
            self.read_at(pos, &mut header)?;
            let length = u64::from(u32::from_be_bytes(header[..4].try_into().unwrap()));
            let kind = &header[4..];
            if kind == b"IDAT" {
                scan.image_start.get_or_insert(pos);
            }
            let data_start = pos + 8;
            if self.len - data_start < 4 || length > self.len - data_start - 4 {
                break;
            }
            if matches!(kind, b"iTXt" | b"tEXt") {
                let mut prefix = [0; 80];
                let prefix_len = length.min(80) as usize;
                self.read_at(data_start, &mut prefix[..prefix_len])?;
                if let Some(kw_end) = prefix[..prefix_len].iter().position(|&b| b == 0)
                    && &prefix[..kw_end] == b"XML:com.adobe.xmp"
                {
                    self.candidate()?;
                    let text_start = data_start + kw_end as u64 + 1;
                    let rest_len = length - kw_end as u64 - 1;
                    if self.limits.is_some() && rest_len > AGENT_XMP_PACKET_LIMIT {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "XMP packet budget exceeded",
                        ));
                    }
                    if kind == b"tEXt" {
                        scan.png_text_ranges.push((text_start, rest_len));
                    } else {
                        let rest = self.read_vec_at(text_start, rest_len)?;
                        scan.packet = parse_xmp_itxt(&rest).map(<[u8]>::to_vec);
                        return Ok(scan);
                    }
                }
            } else if kind == b"IEND" {
                break;
            }
            pos = data_start + length + 4;
        }
        Ok(scan)
    }

    fn scan_webp(&mut self) -> io::Result<XmpScan> {
        let mut pos = 12;
        let mut scan = XmpScan::default();
        while pos <= self.len && self.len - pos >= 8 {
            let mut header = [0; 8];
            self.read_at(pos, &mut header)?;
            let kind = &header[..4];
            let size = u64::from(u32::from_le_bytes(header[4..].try_into().unwrap()));
            if matches!(kind, b"VP8 " | b"VP8L" | b"ALPH" | b"ANMF") {
                scan.image_start.get_or_insert(pos);
            }
            let start = pos + 8;
            if size > self.len - start {
                break;
            }
            if kind == b"XMP " {
                self.candidate()?;
                scan.packet = Some(self.read_vec_at(start, size)?);
                return Ok(scan);
            }
            pos = start + size + (size & 1);
        }
        Ok(scan)
    }
}

/// compression flag + method + language\0 + translated keyword\0 + text.
/// Preserve the legacy structure validation even for compressed iTXt.
fn parse_xmp_itxt(rest: &[u8]) -> Option<&[u8]> {
    if rest.len() < 2 {
        return None;
    }
    let after = &rest[2..];
    let lang_end = after.iter().position(|&b| b == 0)?;
    let after_lang = &after[lang_end + 1..];
    let trans_end = after_lang.iter().position(|&b| b == 0)?;
    (rest[0] == 0).then_some(&after_lang[trans_end + 1..])
}

// Frozen pre-partial-read implementation: differential tests must not share
// the new container walkers or iTXt header parser with this oracle.
#[cfg(test)]
fn legacy_extract_xmp_packet(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.starts_with(&[0xFF, 0xD8]) {
        // JPEG
        if let Some(xmp) = legacy_extract_xmp_from_jpeg(bytes) {
            return Some(xmp);
        }
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        // PNG
        if let Some(xmp) = legacy_extract_xmp_from_png(bytes) {
            return Some(xmp);
        }
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        // WebP (RIFF): "XMP " チャンクのペイロードが XMP packet (v1.0.0 データ整合性レビュー DI-3)
        if let Some(xmp) = legacy_extract_xmp_from_webp(bytes) {
            return Some(xmp);
        }
    }
    // フォールバック: ファイル先頭 256KB から <x:xmpmeta ... </x:xmpmeta> を切り出す。
    // MP4 / TIFF 等の未対応形式にも対応するため。
    legacy_extract_xmp_fallback(bytes)
}

/// WebP (RIFF) コンテナを走査して "XMP " チャンクのペイロード (XMP packet) を返す。
/// xmp_writer の RIFF 書き込み経路と対になる読み取り側 (DI-3)。チャンクは
/// 4byte FourCC + 4byte LE size + payload で、size が奇数なら 1byte padding が続く。
#[cfg(test)]
fn legacy_extract_xmp_from_webp(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() < 12 || !bytes.starts_with(b"RIFF") || &bytes[8..12] != b"WEBP" {
        return None;
    }
    let mut pos = 12usize;
    while pos + 8 <= bytes.len() {
        let fourcc = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        let payload_start = pos + 8;
        let payload_end = payload_start.checked_add(size)?;
        if payload_end > bytes.len() {
            break; // 壊れた / 切り詰められたチャンク
        }
        if fourcc == b"XMP " {
            return Some(bytes[payload_start..payload_end].to_vec());
        }
        // 次チャンクへ。奇数サイズは 1byte padding を跨ぐ。
        pos = payload_end + (size & 1);
    }
    None
}

/// JPEG APP1 セグメントから Adobe XMP パケットを探す。
/// Standard XMP は "http://ns.adobe.com/xap/1.0/\0" プレフィクス付き。
/// ExtendedXMP (>64KB) はここでは扱わない — mXD の出力には収まる想定。
#[cfg(test)]
fn legacy_extract_xmp_from_jpeg(bytes: &[u8]) -> Option<Vec<u8>> {
    const XMP_ID: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
    let mut pos = 2; // SOI をスキップ
    while pos + 4 <= bytes.len() {
        if bytes[pos] != 0xFF {
            return None;
        }
        let marker = bytes[pos + 1];
        pos += 2;
        // スタンドアロンマーカー (長さなし)
        if marker == 0xD8 || marker == 0xD9 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        // SOS に来たら以降は画像データなのでメタデータ探索終了
        if marker == 0xDA {
            return None;
        }
        if pos + 2 > bytes.len() {
            return None;
        }
        let seg_len = u16::from_be_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        if seg_len < 2 || pos + seg_len > bytes.len() {
            return None;
        }
        let payload = &bytes[pos + 2..pos + seg_len];
        if marker == 0xE1 && payload.starts_with(XMP_ID) {
            return Some(payload[XMP_ID.len()..].to_vec());
        }
        pos += seg_len;
    }
    None
}

/// PNG の iTXt チャンクから Adobe XMP を探す。keyword は `XML:com.adobe.xmp`。
#[cfg(test)]
fn legacy_extract_xmp_from_png(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut pos = 8; // PNG シグネチャをスキップ
    while pos + 8 <= bytes.len() {
        let length =
            u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
                as usize;
        let chunk_type = &bytes[pos + 4..pos + 8];
        let data_start = pos + 8;
        let data_end = data_start.checked_add(length)?;
        if data_end + 4 > bytes.len() {
            return None;
        }
        if chunk_type == b"iTXt" {
            let chunk = &bytes[data_start..data_end];
            if let Some(kw_end) = chunk.iter().position(|&b| b == 0) {
                let keyword = &chunk[..kw_end];
                if keyword == b"XML:com.adobe.xmp" {
                    // compression flag (1) + method (1) + lang\0 + translated_kw\0 + text
                    let rest = chunk.get(kw_end + 1..)?;
                    if rest.len() < 2 {
                        return None;
                    }
                    let compression_flag = rest[0];
                    let after = &rest[2..];
                    let lang_end = after.iter().position(|&b| b == 0)?;
                    let after_lang = &after[lang_end + 1..];
                    let trans_end = after_lang.iter().position(|&b| b == 0)?;
                    let text = &after_lang[trans_end + 1..];
                    if compression_flag == 0 {
                        return Some(text.to_vec());
                    }
                    // 圧縮 iTXt (通常の XMP では非圧縮が推奨) は未対応。
                    return None;
                }
            }
        } else if chunk_type == b"IEND" {
            return None;
        }
        pos = data_end + 4;
    }
    None
}

/// 最後の手段: ファイル先頭部分から `<x:xmpmeta` の開始と対応する終端を探す。
/// MP4 の `uuid` アトム (Adobe XMP の UUID) や TIFF tag 700 等を専用にパースする
/// 代わりに、バイト列中の XML サブストリングを切り出す。
///
/// 全域走査すると 100MB 超の動画でミリ秒〜秒オーダーの時間を食うので、
/// 先頭 512KB に制限する。mXD / ExifTool が書く XMP は常にコンテナ先頭部に
/// 配置されるので実用上十分。
const FALLBACK_SCAN_LIMIT: usize = 512 * 1024;
fn extract_xmp_fallback(bytes: &[u8]) -> Option<Vec<u8>> {
    let scan = &bytes[..bytes.len().min(FALLBACK_SCAN_LIMIT)];
    extract_xmp_xml(scan)
}

/// 切り出し規則は fallback と同じ。PNG tEXt 本文には 512KB 制限をかけない。
fn extract_xmp_xml(scan: &[u8]) -> Option<Vec<u8>> {
    let start = find_subsequence(scan, b"<x:xmpmeta")?;
    let end_needle = b"</x:xmpmeta>";
    let rel_end = find_subsequence(&scan[start..], end_needle)?;
    Some(scan[start..start + rel_end + end_needle.len()].to_vec())
}

/// バイト列中で needle の最初の出現位置を返す。needle が空 or hay より長ければ None。
pub(crate) fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

// ---------------------------------------------------------------------------
// RDF/XML → XmpTweetInfo
// ---------------------------------------------------------------------------

fn parse_xmp(xml: &[u8]) -> Option<XmpTweetInfo> {
    let mut reader = NsReader::from_reader(xml);
    reader.config_mut().trim_text(true);
    let mut info = XmpTweetInfo::default();
    let mut buf = Vec::new();

    // `rdf:Description` 要素のアトリビュートに `xtw:*` / `dc:*` が直接載る
    // ショートハンドもあるので、開始タグのアトリビュートも走査する。
    // 本文要素にネストする記法 (mXD の現行出力) も同時にサポート。
    //
    // パース戦略:
    // 1. 開始タグを見る: 名前空間 URI を取って (xtw/dc) 判定
    //    - `xtw:*` なら、属性 `rdf:resource` があればその値、無ければ中身のテキストを読む
    //    - `dc:description` / `dc:creator` は `rdf:Alt`/`rdf:Seq` > `rdf:li` の内部テキストを読む
    // 2. `rdf:Description` のアトリビュート記法: 属性を直接読む

    // 現在キャプチャ中の「リーフ文字列を溜める先」
    enum Capture {
        Xtw(String), // xtw:* のローカル名
        DcDescLi,    // dc:description の中の rdf:li
        DcCreatorLi, // dc:creator の中の rdf:li
    }
    let mut capture: Option<Capture> = None;
    // dc:description / dc:creator 内部にいるか
    let mut in_dc_description = false;
    let mut in_dc_creator = false;
    // 複数の rdf:li がある場合、最初に取れたものを採用する
    let mut xtw_fields: HashMap<String, String> = HashMap::new();

    // イベント 1 件をリーダー借用なしの形に正規化したもの。
    // リーダーの &mut 借用を貸し出しループ内に持ち込まないため、open/close/text を
    // このオーナー型に詰め替えてから処理する。
    enum Ev {
        Open {
            is_empty: bool,
            local: Vec<u8>,
            ns: Option<Vec<u8>>,
            /// 属性ベース記法 (rdf:Description xtw:Foo="...") で拾った xtw の local→value
            xtw_attrs: Vec<(String, String)>,
            /// rdf:resource 属性 (URI プロパティのショートハンド)
            resource: Option<String>,
        },
        Text(String),
        Close(Vec<u8>),
        Eof,
        Other,
    }
    const RDF_NS: &[u8] = b"http://www.w3.org/1999/02/22-rdf-syntax-ns#";

    let decoder = reader.decoder(); // Copy なのでループ前に確保

    loop {
        let event = {
            let (resolved_ns, ev) = match reader.read_resolved_event_into(&mut buf) {
                Ok(r) => r,
                Err(_) => break,
            };
            let is_start = matches!(ev, Event::Start(_));
            let is_empty = matches!(ev, Event::Empty(_));
            if is_start || is_empty {
                let e = match &ev {
                    Event::Start(e) => e,
                    Event::Empty(e) => e,
                    _ => unreachable!(),
                };
                let local: Vec<u8> = e.local_name().as_ref().to_vec();
                let ns: Option<Vec<u8>> = match &resolved_ns {
                    quick_xml::name::ResolveResult::Bound(ns) => Some(ns.as_ref().to_vec()),
                    _ => None,
                };
                // 属性を走査。resolver は &self 借用で OK。
                let resolver = reader.resolver();
                let mut xtw_attrs: Vec<(String, String)> = Vec::new();
                let mut resource: Option<String> = None;
                for attr in e.attributes().flatten() {
                    let (attr_ns, attr_local) = resolver.resolve_attribute(attr.key);
                    let ns_is = |uri: &[u8]| matches!(&attr_ns, quick_xml::name::ResolveResult::Bound(ns) if ns.as_ref() == uri);
                    if ns_is(XTW_NAMESPACE) {
                        let k = String::from_utf8_lossy(attr_local.as_ref()).into_owned();
                        if let Ok(v) =
                            attr.decoded_and_normalized_value(XmlVersion::Implicit1_0, decoder)
                        {
                            xtw_attrs.push((k, v.into_owned()));
                        }
                    } else if ns_is(RDF_NS) && attr_local.as_ref() == b"resource" {
                        if let Ok(v) =
                            attr.decoded_and_normalized_value(XmlVersion::Implicit1_0, decoder)
                        {
                            resource = Some(v.into_owned());
                        }
                    }
                }
                Ev::Open {
                    is_empty,
                    local,
                    ns,
                    xtw_attrs,
                    resource,
                }
            } else {
                match ev {
                    Event::Text(t) => {
                        Ev::Text(t.decode().map(|s| s.into_owned()).unwrap_or_default())
                    }
                    Event::End(e) => Ev::Close(e.local_name().as_ref().to_vec()),
                    Event::Eof => Ev::Eof,
                    _ => Ev::Other,
                }
            }
        };

        match event {
            Ev::Open {
                is_empty,
                local,
                ns,
                xtw_attrs,
                resource,
            } => {
                for (k, v) in xtw_attrs {
                    xtw_fields.entry(k).or_insert(v);
                }
                let ns_ref = ns.as_deref();
                if ns_ref == Some(XTW_NAMESPACE) {
                    let key = String::from_utf8_lossy(&local).into_owned();
                    if let Some(v) = resource {
                        xtw_fields.entry(key).or_insert(v);
                    } else if !is_empty {
                        capture = Some(Capture::Xtw(key));
                    }
                } else if ns_ref == Some(DC_NAMESPACE) {
                    match local.as_slice() {
                        b"description" => in_dc_description = true,
                        b"creator" => in_dc_creator = true,
                        _ => {}
                    }
                } else if local.as_slice() == b"li" && !is_empty {
                    if in_dc_description && info.description.is_none() {
                        capture = Some(Capture::DcDescLi);
                    } else if in_dc_creator && info.creator.is_none() {
                        capture = Some(Capture::DcCreatorLi);
                    }
                }
            }
            Ev::Text(s) => {
                if let Some(cap) = capture.take() {
                    let trimmed = s.trim().to_string();
                    match cap {
                        Capture::Xtw(name) => {
                            xtw_fields.entry(name).or_insert(trimmed);
                        }
                        Capture::DcDescLi => info.description = Some(trimmed),
                        Capture::DcCreatorLi => info.creator = Some(trimmed),
                    }
                }
            }
            Ev::Close(local) => {
                if local.as_slice() == b"description" {
                    in_dc_description = false;
                } else if local.as_slice() == b"creator" {
                    in_dc_creator = false;
                }
                // 空要素の xtw:* (テキスト無し) はここで破棄
                if matches!(capture, Some(Capture::Xtw(_))) {
                    capture = None;
                }
            }
            Ev::Eof => break,
            Ev::Other => {}
        }
        buf.clear();
    }

    // Map → struct
    let take = |m: &mut HashMap<String, String>, k: &str| m.remove(k);
    let mut m = xtw_fields;
    info.tweet_id = take(&mut m, "TweetId");
    info.tweet_url = take(&mut m, "TweetUrl");
    info.author_screen_name = take(&mut m, "AuthorScreenName");
    info.author_id = take(&mut m, "AuthorId");
    info.author_display_name = take(&mut m, "AuthorDisplayName");
    info.author_url = take(&mut m, "AuthorUrl");
    info.posted_at = take(&mut m, "PostedAt");
    info.discovered_at = take(&mut m, "DiscoveredAt");
    info.source = take(&mut m, "Source");
    info.conversation_id = take(&mut m, "ConversationId");
    info.thread_part = take(&mut m, "ThreadPart").and_then(|s| s.parse().ok());
    info.media_index = take(&mut m, "MediaIndex").and_then(|s| s.parse().ok());
    info.media_count = take(&mut m, "MediaCount").and_then(|s| s.parse().ok());
    info.quoted_by_tweet_id = take(&mut m, "QuotedByTweetId");
    info.quoted_by_url = take(&mut m, "QuotedByUrl");
    info.quoted_by_screen_name = take(&mut m, "QuotedByScreenName");
    info.quoted_by_author_id = take(&mut m, "QuotedByAuthorId");
    info.quoted_by_author_display_name = take(&mut m, "QuotedByAuthorDisplayName");

    if info.is_populated() {
        Some(info)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// dc:subject 読み取り (タグ機能 — docs/archive/search-metadata/tag-feature.md §6.4)
// ---------------------------------------------------------------------------

/// ファイルの XMP `dc:subject` Bag 要素を読み取る。
/// `#` で始まるもの・つかないもの問わず全て返す。呼び出し側が必要に応じて
/// `#` 接頭辞でフィルタする。
/// 非動画の部分読み戦略は [`read_tweet_info`] と同じ。動画は従来どおり sidecar を読む。
pub fn read_dc_subject(path: &Path) -> Vec<String> {
    try_read_dc_subject(path).unwrap_or_default()
}

/// ファイルの XMP `dc:subject` Bag 要素を読み取る。
///
/// `read_dc_subject` と同じ内容を返すが、ファイル読み取りエラーを呼び出し側へ返す。
/// XMP 非対応拡張子・XMP パケット無し・動画 sidecar 不在は「タグなし」として `Ok(Vec::new())`。
/// 非動画は共通の部分読み入口を使い、open / seek / read の I/O エラーを返す。
pub fn try_read_dc_subject(path: &Path) -> Result<Vec<String>, std::io::Error> {
    if let Some(result) = try_read_dc_subject_video_sidecar(path) {
        return result;
    }
    if !extension_might_have_xmp(path) {
        return Ok(Vec::new());
    }
    let read = read_xmp_packet_from_path(path)?;
    Ok(read
        .packet
        .as_deref()
        .map(parse_dc_subject)
        .unwrap_or_default())
}

fn try_read_dc_subject_video_sidecar(path: &Path) -> Option<Result<Vec<String>, std::io::Error>> {
    // 動画ファイルは同名 `.xmp` サイドカー (Lightroom 互換形式) を直接読む。
    // サイドカーは XMP packet そのものなので extract 不要、parse_dc_subject に直行。
    if !crate::xmp_writer::is_video_for_sidecar(path) {
        return None;
    }
    let sidecar = crate::xmp_writer::sidecar_path_for(path);
    Some(match std::fs::read(&sidecar) {
        Ok(bytes) => Ok(parse_dc_subject(&bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    })
}

/// バイト列版。
pub fn read_dc_subject_from_bytes(bytes: &[u8]) -> Vec<String> {
    let Some(xmp) = read_xmp_packet_from_bytes(bytes) else {
        return Vec::new();
    };
    parse_dc_subject(&xmp)
}

/// 生の XMP RDF/XML バイト列から `<dc:subject><rdf:Bag><rdf:li>値</rdf:li>...</rdf:Bag></dc:subject>`
/// の要素を抽出する (コンテナ非依存版、xmp_writer がパケット直接編集で使う)。
/// 名前空間で厳密判定 (URI = purl.org/dc/elements/1.1/)。
pub(crate) fn parse_dc_subject(xml: &[u8]) -> Vec<String> {
    let mut reader = NsReader::from_reader(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut tags: Vec<String> = Vec::new();
    // dc:subject 要素の内部にいるか
    let mut depth_in_dc_subject: i32 = 0;
    // 現在 rdf:li の内部にいてテキストを収集中か
    let mut in_li = false;
    let mut current_value = String::new();

    loop {
        let ev = match reader.read_resolved_event_into(&mut buf) {
            Ok((ns, e)) => (ns, e),
            Err(_) => break,
        };
        match ev {
            (ns, Event::Start(e)) => {
                let local = e.local_name().as_ref().to_vec();
                let is_dc_subject = local == b"subject"
                    && matches!(&ns, quick_xml::name::ResolveResult::Bound(b) if b.as_ref() == DC_NAMESPACE);
                if is_dc_subject {
                    depth_in_dc_subject += 1;
                } else if depth_in_dc_subject > 0 && local == b"li" {
                    in_li = true;
                    current_value.clear();
                }
            }
            (_, Event::Text(t)) => {
                if in_li {
                    if let Ok(s) = t.decode() {
                        current_value.push_str(s.as_ref());
                    }
                }
            }
            (_, Event::End(e)) => {
                let local = e.local_name().as_ref().to_vec();
                if local == b"li" && in_li {
                    let v = current_value.trim().to_string();
                    if !v.is_empty() {
                        tags.push(v);
                    }
                    in_li = false;
                    current_value.clear();
                } else if local == b"subject" && depth_in_dc_subject > 0 {
                    depth_in_dc_subject -= 1;
                }
            }
            (_, Event::Eof) => break,
            _ => {}
        }
        buf.clear();
    }
    tags
}

// ---------------------------------------------------------------------------
// xmp:Rating 読み取り (レーティング機能 — XMP spec: xmp:Rating 0..5)
// ---------------------------------------------------------------------------

/// ファイルの XMP `xmp:Rating` を読み取る。0 / 未設定で `None` を返す。
/// 1..=5 の範囲外は clamp。
/// 部分読み戦略は [`read_tweet_info`] と同じ。
pub fn read_xmp_rating(path: &Path) -> Option<u8> {
    if !extension_might_have_xmp(path) {
        return None;
    }
    let packet = read_xmp_packet_from_path(path).ok()?.packet?;
    parse_xmp_rating(&packet)
}

/// バイト列版。
pub fn read_xmp_rating_from_bytes(bytes: &[u8]) -> Option<u8> {
    let xmp = read_xmp_packet_from_bytes(bytes)?;
    parse_xmp_rating(&xmp)
}

/// 生の XMP RDF/XML から `xmp:Rating` を取る。
/// 属性形式 (`<rdf:Description xmp:Rating="4"/>`) と要素形式
/// (`<xmp:Rating>4</xmp:Rating>`) の両方を拾う (Lightroom は属性、古い書き出しは要素)。
pub(crate) fn parse_xmp_rating(xml: &[u8]) -> Option<u8> {
    let mut reader = NsReader::from_reader(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut in_rating = false;
    let mut current_value = String::new();
    let mut found: Option<u8> = None;

    loop {
        let ev = match reader.read_resolved_event_into(&mut buf) {
            Ok((ns, e)) => (ns, e),
            Err(_) => break,
        };
        match ev {
            (ns, Event::Start(e)) => {
                scan_attributes_for_rating(&e, &mut found);
                let local = e.local_name().as_ref().to_vec();
                let is_rating_elem = local == b"Rating"
                    && matches!(&ns, quick_xml::name::ResolveResult::Bound(b) if b.as_ref() == XMP_NAMESPACE);
                if is_rating_elem {
                    in_rating = true;
                    current_value.clear();
                }
            }
            (_ns, Event::Empty(e)) => {
                // self-closing: 属性形式のみチェック (`<rdf:Description xmp:Rating="4"/>`)
                scan_attributes_for_rating(&e, &mut found);
            }
            (_, Event::Text(t)) => {
                if in_rating {
                    if let Ok(s) = t.decode() {
                        current_value.push_str(s.as_ref());
                    }
                }
            }
            (_, Event::End(e)) => {
                let local = e.local_name().as_ref().to_vec();
                if local == b"Rating" && in_rating {
                    if let Some(n) = parse_rating_value(current_value.trim()) {
                        found = Some(n);
                    }
                    in_rating = false;
                    current_value.clear();
                }
            }
            (_, Event::Eof) => break,
            _ => {}
        }
        buf.clear();
    }
    found
}

fn scan_attributes_for_rating(e: &quick_xml::events::BytesStart<'_>, found: &mut Option<u8>) {
    for attr in e.attributes().flatten() {
        let key = attr.key.as_ref();
        // prefix:local を分解。rdf:Description 上の xmp:Rating= 属性を拾う。
        let prefix_is_xmp = key
            .split(|&c| c == b':')
            .next()
            .map(|p| p == b"xmp")
            .unwrap_or(false);
        let local = key.rsplit(|&c| c == b':').next().unwrap_or(key);
        if local == b"Rating" && (prefix_is_xmp || !key.contains(&b':')) {
            if let Ok(v) = attr.normalized_value(XmlVersion::Implicit1_0) {
                if let Some(n) = parse_rating_value(v.as_ref()) {
                    *found = Some(n);
                }
            }
        }
    }
}

fn parse_rating_value(s: &str) -> Option<u8> {
    // Lightroom は "-1" (rejected) も使うが mIV では 0 扱い。
    // 小数 ("3.5") は floor で解釈する: 3.5 → 3, 0.9 → 0, 5.9 → 5。
    let v: f32 = s.trim().parse().ok()?;
    if v < 1.0 {
        Some(0)
    } else {
        Some((v.floor() as i32).clamp(1, 5) as u8)
    }
}

// ---------------------------------------------------------------------------
// GPano (Google Photo Sphere) パノラマメタデータ
// ---------------------------------------------------------------------------

/// Google が定義した Photo Sphere XMP 名前空間。
/// 360 度パノラマビュー機能 (docs/panorama-360-view-plan.md) が equirectangular 画像
/// を検出するためのシグナル。
const GPANO_NAMESPACE: &[u8] = b"http://ns.google.com/photos/1.0/panorama/";

/// GPano XMP パケットから抽出した 360 度パノラマ情報。
///
/// Phase 1 (8K base + WGSL equirect 表示) で使うのは
/// [`projection_type`](Self::projection_type) と
/// [`use_panorama_viewer`](Self::use_panorama_viewer) と pose hint のみ。
/// `full_pano_*` / `cropped_area_*` は Phase 3 の部分パノラマ補正用に拾っておく。
#[derive(Clone, Debug, Default)]
pub struct XmpPanoramaInfo {
    /// 例: `"equirectangular"`。Phase 1 ではこれを必須シグナルとして使う。
    pub projection_type: Option<String>,
    /// `True` ならビューアアプリで全画面表示を推奨する旨の宣言。Phase 1 では自動起動の条件。
    pub use_panorama_viewer: Option<bool>,
    /// 撮影機の上下角 (度)。0 が水平、+ で上向き。初期 pitch の hint。
    pub pose_pitch_degrees: Option<f32>,
    /// 撮影機のヘディング (北からの方位、度)。初期 yaw の hint。
    pub pose_heading_degrees: Option<f32>,
    /// 撮影機のロール (度)。Phase 1 では未使用 (将来の view 補正用に取得)。
    pub pose_roll_degrees: Option<f32>,
    /// 元の球面全体の幅 (px)。クロップされている場合は本画像幅と異なる。Phase 3。
    pub full_pano_width_pixels: Option<u32>,
    /// 元の球面全体の高さ (px)。Phase 3。
    pub full_pano_height_pixels: Option<u32>,
    /// クロップ後画像の幅 (px)。Phase 3。
    pub cropped_area_image_width_pixels: Option<u32>,
    /// クロップ後画像の高さ (px)。Phase 3。
    pub cropped_area_image_height_pixels: Option<u32>,
    /// クロップ領域の左端 (px、フル球面座標)。Phase 3。
    pub cropped_area_left_pixels: Option<u32>,
    /// クロップ領域の上端 (px、フル球面座標)。Phase 3。
    pub cropped_area_top_pixels: Option<u32>,
}

impl XmpPanoramaInfo {
    /// 1 つでも GPano プロパティを拾えていれば有効。
    pub fn is_populated(&self) -> bool {
        self.projection_type.is_some()
            || self.use_panorama_viewer.is_some()
            || self.pose_pitch_degrees.is_some()
            || self.pose_heading_degrees.is_some()
            || self.pose_roll_degrees.is_some()
            || self.full_pano_width_pixels.is_some()
            || self.full_pano_height_pixels.is_some()
            || self.cropped_area_image_width_pixels.is_some()
            || self.cropped_area_image_height_pixels.is_some()
            || self.cropped_area_left_pixels.is_some()
            || self.cropped_area_top_pixels.is_some()
    }

    /// ProjectionType が equirectangular か。Phase 1 の自動起動はこの判定 +
    /// `use_panorama_viewer == Some(true)` を AND で要求する。
    pub fn is_equirectangular(&self) -> bool {
        self.projection_type
            .as_deref()
            .map(|s| s.eq_ignore_ascii_case("equirectangular"))
            .unwrap_or(false)
    }
}

/// パスから GPano パノラマ情報を読む。
/// XMP パケットが無い / GPano プロパティが無い場合は None。
///
/// 読み込み戦略は [`read_tweet_info`] と同じ:
/// Magic が JPEG/PNG/WebP なら部分読み、MP4/MOV/M4V/TIFF は先頭 512KB の fallback。
pub fn read_panorama_info(path: &Path) -> Option<XmpPanoramaInfo> {
    if !extension_might_have_xmp(path) {
        return None;
    }
    let packet = read_xmp_packet_from_path(path).ok()?.packet?;
    parse_gpano(&packet).filter(|info| info.is_populated())
}

/// バイト列版 (ZIP 内画像などで使用)。
pub fn read_panorama_info_from_bytes(bytes: &[u8]) -> Option<XmpPanoramaInfo> {
    let xmp = read_xmp_packet_from_bytes(bytes)?;
    let info = parse_gpano(&xmp)?;
    if info.is_populated() {
        Some(info)
    } else {
        None
    }
}

/// 生の XMP RDF/XML から GPano プロパティを抽出する。
///
/// 対応する記法 (どちらも GPano 公式仕様で許される):
/// - 属性形式: `<rdf:Description GPano:ProjectionType="equirectangular" ... />`
/// - 要素形式: `<GPano:ProjectionType>equirectangular</GPano:ProjectionType>`
///
/// `True` / `False` の判定は大文字小文字無視。数値は f32 / u32 として parse 失敗時は無視。
pub(crate) fn parse_gpano(xml: &[u8]) -> Option<XmpPanoramaInfo> {
    let mut reader = NsReader::from_reader(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut info = XmpPanoramaInfo::default();
    // 要素形式の現在キャプチャ中のローカル名 (GPano 名前空間内のときだけ)
    let mut capture_local: Option<Vec<u8>> = None;
    let mut current_text = String::new();

    // リーダー借用を貸し出しループ内に残さないため、イベントを所有型に詰め替える。
    // (parse_xmp の Ev パターンと同じ構造)
    enum Ev {
        Open {
            is_start: bool,
            local: Vec<u8>,
            ns_is_gpano: bool,
            /// (GPano local name, value) — 属性形式で拾えた GPano プロパティ
            gpano_attrs: Vec<(Vec<u8>, String)>,
        },
        Text(String),
        Close,
        Eof,
        Other,
    }

    let decoder = reader.decoder();

    loop {
        let event = {
            let (resolved_ns, ev) = match reader.read_resolved_event_into(&mut buf) {
                Ok(r) => r,
                Err(_) => break,
            };
            let is_start = matches!(ev, Event::Start(_));
            let is_open = is_start || matches!(ev, Event::Empty(_));
            if is_open {
                let e = match &ev {
                    Event::Start(e) | Event::Empty(e) => e,
                    _ => unreachable!(),
                };
                let local: Vec<u8> = e.local_name().as_ref().to_vec();
                let ns_is_gpano = matches!(&resolved_ns,
                    quick_xml::name::ResolveResult::Bound(ns) if ns.as_ref() == GPANO_NAMESPACE);
                let resolver = reader.resolver();
                let mut gpano_attrs: Vec<(Vec<u8>, String)> = Vec::new();
                for attr in e.attributes().flatten() {
                    let (attr_ns, attr_local) = resolver.resolve_attribute(attr.key);
                    let is_gpano_attr = matches!(&attr_ns,
                        quick_xml::name::ResolveResult::Bound(ns) if ns.as_ref() == GPANO_NAMESPACE);
                    if !is_gpano_attr {
                        continue;
                    }
                    let Ok(value) =
                        attr.decoded_and_normalized_value(XmlVersion::Implicit1_0, decoder)
                    else {
                        continue;
                    };
                    gpano_attrs.push((attr_local.as_ref().to_vec(), value.into_owned()));
                }
                Ev::Open {
                    is_start,
                    local,
                    ns_is_gpano,
                    gpano_attrs,
                }
            } else {
                match ev {
                    Event::Text(t) => {
                        Ev::Text(t.decode().map(|s| s.into_owned()).unwrap_or_default())
                    }
                    Event::End(_) => Ev::Close,
                    Event::Eof => Ev::Eof,
                    _ => Ev::Other,
                }
            }
        };

        match event {
            Ev::Open {
                is_start,
                local,
                ns_is_gpano,
                gpano_attrs,
            } => {
                for (k, v) in &gpano_attrs {
                    apply_gpano_field(&mut info, k, v);
                }
                if is_start && ns_is_gpano {
                    capture_local = Some(local);
                    current_text.clear();
                }
            }
            Ev::Text(s) => {
                if capture_local.is_some() {
                    current_text.push_str(&s);
                }
            }
            Ev::Close => {
                if let Some(local) = capture_local.take() {
                    apply_gpano_field(&mut info, &local, current_text.trim());
                    current_text.clear();
                }
            }
            Ev::Eof => break,
            Ev::Other => {}
        }
        buf.clear();
    }

    Some(info)
}

fn apply_gpano_field(info: &mut XmpPanoramaInfo, local: &[u8], value: &str) {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return;
    }
    match local {
        b"ProjectionType" => {
            info.projection_type
                .get_or_insert_with(|| trimmed.to_string());
        }
        b"UsePanoramaViewer" => {
            if let Some(b) = parse_xmp_bool(trimmed) {
                info.use_panorama_viewer.get_or_insert(b);
            }
        }
        b"PosePitchDegrees" => {
            if let Ok(v) = trimmed.parse::<f32>() {
                info.pose_pitch_degrees.get_or_insert(v);
            }
        }
        b"PoseHeadingDegrees" => {
            if let Ok(v) = trimmed.parse::<f32>() {
                info.pose_heading_degrees.get_or_insert(v);
            }
        }
        b"PoseRollDegrees" => {
            if let Ok(v) = trimmed.parse::<f32>() {
                info.pose_roll_degrees.get_or_insert(v);
            }
        }
        b"FullPanoWidthPixels" => {
            if let Ok(v) = trimmed.parse::<u32>() {
                info.full_pano_width_pixels.get_or_insert(v);
            }
        }
        b"FullPanoHeightPixels" => {
            if let Ok(v) = trimmed.parse::<u32>() {
                info.full_pano_height_pixels.get_or_insert(v);
            }
        }
        b"CroppedAreaImageWidthPixels" => {
            if let Ok(v) = trimmed.parse::<u32>() {
                info.cropped_area_image_width_pixels.get_or_insert(v);
            }
        }
        b"CroppedAreaImageHeightPixels" => {
            if let Ok(v) = trimmed.parse::<u32>() {
                info.cropped_area_image_height_pixels.get_or_insert(v);
            }
        }
        b"CroppedAreaLeftPixels" => {
            if let Ok(v) = trimmed.parse::<u32>() {
                info.cropped_area_left_pixels.get_or_insert(v);
            }
        }
        b"CroppedAreaTopPixels" => {
            if let Ok(v) = trimmed.parse::<u32>() {
                info.cropped_area_top_pixels.get_or_insert(v);
            }
        }
        _ => {}
    }
}

/// XMP の Boolean 表現 ("True"/"False" 大文字小文字無視) を bool に。
/// "1"/"0" もよく見るので保険で受ける。
fn parse_xmp_bool(s: &str) -> Option<bool> {
    if s.eq_ignore_ascii_case("true") || s == "1" {
        Some(true)
    } else if s.eq_ignore_ascii_case("false") || s == "0" {
        Some(false)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// URL 検証 (未信頼メタデータなので必ずチェック)
// ---------------------------------------------------------------------------

/// Tweet URL として許容できる形式か。制御文字禁止・x.com / twitter.com 限定。
pub fn is_safe_tweet_url(url: &str) -> bool {
    if url.chars().any(|c| c.is_control()) {
        return false;
    }
    url.starts_with("https://x.com/") || url.starts_with("https://twitter.com/")
}

// ---------------------------------------------------------------------------
// テスト
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_XMP_STR: &str = r#"<?xml version='1.0'?>
<x:xmpmeta xmlns:x='adobe:ns:meta/' x:xmptk='Image::ExifTool 13.19'>
  <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>
    <rdf:Description rdf:about=''
      xmlns:dc='http://purl.org/dc/elements/1.1/'
      xmlns:xtw='https://mXDownloader.app/ns/x-twitter/1.0/'>
      <dc:creator>
        <rdf:Seq>
          <rdf:li>ルル (@Ruru_0750)</rdf:li>
        </rdf:Seq>
      </dc:creator>
      <dc:description>
        <rdf:Alt>
          <rdf:li xml:lang='x-default'>Tweet body text</rdf:li>
        </rdf:Alt>
      </dc:description>
      <xtw:AuthorDisplayName>ルル</xtw:AuthorDisplayName>
      <xtw:AuthorId>1927039467489001472</xtw:AuthorId>
      <xtw:AuthorScreenName>Ruru_0750</xtw:AuthorScreenName>
      <xtw:AuthorUrl>https://x.com/Ruru_0750</xtw:AuthorUrl>
      <xtw:ConversationId>2044629346967773284</xtw:ConversationId>
      <xtw:MediaCount>1</xtw:MediaCount>
      <xtw:MediaIndex>1</xtw:MediaIndex>
      <xtw:PostedAt>2026:04:16 04:09:58.0000000+00:00</xtw:PostedAt>
      <xtw:Source>Likes</xtw:Source>
      <xtw:ThreadPart>1</xtw:ThreadPart>
      <xtw:TweetId>2044629346967773284</xtw:TweetId>
      <xtw:TweetUrl>https://x.com/Ruru_0750/status/2044629346967773284</xtw:TweetUrl>
    </rdf:Description>
  </rdf:RDF>
</x:xmpmeta>
"#;
    fn sample_xmp() -> &'static [u8] {
        SAMPLE_XMP_STR.as_bytes()
    }

    #[test]
    fn parses_element_style_xmp() {
        let info = parse_xmp(sample_xmp()).expect("should parse");
        assert_eq!(info.tweet_id.as_deref(), Some("2044629346967773284"));
        assert_eq!(
            info.tweet_url.as_deref(),
            Some("https://x.com/Ruru_0750/status/2044629346967773284")
        );
        assert_eq!(info.author_screen_name.as_deref(), Some("Ruru_0750"));
        assert_eq!(info.author_display_name.as_deref(), Some("ルル"));
        assert_eq!(info.source.as_deref(), Some("Likes"));
        assert_eq!(info.media_count, Some(1));
        assert_eq!(info.media_index, Some(1));
        assert_eq!(info.thread_part, Some(1));
        assert_eq!(info.description.as_deref(), Some("Tweet body text"));
        assert_eq!(info.creator.as_deref(), Some("ルル (@Ruru_0750)"));
    }

    #[test]
    fn parses_attribute_style_xmp() {
        // ExifTool の代替表現: プロパティを rdf:Description の属性に載せる
        let xml = br#"<x:xmpmeta xmlns:x='adobe:ns:meta/'>
          <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>
            <rdf:Description rdf:about=''
              xmlns:xtw='https://mXDownloader.app/ns/x-twitter/1.0/'
              xtw:TweetId='111'
              xtw:TweetUrl='https://x.com/a/status/111'
              xtw:AuthorScreenName='a' />
          </rdf:RDF>
        </x:xmpmeta>"#;
        let info = parse_xmp(xml).expect("should parse");
        assert_eq!(info.tweet_id.as_deref(), Some("111"));
        assert_eq!(
            info.tweet_url.as_deref(),
            Some("https://x.com/a/status/111")
        );
        assert_eq!(info.author_screen_name.as_deref(), Some("a"));
    }

    #[test]
    fn no_xtw_returns_none() {
        let xml = br#"<x:xmpmeta xmlns:x='adobe:ns:meta/'>
          <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>
            <rdf:Description rdf:about=''
              xmlns:dc='http://purl.org/dc/elements/1.1/'>
              <dc:creator><rdf:Seq><rdf:li>User</rdf:li></rdf:Seq></dc:creator>
            </rdf:Description>
          </rdf:RDF>
        </x:xmpmeta>"#;
        // xtw が無ければ tweet_id が無いので None 扱い
        let info = parse_xmp(xml);
        assert!(info.map(|i| i.is_populated()).unwrap_or(false) == false);
    }

    #[test]
    fn fallback_extracts_from_raw_bytes() {
        let mut prelude = vec![0u8; 128];
        prelude.extend_from_slice(sample_xmp());
        prelude.extend_from_slice(&[0u8; 32]);
        let xmp = extract_xmp_fallback(&prelude).expect("should find xmp");
        assert!(xmp.starts_with(b"<x:xmpmeta"));
        let info = parse_xmp(&xmp).expect("parseable");
        assert_eq!(info.tweet_id.as_deref(), Some("2044629346967773284"));
    }

    #[test]
    fn url_safety_check() {
        assert!(is_safe_tweet_url("https://x.com/foo/status/123"));
        assert!(is_safe_tweet_url("https://twitter.com/foo"));
        assert!(!is_safe_tweet_url("http://x.com/foo")); // http 拒否
        assert!(!is_safe_tweet_url("https://evil.com/foo"));
        assert!(!is_safe_tweet_url("https://x.com/foo\nmalicious"));
        assert!(!is_safe_tweet_url("javascript:alert(1)"));
    }

    #[test]
    fn read_from_empty_bytes_returns_none() {
        assert!(read_tweet_info_from_bytes(&[]).is_none());
    }

    #[test]
    fn extension_gate_filters_non_xmp_formats() {
        use std::path::Path;
        assert!(extension_might_have_xmp(Path::new("a.jpg")));
        assert!(extension_might_have_xmp(Path::new("A.JPEG")));
        assert!(extension_might_have_xmp(Path::new("b.png")));
        assert!(extension_might_have_xmp(Path::new("c.mp4")));
        assert!(extension_might_have_xmp(Path::new("d.tiff")));
        assert!(!extension_might_have_xmp(Path::new("e.bmp")));
        assert!(!extension_might_have_xmp(Path::new("f.heic")));
        assert!(!extension_might_have_xmp(Path::new("g.cr2")));
        assert!(!extension_might_have_xmp(Path::new("no-extension")));
    }

    #[test]
    fn magic_gate_rejects_unknown_binaries() {
        assert!(has_xmp_capable_magic(&[0xFF, 0xD8, 0xFF, 0xE0])); // JPEG
        assert!(has_xmp_capable_magic(b"\x89PNG\r\n\x1a\n\x00"));
        let mut mp4 = vec![0u8; 12];
        mp4[4..8].copy_from_slice(b"ftyp");
        assert!(has_xmp_capable_magic(&mp4));
        assert!(!has_xmp_capable_magic(b"GIF89a...")); // GIF は XMP 抽出器が無いので除外
        assert!(!has_xmp_capable_magic(b"BM")); // BMP
        assert!(!has_xmp_capable_magic(&[]));
    }

    /// `<x:xmpmeta>...</x:xmpmeta>` を含む有効な APP1 ペイロードを 1 つ持つ
    /// 最小 JPEG をでっち上げる。`junk_app1_size` バイトのダミー APP1 を
    /// XMP の **前に** 挟むことで、ファイル先頭からの距離を増やせる。
    fn build_jpeg_with_xmp_payload_at_offset(junk_app1_size: usize, xmp: &[u8]) -> Vec<u8> {
        let xmp_id = b"http://ns.adobe.com/xap/1.0/\0";
        let xmp_payload: Vec<u8> = xmp_id.iter().chain(xmp).copied().collect();

        let mut out: Vec<u8> = Vec::new();
        out.extend_from_slice(&[0xFF, 0xD8]); // SOI

        // ダミー APP1 (Exif 風) を 64KB 単位で繰り返し挿入。APP* は length が 16bit (max 65535)。
        let mut remaining = junk_app1_size;
        while remaining > 0 {
            let chunk = remaining.min(65533);
            out.extend_from_slice(&[0xFF, 0xE1]); // APP1
            let seg_len = (chunk + 2) as u16;
            out.extend_from_slice(&seg_len.to_be_bytes());
            // length 値は length 自体の 2 バイト含む。中身は適当な 0 埋め
            out.extend(std::iter::repeat_n(0u8, chunk));
            remaining -= chunk;
        }

        // 本物の XMP APP1
        out.extend_from_slice(&[0xFF, 0xE1]);
        let seg_len = (xmp_payload.len() + 2) as u16;
        out.extend_from_slice(&seg_len.to_be_bytes());
        out.extend_from_slice(&xmp_payload);

        // SOS + EOI (画像本体は無くても extract_xmp_from_jpeg は SOS で打ち切るのでここまでで十分)
        out.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x02, 0xFF, 0xD9]);
        out
    }

    fn build_jpeg_with_xmp_at_offset(junk_app1_size: usize) -> Vec<u8> {
        build_jpeg_with_xmp_payload_at_offset(junk_app1_size, SAMPLE_XMP_STR.as_bytes())
    }

    /// fallback-only コンテナの代用として、ftyp マジックを持つ最小 MP4 風バイト列を作る。
    fn build_mp4_with_xmp_at_offset(offset: usize) -> Vec<u8> {
        let offset = offset.max(12);
        let mut out = vec![0u8; offset];
        // ISO BMFF magic: 4-byte box size + "ftyp"
        out[4..8].copy_from_slice(b"ftyp");
        out.extend_from_slice(SAMPLE_XMP_STR.as_bytes());
        out
    }

    /// XMP が先頭から 512KB 超の位置にあっても、JPEG は segment をたどって拾える。
    #[test]
    fn jpeg_with_xmp_past_512kb_is_found() {
        // FALLBACK_SCAN_LIMIT = 512KB。それを超える junk を XMP の前に置く。
        let bytes = build_jpeg_with_xmp_at_offset(700 * 1024);
        assert!(bytes.len() > FALLBACK_SCAN_LIMIT);
        let info = read_tweet_info_from_bytes(&bytes).expect("XMP should be parsed");
        assert_eq!(info.tweet_id.as_deref(), Some("2044629346967773284"));
    }

    /// path 経路でも segment をたどり、512KB 超の XMP を拾うこと。
    #[test]
    fn read_tweet_info_path_finds_late_jpeg_xmp() {
        let bytes = build_jpeg_with_xmp_at_offset(700 * 1024);
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("big.jpg");
        std::fs::write(&path, &bytes).expect("write tempfile");
        let info = read_tweet_info(&path).expect("XMP should be parsed via path");
        assert_eq!(info.tweet_id.as_deref(), Some("2044629346967773284"));
    }

    /// MP4/MOV/M4V/TIFF など fallback-only の大容量コンテナは、パス経由では
    /// 先頭 FALLBACK_SCAN_LIMIT だけを読む。先頭付近の XMP は拾える。
    #[test]
    fn read_tweet_info_path_finds_mp4_xmp_near_start() {
        let bytes = build_mp4_with_xmp_at_offset(128);
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("early.mp4");
        std::fs::write(&path, &bytes).expect("write tempfile");
        let info = read_tweet_info(&path).expect("XMP should be parsed via bounded path");
        assert_eq!(info.tweet_id.as_deref(), Some("2044629346967773284"));
    }

    /// MP4/MOV/M4V/TIFF など fallback-only の大容量コンテナでは全読みしない。
    /// 512KB より後ろの XMP を拾わないことを回帰テストにして、bounded read を保つ。
    #[test]
    fn read_tweet_info_path_bounds_mp4_fallback_scan() {
        let bytes = build_mp4_with_xmp_at_offset(700 * 1024);
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("late.mp4");
        std::fs::write(&path, &bytes).expect("write tempfile");
        assert!(read_tweet_info(&path).is_none());
    }

    // ---- dc:subject 読み取り ----

    #[test]
    fn parse_dc_subject_standard_bag() {
        let xml = r#"<x:xmpmeta xmlns:x='adobe:ns:meta/'>
          <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>
            <rdf:Description rdf:about=''
              xmlns:dc='http://purl.org/dc/elements/1.1/'>
              <dc:subject>
                <rdf:Bag>
                  <rdf:li>#原神</rdf:li>
                  <rdf:li>#風景</rdf:li>
                  <rdf:li>既存タグ</rdf:li>
                </rdf:Bag>
              </dc:subject>
            </rdf:Description>
          </rdf:RDF>
        </x:xmpmeta>"#;
        let tags = parse_dc_subject(xml.as_bytes());
        assert_eq!(tags, vec!["#原神", "#風景", "既存タグ"]);
    }

    #[test]
    fn parse_dc_subject_empty_when_absent() {
        let tags = parse_dc_subject(SAMPLE_XMP_STR.as_bytes());
        // SAMPLE_XMP_STR は dc:subject を持たない (dc:description と dc:creator のみ)
        assert!(tags.is_empty());
    }

    #[test]
    fn parse_dc_subject_ignores_empty_li() {
        let xml = br#"<x:xmpmeta xmlns:x='adobe:ns:meta/'>
          <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>
            <rdf:Description rdf:about=''
              xmlns:dc='http://purl.org/dc/elements/1.1/'>
              <dc:subject>
                <rdf:Bag>
                  <rdf:li></rdf:li>
                  <rdf:li>valid</rdf:li>
                  <rdf:li>   </rdf:li>
                </rdf:Bag>
              </dc:subject>
            </rdf:Description>
          </rdf:RDF>
        </x:xmpmeta>"#;
        let tags = parse_dc_subject(xml);
        assert_eq!(tags, vec!["valid"]);
    }

    #[test]
    fn parse_dc_subject_tolerates_undeclared_xmp_prefix_after_subject() {
        // mxd が書き出す XMP は最初の rdf:Description に xmlns:dc しか載せない。
        // そこに我々が `<xmp:MetadataDate>` を追記すると、xmlns:xmp が未宣言のまま
        // 未定義プレフィックスを使う不正 XML になる。このケースでも dc:subject が
        // 先に出現していれば tag を取り出せることを保証する。
        let xmp = r#"<?xpacket begin='' id='W5M0MpCehiHzreSzNTczkc9d'?>
<x:xmpmeta xmlns:x='adobe:ns:meta/'>
<rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>
 <rdf:Description rdf:about=''
  xmlns:dc='http://purl.org/dc/elements/1.1/'>
    <dc:subject>
      <rdf:Bag>
        <rdf:li>#ドール</rdf:li>
      </rdf:Bag>
    </dc:subject>
    <xmp:MetadataDate>2026-04-22T04:04:58+00:00</xmp:MetadataDate>
    </rdf:Description>
</rdf:RDF>
</x:xmpmeta>
<?xpacket end='w'?>"#;
        let tags = parse_dc_subject(xmp.as_bytes());
        assert_eq!(
            tags,
            vec!["#ドール"],
            "xmlns:xmp 未宣言でも dc:subject は読める"
        );
    }

    #[test]
    fn read_dc_subject_from_jpeg_roundtrip() {
        let xml = r#"<?xml version='1.0'?>
<x:xmpmeta xmlns:x='adobe:ns:meta/'>
  <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>
    <rdf:Description rdf:about=''
      xmlns:dc='http://purl.org/dc/elements/1.1/'>
      <dc:subject>
        <rdf:Bag>
          <rdf:li>#nature</rdf:li>
          <rdf:li>#landscape</rdf:li>
        </rdf:Bag>
      </dc:subject>
    </rdf:Description>
  </rdf:RDF>
</x:xmpmeta>"#;
        // JPEG APP1 セグメントを手動で構築
        let xmp_id = b"http://ns.adobe.com/xap/1.0/\0";
        let payload: Vec<u8> = xmp_id.iter().chain(xml.as_bytes()).copied().collect();
        let mut out: Vec<u8> = Vec::new();
        out.extend_from_slice(&[0xFF, 0xD8]);
        out.extend_from_slice(&[0xFF, 0xE1]);
        let seg_len = (payload.len() + 2) as u16;
        out.extend_from_slice(&seg_len.to_be_bytes());
        out.extend_from_slice(&payload);
        out.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x02, 0xFF, 0xD9]);

        let tags = read_dc_subject_from_bytes(&out);
        assert_eq!(tags, vec!["#nature", "#landscape"]);
    }

    // ---- xmp:Rating 読み取り ----

    #[test]
    fn parse_rating_attribute_form() {
        // Lightroom が書く属性形式
        let xml = r#"<x:xmpmeta xmlns:x='adobe:ns:meta/'>
          <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>
            <rdf:Description rdf:about=''
              xmlns:xmp='http://ns.adobe.com/xap/1.0/'
              xmp:Rating='4'/>
          </rdf:RDF>
        </x:xmpmeta>"#;
        assert_eq!(parse_xmp_rating(xml.as_bytes()), Some(4));
    }

    #[test]
    fn parse_rating_element_form() {
        let xml = r#"<x:xmpmeta xmlns:x='adobe:ns:meta/'>
          <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>
            <rdf:Description rdf:about=''
              xmlns:xmp='http://ns.adobe.com/xap/1.0/'>
              <xmp:Rating>5</xmp:Rating>
            </rdf:Description>
          </rdf:RDF>
        </x:xmpmeta>"#;
        assert_eq!(parse_xmp_rating(xml.as_bytes()), Some(5));
    }

    #[test]
    fn parse_rating_absent() {
        assert_eq!(parse_xmp_rating(SAMPLE_XMP_STR.as_bytes()), None);
    }

    #[test]
    fn parse_rating_negative_rejected_to_zero() {
        // Lightroom の "rejected" (-1) は mIV では 0 扱い
        let xml = r#"<x:xmpmeta xmlns:x='adobe:ns:meta/'>
          <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>
            <rdf:Description rdf:about=''
              xmlns:xmp='http://ns.adobe.com/xap/1.0/'
              xmp:Rating='-1'/>
          </rdf:RDF>
        </x:xmpmeta>"#;
        assert_eq!(parse_xmp_rating(xml.as_bytes()), Some(0));
    }

    // ---- GPano (Google Photo Sphere) ----

    #[test]
    fn parse_gpano_element_form() {
        let xml = r#"<x:xmpmeta xmlns:x='adobe:ns:meta/'>
          <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>
            <rdf:Description rdf:about=''
              xmlns:GPano='http://ns.google.com/photos/1.0/panorama/'>
              <GPano:ProjectionType>equirectangular</GPano:ProjectionType>
              <GPano:UsePanoramaViewer>True</GPano:UsePanoramaViewer>
              <GPano:PosePitchDegrees>0.5</GPano:PosePitchDegrees>
              <GPano:PoseHeadingDegrees>180.0</GPano:PoseHeadingDegrees>
              <GPano:FullPanoWidthPixels>11968</GPano:FullPanoWidthPixels>
              <GPano:FullPanoHeightPixels>5984</GPano:FullPanoHeightPixels>
            </rdf:Description>
          </rdf:RDF>
        </x:xmpmeta>"#;
        let info = parse_gpano(xml.as_bytes()).expect("should parse");
        assert!(info.is_populated());
        assert_eq!(info.projection_type.as_deref(), Some("equirectangular"));
        assert_eq!(info.use_panorama_viewer, Some(true));
        assert_eq!(info.pose_pitch_degrees, Some(0.5));
        assert_eq!(info.pose_heading_degrees, Some(180.0));
        assert_eq!(info.full_pano_width_pixels, Some(11968));
        assert_eq!(info.full_pano_height_pixels, Some(5984));
        assert!(info.is_equirectangular());
    }

    #[test]
    fn parse_gpano_attribute_form() {
        // Adobe / ExifTool は属性形式 (`<rdf:Description GPano:Foo="bar"/>`) で書く
        let xml = r#"<x:xmpmeta xmlns:x='adobe:ns:meta/'>
          <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>
            <rdf:Description rdf:about=''
              xmlns:GPano='http://ns.google.com/photos/1.0/panorama/'
              GPano:ProjectionType='equirectangular'
              GPano:UsePanoramaViewer='False'
              GPano:CroppedAreaImageWidthPixels='8192'
              GPano:CroppedAreaImageHeightPixels='4096'/>
          </rdf:RDF>
        </x:xmpmeta>"#;
        let info = parse_gpano(xml.as_bytes()).expect("should parse");
        assert_eq!(info.projection_type.as_deref(), Some("equirectangular"));
        assert_eq!(info.use_panorama_viewer, Some(false));
        assert_eq!(info.cropped_area_image_width_pixels, Some(8192));
        assert_eq!(info.cropped_area_image_height_pixels, Some(4096));
        assert!(info.is_equirectangular());
    }

    #[test]
    fn parse_gpano_absent_returns_empty() {
        // SAMPLE_XMP_STR は xtw:* / dc:* のみで GPano プロパティを持たない
        let info = parse_gpano(SAMPLE_XMP_STR.as_bytes());
        // パース自体は通るが、is_populated は false
        assert!(info.map(|i| !i.is_populated()).unwrap_or(false));
    }

    #[test]
    fn parse_gpano_case_insensitive_bool_and_projection() {
        let xml = r#"<x:xmpmeta xmlns:x='adobe:ns:meta/'>
          <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>
            <rdf:Description rdf:about=''
              xmlns:GPano='http://ns.google.com/photos/1.0/panorama/'
              GPano:ProjectionType='Equirectangular'
              GPano:UsePanoramaViewer='true'/>
          </rdf:RDF>
        </x:xmpmeta>"#;
        let info = parse_gpano(xml.as_bytes()).expect("should parse");
        assert_eq!(info.use_panorama_viewer, Some(true));
        // ProjectionType の大文字 e でも is_equirectangular() は true
        assert!(info.is_equirectangular());
    }

    #[test]
    fn read_panorama_info_from_jpeg_app1() {
        // GPano プロパティ入り XMP を JPEG APP1 に詰めて、bytes 経路でパース
        let xml = r#"<?xml version='1.0'?>
<x:xmpmeta xmlns:x='adobe:ns:meta/'>
  <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>
    <rdf:Description rdf:about=''
      xmlns:GPano='http://ns.google.com/photos/1.0/panorama/'>
      <GPano:ProjectionType>equirectangular</GPano:ProjectionType>
      <GPano:UsePanoramaViewer>True</GPano:UsePanoramaViewer>
    </rdf:Description>
  </rdf:RDF>
</x:xmpmeta>"#;
        let xmp_id = b"http://ns.adobe.com/xap/1.0/\0";
        let payload: Vec<u8> = xmp_id.iter().chain(xml.as_bytes()).copied().collect();
        let mut jpeg: Vec<u8> = Vec::new();
        jpeg.extend_from_slice(&[0xFF, 0xD8]); // SOI
        jpeg.extend_from_slice(&[0xFF, 0xE1]); // APP1
        let seg_len = (payload.len() + 2) as u16;
        jpeg.extend_from_slice(&seg_len.to_be_bytes());
        jpeg.extend_from_slice(&payload);
        jpeg.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x02, 0xFF, 0xD9]); // SOS+EOI

        let info = read_panorama_info_from_bytes(&jpeg).expect("should parse");
        assert!(info.is_equirectangular());
        assert_eq!(info.use_panorama_viewer, Some(true));
    }

    #[test]
    fn parse_xmp_bool_recognizes_numeric_aliases() {
        assert_eq!(parse_xmp_bool("True"), Some(true));
        assert_eq!(parse_xmp_bool("true"), Some(true));
        assert_eq!(parse_xmp_bool("TRUE"), Some(true));
        assert_eq!(parse_xmp_bool("1"), Some(true));
        assert_eq!(parse_xmp_bool("False"), Some(false));
        assert_eq!(parse_xmp_bool("false"), Some(false));
        assert_eq!(parse_xmp_bool("0"), Some(false));
        assert_eq!(parse_xmp_bool("maybe"), None);
        assert_eq!(parse_xmp_bool(""), None);
    }

    // ---- 属性値の正規化 (XML 1.0) ----

    /// 属性値を読む 4 箇所 (xtw 属性 / `rdf:resource` / `xmp:Rating` / GPano 属性) が
    /// XML 1.0 の属性値正規化を通していることを固定する。すなわち
    /// 実体参照・文字参照は展開され、値の中の `\t` と `\n` は空白 1 個になる。
    ///
    /// quick-xml の属性値取得 API を差し替えるときに XML バージョンを取り違えると
    /// ここが壊れる (1.1 を選ぶと `\u{85}` / `\u{2028}` も空白化されてしまう)。
    #[test]
    fn attribute_values_expand_entities_and_normalize_whitespace() {
        // xtw の属性形式は要素形式と違い trim しないので、正規化結果がそのまま残る。
        // `rdf:resource` も同じ decoder 経路を通る。
        let xtw = "<x:xmpmeta xmlns:x='adobe:ns:meta/'>
          <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>
            <rdf:Description rdf:about=''
              xmlns:xtw='https://mXDownloader.app/ns/x-twitter/1.0/'
              xtw:TweetId='111'
              xtw:AuthorScreenName='a'
              xtw:AuthorDisplayName='A&amp;B\tC\nD'>
              <xtw:AuthorUrl rdf:resource='https://x.com/a?b=1&amp;c=2'/>
            </rdf:Description>
          </rdf:RDF>
        </x:xmpmeta>";
        let info = parse_xmp(xtw.as_bytes()).expect("should parse");
        assert_eq!(
            info.author_display_name.as_deref(),
            Some("A&B C D"),
            "xtw 属性: &amp; は & へ、値中の \\t と \\n は空白 1 個へ"
        );
        assert_eq!(
            info.author_url.as_deref(),
            Some("https://x.com/a?b=1&c=2"),
            "rdf:resource も同じ正規化を通る"
        );

        // xmp:Rating は数値文字参照 `&#52;` = '4'。末尾 \n は空白になり trim で落ちる。
        let rating = "<x:xmpmeta xmlns:x='adobe:ns:meta/'>
          <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>
            <rdf:Description rdf:about=''
              xmlns:xmp='http://ns.adobe.com/xap/1.0/'
              xmp:Rating='&#52;\n'/>
          </rdf:RDF>
        </x:xmpmeta>";
        assert_eq!(
            parse_xmp_rating(rating.as_bytes()),
            Some(4),
            "xmp:Rating: 文字参照が展開され、空白化された \\n は trim で落ちる"
        );

        // GPano は `&#114;` = 'r'、`&#84;` = 'T'。前後の \n / \t は空白化後に trim される。
        let gpano = "<x:xmpmeta xmlns:x='adobe:ns:meta/'>
          <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>
            <rdf:Description rdf:about=''
              xmlns:GPano='http://ns.google.com/photos/1.0/panorama/'
              GPano:ProjectionType='\nequi&#114;ectangular\t'
              GPano:UsePanoramaViewer='&#84;rue'/>
          </rdf:RDF>
        </x:xmpmeta>";
        let pano = parse_gpano(gpano.as_bytes()).expect("should parse");
        assert_eq!(
            pano.projection_type.as_deref(),
            Some("equirectangular"),
            "GPano 属性: 文字参照が展開され、前後の空白は trim される"
        );
        assert_eq!(pano.use_panorama_viewer, Some(true));
    }

    // ---- read_xmp_bundle: 統合経路の同居テスト (Codex P3 第 20 ラウンド) ----

    #[test]
    fn xmp_bundle_extracts_both_xtw_and_gpano() {
        // mXD で X/Twitter から保存した 360 写真 (xtw + GPano 同居) を想定
        let xml = br#"<?xml version='1.0'?>
<x:xmpmeta xmlns:x='adobe:ns:meta/'>
  <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>
    <rdf:Description rdf:about=''
      xmlns:xtw='https://mXDownloader.app/ns/x-twitter/1.0/'
      xmlns:GPano='http://ns.google.com/photos/1.0/panorama/'>
      <xtw:TweetId>1234567890</xtw:TweetId>
      <xtw:TweetUrl>https://x.com/foo/status/1234567890</xtw:TweetUrl>
      <xtw:AuthorScreenName>foo</xtw:AuthorScreenName>
      <GPano:ProjectionType>equirectangular</GPano:ProjectionType>
      <GPano:UsePanoramaViewer>True</GPano:UsePanoramaViewer>
    </rdf:Description>
  </rdf:RDF>
</x:xmpmeta>"#;
        // JPEG APP1 にラップ
        let xmp_id = b"http://ns.adobe.com/xap/1.0/\0";
        let payload: Vec<u8> = xmp_id.iter().chain(xml.iter()).copied().collect();
        let mut jpeg: Vec<u8> = Vec::new();
        jpeg.extend_from_slice(&[0xFF, 0xD8]); // SOI
        jpeg.extend_from_slice(&[0xFF, 0xE1]); // APP1
        let seg_len = (payload.len() + 2) as u16;
        jpeg.extend_from_slice(&seg_len.to_be_bytes());
        jpeg.extend_from_slice(&payload);
        jpeg.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x02, 0xFF, 0xD9]); // SOS+EOI

        // 1 回のパケット抽出で両方拾えることを検証
        let bundle = read_xmp_bundle_from_bytes(&jpeg);
        let tweet = bundle.tweet.expect("xtw should be parsed");
        let panorama = bundle.panorama.expect("GPano should be parsed");
        assert_eq!(tweet.tweet_id.as_deref(), Some("1234567890"));
        assert_eq!(tweet.author_screen_name.as_deref(), Some("foo"));
        assert!(panorama.is_equirectangular());
        assert_eq!(panorama.use_panorama_viewer, Some(true));
    }

    #[test]
    fn xmp_bundle_returns_default_for_unrelated_bytes() {
        // XMP 無しのバイト列は両方 None
        let bundle = read_xmp_bundle_from_bytes(b"not an image");
        assert!(bundle.tweet.is_none());
        assert!(bundle.panorama.is_none());

        let bundle = read_xmp_bundle_from_bytes(&[]);
        assert!(bundle.tweet.is_none());
        assert!(bundle.panorama.is_none());
    }

    #[test]
    fn xmp_bundle_xtw_only_no_gpano() {
        // mXD 保存の通常画像 (パノラマでない、xtw のみ) は tweet のみ返す。
        // SAMPLE_XMP_STR は raw XML なので、JPEG APP1 にラップして magic を満たしてから検証。
        let xmp_id = b"http://ns.adobe.com/xap/1.0/\0";
        let payload: Vec<u8> = xmp_id
            .iter()
            .chain(SAMPLE_XMP_STR.as_bytes())
            .copied()
            .collect();
        let mut jpeg: Vec<u8> = Vec::new();
        jpeg.extend_from_slice(&[0xFF, 0xD8]); // SOI
        jpeg.extend_from_slice(&[0xFF, 0xE1]); // APP1
        let seg_len = (payload.len() + 2) as u16;
        jpeg.extend_from_slice(&seg_len.to_be_bytes());
        jpeg.extend_from_slice(&payload);
        jpeg.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x02, 0xFF, 0xD9]);

        let bundle = read_xmp_bundle_from_bytes(&jpeg);
        assert!(bundle.tweet.is_some(), "xtw should be parsed");
        assert!(
            bundle.panorama.is_none(),
            "non-panorama image should not populate panorama"
        );
    }

    #[test]
    fn xmp_bundle_gpano_only_no_xtw() {
        // 通常の GPano 画像 (mXD 経由でない、xtw なし)
        let xml = br#"<?xml version='1.0'?>
<x:xmpmeta xmlns:x='adobe:ns:meta/'>
  <rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>
    <rdf:Description rdf:about=''
      xmlns:GPano='http://ns.google.com/photos/1.0/panorama/'>
      <GPano:ProjectionType>equirectangular</GPano:ProjectionType>
      <GPano:UsePanoramaViewer>True</GPano:UsePanoramaViewer>
    </rdf:Description>
  </rdf:RDF>
</x:xmpmeta>"#;
        let xmp_id = b"http://ns.adobe.com/xap/1.0/\0";
        let payload: Vec<u8> = xmp_id.iter().chain(xml.iter()).copied().collect();
        let mut jpeg: Vec<u8> = Vec::new();
        jpeg.extend_from_slice(&[0xFF, 0xD8]);
        jpeg.extend_from_slice(&[0xFF, 0xE1]);
        let seg_len = (payload.len() + 2) as u16;
        jpeg.extend_from_slice(&seg_len.to_be_bytes());
        jpeg.extend_from_slice(&payload);
        jpeg.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x02, 0xFF, 0xD9]);

        let bundle = read_xmp_bundle_from_bytes(&jpeg);
        assert!(bundle.tweet.is_none(), "no xtw → tweet should be None");
        assert!(bundle.panorama.is_some(), "GPano should be parsed");
    }
}

#[cfg(test)]
fn legacy_extract_xmp_fallback(bytes: &[u8]) -> Option<Vec<u8>> {
    let scan = &bytes[..bytes.len().min(FALLBACK_SCAN_LIMIT)];
    let start = find_subsequence(scan, b"<x:xmpmeta")?;
    let end_needle = b"</x:xmpmeta>";
    let rel_end = find_subsequence(&scan[start..], end_needle)?;
    Some(scan[start..start + rel_end + end_needle.len()].to_vec())
}

#[cfg(test)]
#[path = "xmp_reader_partial_read_tests.rs"]
mod partial_read_tests;

#[cfg(test)]
mod agent_bound_tests {
    use super::*;

    fn png_texts(count: usize, length: usize) -> Vec<u8> {
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        for _ in 0..count {
            let mut body = b"XML:com.adobe.xmp\0".to_vec();
            body.resize(body.len() + length, b'z');
            out.extend_from_slice(&(body.len() as u32).to_be_bytes());
            out.extend_from_slice(b"tEXt");
            out.extend_from_slice(&body);
            out.extend_from_slice(&[0; 4]);
        }
        out
    }

    #[test]
    fn agent_candidate_budget_and_total_read_budget_are_independent() {
        let many = png_texts(65, 1);
        let error = read_tweet_info_from_bytes_for_agent(&many, &|| false).unwrap_err();
        assert!(error.to_string().contains("candidate budget"));
        // Three legal-sized packets exceed the total 8 MiB read allowance.
        let large = png_texts(3, 3 * 1024 * 1024);
        let error = read_tweet_info_from_bytes_for_agent(&large, &|| false).unwrap_err();
        assert!(error.to_string().contains("read budget"));
        // The UI entrance remains unlimited and retains its existing absent result.
        assert!(read_tweet_info_from_bytes(&many).is_none());
    }

    #[test]
    fn agent_packet_length_rejected_before_body_read_or_allocation() {
        let mut bytes = b"RIFF".to_vec();
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(b"WEBPXMP ");
        bytes.extend_from_slice(&((AGENT_XMP_PACKET_LIMIT + 1) as u32).to_le_bytes());
        let mut reader = XmpPacketReader {
            len: 20 + AGENT_XMP_PACKET_LIMIT + 1,
            inner: Cursor::new(bytes),
            bytes_read: 0,
            limits: Some(AgentXmpLimits {
                interrupted: &|| false,
                candidates: 0,
            }),
        };
        assert!(
            reader
                .extract(true)
                .unwrap_err()
                .to_string()
                .contains("packet/read budget")
        );
        assert_eq!(reader.bytes_read, 20);
    }

    #[test]
    fn agent_scan_observes_cancellation_and_io_errors() {
        let calls = std::cell::Cell::new(0);
        let bytes = png_texts(20, 1);
        let result = read_tweet_info_from_bytes_for_agent(&bytes, &|| {
            calls.set(calls.get() + 1);
            calls.get() > 12
        });
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::Interrupted);
        let temp = tempfile::tempdir().unwrap();
        assert_eq!(
            read_tweet_info_for_agent(&temp.path().join("missing.mp4"), &|| false)
                .unwrap_err()
                .kind(),
            io::ErrorKind::NotFound
        );
        assert!(
            read_tweet_info_from_bytes_for_agent(b"", &|| false)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn agent_video_xmp_requires_tweet_id() {
        let mut bytes = vec![0; 12];
        bytes[4..8].copy_from_slice(b"ftyp");
        bytes.extend_from_slice(br#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:xtw="https://mXDownloader.app/ns/x-twitter/1.0/" xtw:TweetId="12" xtw:TweetUrl="https://example.com/post/12"/></rdf:RDF></x:xmpmeta>"#);
        assert_eq!(
            read_tweet_info_from_bytes_for_agent(&bytes, &|| false)
                .unwrap()
                .unwrap()
                .tweet_id
                .as_deref(),
            Some("12")
        );
        let without_id = String::from_utf8_lossy(&bytes).replace("xtw:TweetId=\"12\"", "");
        assert!(
            read_tweet_info_from_bytes_for_agent(without_id.as_bytes(), &|| false)
                .unwrap()
                .is_none()
        );
    }
}
