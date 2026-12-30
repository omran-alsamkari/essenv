//! The Redis Keys tab: databases with their key counts, keys by pattern (SCAN, never KEYS), a key's
//! value (the first items of a collection), delete a key, flush a database. Talks to the running
//! Redis from Windows over RESP (`servers::resp`).

use anyhow::{Result, bail};
use serde::Serialize;
use specta::Type;

use super::resp::{Conn, Value};

/// Keys listed at most per search, and items shown at most per value.
pub const MAX_KEYS: usize = 500;
pub const MAX_ITEMS: usize = 100;

#[derive(Debug, Clone, PartialEq, Serialize, Type)]
pub struct RedisDb {
    pub index: u32,
    pub keys: f64,
    pub expires: f64,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct RedisKey {
    pub name: String,
    /// string, list, set, zset, hash, stream, ReJSON-RL, ...
    pub kind: String,
    /// Seconds left; -1 = no expiry.
    pub ttl: f64,
    /// Bytes Redis uses for it (MEMORY USAGE).
    pub size: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct RedisKeyList {
    pub keys: Vec<RedisKey>,
    /// Keys in the database (DBSIZE).
    pub total: f64,
    /// Stopped at MAX_KEYS before SCAN finished.
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct RedisItem {
    /// Hash field, sorted-set score, stream entry id, or list index.
    pub field: Option<String>,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct RedisValue {
    pub kind: String,
    pub ttl: f64,
    /// Items in a collection, bytes of a string.
    pub length: Option<f64>,
    /// A string's (or JSON document's) text.
    pub text: Option<String>,
    pub items: Vec<RedisItem>,
    /// Only the first MAX_ITEMS items are shown.
    pub truncated: bool,
}

/// `db0:keys=3,expires=1,avg_ttl=0` lines of `INFO keyspace`.
fn parse_keyspace(info: &str) -> Vec<(u32, f64, f64)> {
    info.lines()
        .filter_map(|l| {
            let (db, rest) = l.trim().split_once(':')?;
            let index = db.strip_prefix("db")?.parse().ok()?;
            let field = |name: &str| rest.split(',').find_map(|kv| kv.strip_prefix(name)?.strip_prefix('=')?.parse::<f64>().ok()).unwrap_or(0.0);
            Some((index, field("keys"), field("expires")))
        })
        .collect()
}

/// Every database (CONFIG GET databases, 16 by default) with its key counts.
pub fn databases(port: u16, password: Option<&str>) -> Result<Vec<RedisDb>> {
    let mut c = Conn::open(port, password, 0)?;
    let count = c.cmd(&["CONFIG", "GET", "databases"])?.ok()?.items().get(1).and_then(Value::int).unwrap_or(16).clamp(1, 1024) as u32;
    let info = c.cmd(&["INFO", "keyspace"])?.ok()?.text().unwrap_or_default();
    let used = parse_keyspace(&info);
    Ok((0..count)
        .map(|index| {
            let (keys, expires) = used.iter().find(|(i, ..)| *i == index).map(|(_, k, e)| (*k, *e)).unwrap_or((0.0, 0.0));
            RedisDb { index, keys, expires }
        })
        .collect())
}

/// Keys matching `pattern` (Redis glob: `*`, `?`, `[ab]`), at most MAX_KEYS, sorted by name.
pub fn keys(port: u16, password: Option<&str>, db: u32, pattern: &str) -> Result<RedisKeyList> {
    let mut c = Conn::open(port, password, db)?;
    let pattern = if pattern.trim().is_empty() { "*" } else { pattern };
    let mut names: Vec<String> = Vec::new();
    let mut cursor = "0".to_string();
    let mut truncated = false;
    // SCAN in steps (never KEYS: it blocks Redis on a big database); at most 1000 steps.
    for _ in 0..1000 {
        let reply = c.cmd(&["SCAN", &cursor, "MATCH", pattern, "COUNT", "1000"])?.ok()?;
        let [next, batch] = reply.items() else { bail!("unexpected SCAN reply") };
        cursor = next.text().unwrap_or_else(|| "0".into());
        for k in batch.items() {
            if let Some(k) = k.text() {
                if !names.contains(&k) {
                    names.push(k);
                }
            }
        }
        if names.len() >= MAX_KEYS {
            truncated = names.len() > MAX_KEYS || cursor != "0";
            names.truncate(MAX_KEYS);
            break;
        }
        if cursor == "0" {
            break;
        }
    }
    if cursor != "0" && names.len() < MAX_KEYS {
        truncated = true;
    }
    names.sort();
    let total = c.cmd(&["DBSIZE"])?.int().unwrap_or(0) as f64;
    let cmds: Vec<Vec<&[u8]>> = names
        .iter()
        .flat_map(|n| [vec![&b"TYPE"[..], n.as_bytes()], vec![&b"TTL"[..], n.as_bytes()], vec![&b"MEMORY"[..], &b"USAGE"[..], n.as_bytes()]])
        .collect();
    let replies = if cmds.is_empty() { Vec::new() } else { c.pipeline(&cmds)? };
    let keys = names
        .into_iter()
        .zip(replies.chunks(3))
        .map(|(name, r)| RedisKey { kind: r[0].text().unwrap_or_default(), ttl: r[1].int().unwrap_or(-1) as f64, size: r[2].int().map(|n| n as f64), name })
        .filter(|k| k.kind != "none") // expired or deleted since SCAN
        .collect();
    Ok(RedisKeyList { keys, total, truncated })
}

fn texts(v: &Value) -> Vec<String> {
    v.items().iter().map(|i| i.text().unwrap_or_default()).collect()
}

/// Pairs of a flat [field, value, field, value] reply.
fn pairs(v: &Value) -> Vec<RedisItem> {
    texts(v).chunks(2).map(|p| RedisItem { field: Some(p[0].clone()), value: p.get(1).cloned().unwrap_or_default() }).collect()
}

/// A stream entry: `[id, [field, value, ...]]` shown as id + `field=value ...`.
fn stream_entry(e: &Value) -> RedisItem {
    let [id, fields] = e.items() else { return RedisItem { field: None, value: String::new() } };
    let value = texts(fields).chunks(2).map(|p| format!("{}={}", p[0], p.get(1).map(String::as_str).unwrap_or(""))).collect::<Vec<_>>().join("  ");
    RedisItem { field: id.text(), value }
}

/// SSCAN / HSCAN until MAX_ITEMS items (or the end).
fn scan_items(c: &mut Conn, cmd: &str, key: &str, per_item: usize) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut cursor = "0".to_string();
    for _ in 0..100 {
        let reply = c.cmd(&[cmd, key, &cursor, "COUNT", "100"])?.ok()?;
        let [next, batch] = reply.items() else { bail!("unexpected {cmd} reply") };
        cursor = next.text().unwrap_or_else(|| "0".into());
        out.extend(texts(batch));
        if out.len() >= MAX_ITEMS * per_item || cursor == "0" {
            break;
        }
    }
    out.truncate(MAX_ITEMS * per_item);
    Ok(out)
}

pub fn value(port: u16, password: Option<&str>, db: u32, key: &str) -> Result<RedisValue> {
    let mut c = Conn::open(port, password, db)?;
    let kind = c.cmd(&["TYPE", key])?.ok()?.text().unwrap_or_default();
    if kind == "none" {
        bail!("The key {key} does not exist (it may have expired)");
    }
    let ttl = c.cmd(&["TTL", key])?.int().unwrap_or(-1) as f64;
    let last = (MAX_ITEMS - 1).to_string();
    let mut v = RedisValue { kind: kind.clone(), ttl, length: None, text: None, items: Vec::new(), truncated: false };
    let len = |c: &mut Conn, cmd: &str| -> Result<f64> { Ok(c.cmd(&[cmd, key])?.ok()?.int().unwrap_or(0) as f64) };
    match kind.as_str() {
        "string" => {
            v.length = Some(len(&mut c, "STRLEN")?);
            v.text = c.cmd(&["GET", key])?.ok()?.text();
        }
        "list" => {
            v.length = Some(len(&mut c, "LLEN")?);
            v.items = texts(&c.cmd(&["LRANGE", key, "0", &last])?.ok()?).into_iter().enumerate().map(|(i, value)| RedisItem { field: Some(i.to_string()), value }).collect();
        }
        "set" => {
            v.length = Some(len(&mut c, "SCARD")?);
            v.items = scan_items(&mut c, "SSCAN", key, 1)?.into_iter().map(|value| RedisItem { field: None, value }).collect();
        }
        "zset" => {
            v.length = Some(len(&mut c, "ZCARD")?);
            // [member, score, ...]: shown as score + member.
            v.items = texts(&c.cmd(&["ZRANGE", key, "0", &last, "WITHSCORES"])?.ok()?).chunks(2).map(|p| RedisItem { field: p.get(1).cloned(), value: p[0].clone() }).collect();
        }
        "hash" => {
            v.length = Some(len(&mut c, "HLEN")?);
            v.items = pairs(&Value::Array(scan_items(&mut c, "HSCAN", key, 2)?.into_iter().map(|s| Value::Bulk(s.into_bytes())).collect()));
        }
        "stream" => {
            v.length = Some(len(&mut c, "XLEN")?);
            v.items = c.cmd(&["XRANGE", key, "-", "+", "COUNT", &MAX_ITEMS.to_string()])?.ok()?.items().iter().map(stream_entry).collect();
        }
        // Redis 8 includes JSON: the whole document as text.
        "ReJSON-RL" => v.text = c.cmd(&["JSON.GET", key])?.ok()?.text(),
        // Other module types (time series, vector sets, probabilistic): type, TTL and size only.
        _ => {}
    }
    v.truncated = v.length.is_some_and(|n| kind != "string" && n > v.items.len() as f64);
    Ok(v)
}

/// Delete one key. False when it was already gone.
pub fn delete(port: u16, password: Option<&str>, db: u32, key: &str) -> Result<bool> {
    let mut c = Conn::open(port, password, db)?;
    let n = c.cmd(&["DEL", key])?.ok()?.int().unwrap_or(0);
    tracing::info!("Redis: deleted a key in database {db}");
    Ok(n > 0)
}

/// Delete every key of one database.
pub fn flush(port: u16, password: Option<&str>, db: u32) -> Result<()> {
    let mut c = Conn::open(port, password, db)?;
    c.cmd(&["FLUSHDB"])?.ok()?;
    tracing::info!("Redis: flushed database {db}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyspace_counts_are_read() {
        let info = "# Keyspace\r\ndb0:keys=3,expires=1,avg_ttl=0,subexpiry=0\r\ndb15:keys=12,expires=0,avg_ttl=0\r\n";
        assert_eq!(parse_keyspace(info), vec![(0, 3.0, 1.0), (15, 12.0, 0.0)]);
        assert!(parse_keyspace("# Keyspace\r\n").is_empty());
    }

    #[test]
    fn hash_and_stream_replies_become_items() {
        let b = |s: &str| Value::Bulk(s.as_bytes().to_vec());
        let h = pairs(&Value::Array(vec![b("f1"), b("v1"), b("f2"), b("v2")]));
        assert_eq!((h[1].field.as_deref(), h[1].value.as_str()), (Some("f2"), "v2"));
        let e = stream_entry(&Value::Array(vec![b("1-0"), Value::Array(vec![b("a"), b("1"), b("b"), b("2")])]));
        assert_eq!((e.field.as_deref(), e.value.as_str()), (Some("1-0"), "a=1  b=2"));
    }
}
