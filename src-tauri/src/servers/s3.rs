//! Essenv's own S3 client, for the Buckets tab of its object storage servers (RustFS, MinIO): AWS
//! Signature V4 (region us-east-1, path-style addresses) over HTTP on 127.0.0.1. Buckets, objects by
//! prefix, new / delete bucket, upload / download (streamed, with progress and Cancel), delete
//! object.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use hmac::{Hmac, Mac};
use serde::Serialize;
use sha2::{Digest, Sha256};
use specta::Type;

/// Objects listed at most per folder.
pub const MAX_OBJECTS: usize = 200;
const REGION: &str = "us-east-1";
/// The payload hash for a body that is streamed (not hashed first): S3 allows it.
const UNSIGNED: &str = "UNSIGNED-PAYLOAD";

pub struct Client {
    port: u16,
    user: String,
    password: String,
    http: reqwest::blocking::Client,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct Bucket {
    pub name: String,
    /// ISO date, as S3 gives it.
    pub created: String,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct S3Object {
    /// The full key; a folder ends with `/`.
    pub key: String,
    pub folder: bool,
    pub size: f64,
    pub modified: Option<String>,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct ObjectList {
    /// Folders first, then objects.
    pub objects: Vec<S3Object>,
    /// More than `MAX_OBJECTS` in this folder.
    pub truncated: bool,
}

// ------------------------------------------------------------------ names

/// S3's bucket naming rules: 3-63 lower-case letters, digits, `.` and `-`, starting and ending with a
/// letter or digit, not shaped like an IP address.
pub fn check_bucket(name: &str) -> Result<()> {
    let ok_chars = name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-');
    let edges = name.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) && name.chars().last().is_some_and(|c| c.is_ascii_alphanumeric());
    let ip = name.split('.').count() == 4 && name.split('.').all(|p| p.parse::<u8>().is_ok());
    if !(3..=63).contains(&name.len()) || !ok_chars || !edges || name.contains("..") || ip {
        bail!("A bucket name is 3 to 63 lower-case letters, digits, dots and dashes, starting and ending with a letter or digit: {name}");
    }
    Ok(())
}

/// An object key: 1 to 1024 bytes, no control characters, no `.` / `..` segments (a URL would drop
/// them and reach another object).
pub fn check_key(key: &str) -> Result<()> {
    if key.is_empty() || key.len() > 1024 || key.chars().any(char::is_control) || key.starts_with('/') || key.split('/').any(|p| p == "." || p == "..") {
        bail!("Not an object name: {key}");
    }
    Ok(())
}

/// A prefix (folder) to list: empty, or a key ending with `/`.
pub fn check_prefix(prefix: &str) -> Result<()> {
    if !prefix.is_empty() && (check_key(prefix).is_err() || !prefix.ends_with('/')) {
        bail!("Not a folder: {prefix}");
    }
    Ok(())
}

// ------------------------------------------------------------------ signing

/// S3's URI encoding: everything but `A-Z a-z 0-9 - _ . ~` as `%XX` (and `/` too, unless a path).
fn uri_encode(s: &str, keep_slash: bool) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b'/' if keep_slash => out.push('/'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hmac(key: &[u8], data: &str) -> Vec<u8> {
    let mut m = Hmac::<Sha256>::new_from_slice(key).expect("HMAC takes any key length");
    m.update(data.as_bytes());
    m.finalize().into_bytes().to_vec()
}

/// The `Authorization` header of a request (Signature V4). `headers` are the signed ones (lower-case
/// names), `host` included.
fn authorization(user: &str, password: &str, method: &str, path: &str, query: &[(&str, &str)], headers: &[(&str, &str)], payload_hash: &str, amz_date: &str) -> String {
    let day = &amz_date[..8];
    let mut q: Vec<(String, String)> = query.iter().map(|(k, v)| (uri_encode(k, false), uri_encode(v, false))).collect();
    q.sort();
    let canonical_query = q.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&");
    let mut h: Vec<(String, String)> = headers.iter().map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_string())).collect();
    h.sort();
    let canonical_headers: String = h.iter().map(|(k, v)| format!("{k}:{v}\n")).collect();
    let signed = h.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(";");
    let canonical = format!("{method}\n{}\n{canonical_query}\n{canonical_headers}\n{signed}\n{payload_hash}", uri_encode(path, true));
    let scope = format!("{day}/{REGION}/s3/aws4_request");
    let to_sign = format!("AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}", hex(&Sha256::digest(canonical.as_bytes())));
    let key = hmac(&hmac(&hmac(&hmac(format!("AWS4{password}").as_bytes(), day), REGION), "s3"), "aws4_request");
    format!("AWS4-HMAC-SHA256 Credential={user}/{scope}, SignedHeaders={signed}, Signature={}", hex(&hmac(&key, &to_sign)))
}

// ------------------------------------------------------------------ requests

/// S3's error message (`<Error><Code>..</Code><Message>..</Message></Error>`), else the status.
fn error_text(status: reqwest::StatusCode, body: &str) -> String {
    let doc = roxmltree::Document::parse(body).ok();
    let field = |name: &str| doc.as_ref()?.descendants().find(|n| n.has_tag_name(name))?.text().map(str::to_string);
    match (field("Code"), field("Message")) {
        (Some(code), Some(msg)) => format!("{msg} ({code})"),
        (Some(code), None) => code,
        _ => format!("the server answered {status}"),
    }
}

impl Client {
    pub fn new(port: u16, user: String, password: String) -> Result<Client> {
        // No overall timeout: an upload or download takes as long as it takes (Cancel stops it).
        let http = crate::runtime::local_http().connect_timeout(Duration::from_secs(10)).timeout(None).build()?;
        Ok(Client { port, user, password, http })
    }

    /// A signed request. `body` None is an empty body.
    fn request(&self, method: reqwest::Method, path: &str, query: &[(&str, &str)], body: Option<reqwest::blocking::Body>) -> Result<reqwest::blocking::Response> {
        let amz_date = chrono_like_now();
        let host = format!("127.0.0.1:{}", self.port);
        let payload = if body.is_some() { UNSIGNED.to_string() } else { hex(&Sha256::digest(b"")) };
        let auth = authorization(&self.user, &self.password, method.as_str(), path, query, &[("host", &host), ("x-amz-content-sha256", &payload), ("x-amz-date", &amz_date)], &payload, &amz_date);
        let mut url = format!("http://{host}{}", uri_encode(path, true));
        if !query.is_empty() {
            let mut q: Vec<String> = query.iter().map(|(k, v)| format!("{}={}", uri_encode(k, false), uri_encode(v, false))).collect();
            q.sort();
            url = format!("{url}?{}", q.join("&"));
        }
        let mut req = self.http.request(method, url).header("x-amz-content-sha256", &payload).header("x-amz-date", &amz_date).header("authorization", auth);
        if let Some(body) = body {
            req = req.body(body);
        }
        let res = req.send().context("connecting to the S3 API")?;
        if !res.status().is_success() {
            let status = res.status();
            bail!("{}", error_text(status, &res.text().unwrap_or_default()));
        }
        Ok(res)
    }

    fn get_xml(&self, path: &str, query: &[(&str, &str)]) -> Result<String> {
        Ok(self.request(reqwest::Method::GET, path, query, None)?.text()?)
    }

    pub fn buckets(&self) -> Result<Vec<Bucket>> {
        parse_buckets(&self.get_xml("/", &[])?)
    }

    /// The folders and objects directly in `prefix` (at most `MAX_OBJECTS`).
    pub fn objects(&self, bucket: &str, prefix: &str) -> Result<ObjectList> {
        check_bucket(bucket)?;
        check_prefix(prefix)?;
        let max = MAX_OBJECTS.to_string();
        let xml = self.get_xml(&format!("/{bucket}"), &[("list-type", "2"), ("prefix", prefix), ("delimiter", "/"), ("max-keys", &max)])?;
        parse_objects(&xml)
    }

    pub fn create_bucket(&self, bucket: &str) -> Result<()> {
        check_bucket(bucket)?;
        self.request(reqwest::Method::PUT, &format!("/{bucket}"), &[], None)?;
        tracing::info!("S3 on {}: made bucket {bucket}", self.port);
        Ok(())
    }

    /// Whether the bucket keeps (or kept) the old versions of its objects.
    fn versioned(&self, bucket: &str) -> Result<bool> {
        let xml = self.get_xml(&format!("/{bucket}"), &[("versioning", "")])?;
        let doc = roxmltree::Document::parse(&xml).context("reading the bucket's versioning")?;
        Ok(doc.descendants().any(|n| n.has_tag_name("Status")))
    }

    /// Delete a bucket with everything in it (objects one by one: S3's bulk delete needs an MD5
    /// header). In a versioned bucket a plain delete only hides an object, so every version goes by
    /// its id. `log` gets progress lines; `cancelled` stops between objects.
    pub fn delete_bucket(&self, bucket: &str, log: &dyn Fn(String), cancelled: &dyn Fn() -> bool) -> Result<()> {
        check_bucket(bucket)?;
        let versioned = self.versioned(bucket)?;
        let mut deleted = 0usize;
        loop {
            let list: Vec<(String, Option<String>)> = if versioned {
                parse_versions(&self.get_xml(&format!("/{bucket}"), &[("versions", ""), ("max-keys", "1000")])?)?
            } else {
                let xml = self.get_xml(&format!("/{bucket}"), &[("list-type", "2"), ("max-keys", "1000")])?;
                parse_objects(&xml)?.objects.into_iter().map(|o| (o.key, None)).collect()
            };
            if list.is_empty() {
                break;
            }
            for (key, version) in list {
                if cancelled() {
                    bail!("Cancelled ({deleted} objects deleted, the bucket is still there)");
                }
                let query: Vec<(&str, &str)> = version.iter().map(|v| ("versionId", v.as_str())).collect();
                self.request(reqwest::Method::DELETE, &format!("/{bucket}/{key}"), &query, None)?;
                deleted += 1;
                if deleted % 100 == 0 {
                    log(format!("{deleted} objects deleted..."));
                }
            }
        }
        self.request(reqwest::Method::DELETE, &format!("/{bucket}"), &[], None)?;
        log(format!("Deleted bucket {bucket} ({deleted} objects)."));
        tracing::info!("S3 on {}: deleted bucket {bucket} with {deleted} objects", self.port);
        Ok(())
    }

    pub fn delete_object(&self, bucket: &str, key: &str) -> Result<()> {
        check_bucket(bucket)?;
        check_key(key)?;
        self.request(reqwest::Method::DELETE, &format!("/{bucket}/{key}"), &[], None)?;
        tracing::info!("S3 on {}: deleted {bucket}/{key}", self.port);
        Ok(())
    }

    /// Upload a file as `key`, streamed. `progress(done, total)`; `cancelled` aborts the upload.
    pub fn upload(&self, bucket: &str, key: &str, file: &Path, progress: &dyn Fn(u64, u64), cancelled: &dyn Fn() -> bool) -> Result<()> {
        check_bucket(bucket)?;
        check_key(key)?;
        let f = File::open(file).with_context(|| format!("opening {}", file.display()))?;
        let total = f.metadata()?.len();
        // A single PUT takes up to 5 GB; bigger files need a multipart upload (not in Essenv).
        if total > 5 * 1024 * 1024 * 1024 {
            bail!("{} is bigger than 5 GB: upload it with an S3 client that does multipart uploads", file.display());
        }
        // reqwest owns the body, so it shares only two atomics with it: the request runs on its own
        // thread while this one reports progress and passes Cancel on.
        let done = Arc::new(AtomicU64::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let reader = Progress { inner: f, done: done.clone(), stop: stop.clone() };
        let path = format!("/{bucket}/{key}");
        let result = std::thread::scope(|s| {
            let put = s.spawn(|| self.request(reqwest::Method::PUT, &path, &[], Some(reqwest::blocking::Body::sized(reader, total))).map(|_| ()));
            while !put.is_finished() {
                if cancelled() {
                    stop.store(true, Ordering::Relaxed);
                }
                progress(done.load(Ordering::Relaxed), total);
                std::thread::sleep(Duration::from_millis(250));
            }
            put.join().unwrap_or_else(|_| Err(anyhow::anyhow!("the upload stopped unexpectedly")))
        });
        result.map_err(|e| if stop.load(Ordering::Relaxed) { anyhow::anyhow!("Cancelled") } else { e })?;
        progress(total, total);
        tracing::info!("S3 on {}: uploaded {bucket}/{key} ({total} bytes)", self.port);
        Ok(())
    }

    /// Download `key` into `dest`: written to `<dest>.part`, renamed only when complete, so a failed
    /// or cancelled download leaves nothing and never half-replaces an existing file.
    pub fn download(&self, bucket: &str, key: &str, dest: &Path, progress: &dyn Fn(u64, u64), cancelled: &dyn Fn() -> bool) -> Result<u64> {
        check_bucket(bucket)?;
        check_key(key)?;
        let mut res = self.request(reqwest::Method::GET, &format!("/{bucket}/{key}"), &[], None)?;
        let total = res.content_length().unwrap_or(0);
        let part = dest.with_file_name(format!("{}.part", dest.file_name().and_then(|n| n.to_str()).unwrap_or("download")));
        let result = (|| -> Result<u64> {
            let mut out = File::create(&part).with_context(|| format!("writing {}", part.display()))?;
            let mut buf = vec![0u8; 256 * 1024];
            let mut done = 0u64;
            loop {
                if cancelled() {
                    bail!("Cancelled");
                }
                let n = res.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n])?;
                done += n as u64;
                progress(done, total);
            }
            out.flush()?;
            drop(out);
            // Replaces an existing file in one step: when it cannot (open in a program), the old one stays.
            fs::rename(&part, dest).with_context(|| format!("replacing {}", dest.display()))?;
            Ok(done)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&part);
        }
        let size = result?;
        tracing::info!("S3 on {}: downloaded {bucket}/{key} ({size} bytes)", self.port);
        Ok(size)
    }
}

/// The time as S3 wants it (`20261210T153627Z`), from the system clock.
fn chrono_like_now() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
    amz_date(secs)
}

/// `YYYYMMDDTHHMMSSZ` of Unix seconds (UTC).
fn amz_date(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// An upload's body: counts what was read, fails once `stop` is set (Cancel).
struct Progress {
    inner: File,
    done: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
}

impl Read for Progress {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.stop.load(Ordering::Relaxed) {
            return Err(std::io::Error::other("Cancelled"));
        }
        let n = self.inner.read(buf)?;
        self.done.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

// ------------------------------------------------------------------ XML

fn parse_buckets(xml: &str) -> Result<Vec<Bucket>> {
    let doc = roxmltree::Document::parse(xml).context("reading the bucket list")?;
    let mut out: Vec<Bucket> = doc
        .descendants()
        .filter(|n| n.has_tag_name("Bucket"))
        .filter_map(|b| {
            let text = |name: &str| b.children().find(|c| c.has_tag_name(name)).and_then(|c| c.text()).map(str::to_string);
            Some(Bucket { name: text("Name")?, created: text("CreationDate").unwrap_or_default() })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

fn parse_objects(xml: &str) -> Result<ObjectList> {
    let doc = roxmltree::Document::parse(xml).context("reading the object list")?;
    let root = doc.root_element();
    let text = |n: roxmltree::Node, name: &str| n.children().find(|c| c.has_tag_name(name)).and_then(|c| c.text()).map(str::to_string);
    let mut objects: Vec<S3Object> = root
        .children()
        .filter(|n| n.has_tag_name("CommonPrefixes"))
        .filter_map(|p| Some(S3Object { key: text(p, "Prefix")?, folder: true, size: 0.0, modified: None }))
        .collect();
    objects.extend(root.children().filter(|n| n.has_tag_name("Contents")).filter_map(|c| {
        Some(S3Object {
            key: text(c, "Key")?,
            folder: false,
            size: text(c, "Size").and_then(|s| s.parse().ok()).unwrap_or(0.0),
            modified: text(c, "LastModified"),
        })
    }));
    let truncated = text(root, "IsTruncated").as_deref() == Some("true");
    Ok(ObjectList { objects, truncated })
}

/// Every version and delete marker in a versions list: (key, version id).
fn parse_versions(xml: &str) -> Result<Vec<(String, Option<String>)>> {
    let doc = roxmltree::Document::parse(xml).context("reading the version list")?;
    let text = |n: roxmltree::Node, name: &str| n.children().find(|c| c.has_tag_name(name)).and_then(|c| c.text()).map(str::to_string);
    Ok(doc
        .root_element()
        .children()
        .filter(|n| n.has_tag_name("Version") || n.has_tag_name("DeleteMarker"))
        .filter_map(|n| Some((text(n, "Key")?, text(n, "VersionId"))))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_every_version_and_delete_marker() {
        let xml = r#"<?xml version="1.0"?><ListVersionsResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><Name>b</Name>
            <DeleteMarker><Key>a.txt</Key><VersionId>m1</VersionId><IsLatest>true</IsLatest></DeleteMarker>
            <Version><Key>a.txt</Key><VersionId>v2</VersionId><Size>3</Size></Version>
            <Version><Key>docs/b.txt</Key><VersionId>null</VersionId></Version></ListVersionsResult>"#;
        let id = |s: &str| Some(s.to_string());
        assert_eq!(parse_versions(xml).unwrap(), [("a.txt".to_string(), id("m1")), ("a.txt".to_string(), id("v2")), ("docs/b.txt".to_string(), id("null"))]);
        assert!(parse_versions("<ListVersionsResult></ListVersionsResult>").unwrap().is_empty());
    }

    /// AWS's published example (Signature V4 for S3, "GET Object" with a Range header).
    #[test]
    fn signature_matches_aws_example() {
        let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        let auth = authorization(
            "AKIAIOSFODNN7EXAMPLE",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            "GET",
            "/test.txt",
            &[],
            &[("host", "examplebucket.s3.amazonaws.com"), ("range", "bytes=0-9"), ("x-amz-content-sha256", empty), ("x-amz-date", "20130524T000000Z")],
            empty,
            "20130524T000000Z",
        );
        assert_eq!(
            auth,
            "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, SignedHeaders=host;range;x-amz-content-sha256;x-amz-date, Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
    }

    #[test]
    fn dates_are_utc_in_s3s_format() {
        assert_eq!(amz_date(0), "19700101T000000Z");
        assert_eq!(amz_date(1_369_353_600), "20130524T000000Z");
        assert_eq!(amz_date(1_796_903_804), "20261210T115644Z");
    }

    #[test]
    fn keys_are_encoded_like_s3_wants() {
        assert_eq!(uri_encode("/b/my file+ü.txt", true), "/b/my%20file%2B%C3%BC.txt");
        assert_eq!(uri_encode("a/b", false), "a%2Fb");
    }

    #[test]
    fn bucket_names_follow_s3s_rules() {
        for ok in ["e2e-photos", "abc", "a.b-c1"] {
            assert!(check_bucket(ok).is_ok(), "{ok}");
        }
        for bad in ["ab", "Photos", "-abc", "abc-", "a..b", "192.168.1.1", "a_b", &"a".repeat(64)] {
            assert!(check_bucket(bad).is_err(), "{bad}");
        }
        assert!(check_prefix("").is_ok() && check_prefix("img/").is_ok() && check_prefix("img").is_err());
        assert!(check_key("img/a b.png").is_ok());
        for bad in ["", "../x", "a/./b", "/abs", "a\nb"] {
            assert!(check_key(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn lists_are_read() {
        let b = parse_buckets(r#"<ListAllMyBucketsResult><Buckets><Bucket><Name>photos</Name><CreationDate>2026-12-10T12:00:00.000Z</CreationDate></Bucket><Bucket><Name>docs</Name><CreationDate>2026-12-09T08:00:00.000Z</CreationDate></Bucket></Buckets></ListAllMyBucketsResult>"#).unwrap();
        assert_eq!(b.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["docs", "photos"]);
        let o = parse_objects(r#"<?xml version="1.0"?><ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><IsTruncated>true</IsTruncated><Contents><Key>img/a.png</Key><Size>2048</Size><LastModified>2026-12-10T12:00:00.000Z</LastModified></Contents><CommonPrefixes><Prefix>img/sub/</Prefix></CommonPrefixes></ListBucketResult>"#).unwrap();
        assert!(o.truncated);
        assert_eq!((o.objects[0].key.as_str(), o.objects[0].folder), ("img/sub/", true));
        assert_eq!((o.objects[1].key.as_str(), o.objects[1].size), ("img/a.png", 2048.0));
        assert_eq!(error_text(reqwest::StatusCode::NOT_FOUND, "<Error><Code>NoSuchBucket</Code><Message>The bucket does not exist</Message></Error>"), "The bucket does not exist (NoSuchBucket)");
    }

    #[test]
    fn a_download_that_cannot_replace_the_file_keeps_it() {
        use std::os::windows::fs::OpenOptionsExt;
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for s in server.incoming() {
                let mut s = s.unwrap();
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf);
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nnew");
            }
        });
        let dir = std::env::temp_dir().join(format!("essenv-s3-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("report.txt");
        fs::write(&dest, "old").unwrap();
        let c = Client::new(port, "u".into(), "p".into()).unwrap();
        // Open in a program that lets others read it, but not replace it.
        let open = fs::OpenOptions::new().read(true).share_mode(1).open(&dest).unwrap();
        assert!(c.download("bucket", "report.txt", &dest, &|_, _| {}, &|| false).is_err());
        assert_eq!(fs::read_to_string(&dest).unwrap(), "old");
        assert!(!dir.join("report.txt.part").exists());
        drop(open);
        assert_eq!(c.download("bucket", "report.txt", &dest, &|_, _| {}, &|| false).unwrap(), 3);
        assert_eq!(fs::read_to_string(&dest).unwrap(), "new");
        let _ = fs::remove_dir_all(&dir);
    }
}
