//! The Meilisearch Indexes tab: indexes with their document counts, an index's documents and a
//! search, delete an index, create a dump. Talks to the running Meilisearch over its HTTP API on
//! 127.0.0.1, with the master key when one is set.

use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde::Serialize;
use serde_json::Value;
use specta::Type;

/// Documents shown at most per index / search.
pub const MAX_DOCS: usize = 20;

pub struct Api {
    base: String,
    key: Option<String>,
    http: reqwest::blocking::Client,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct MeiliIndex {
    pub uid: String,
    pub primary_key: Option<String>,
    pub documents: f64,
    /// Bytes of its documents (rawDocumentDbSize), when Meilisearch reports it.
    pub size: Option<f64>,
    pub indexing: bool,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct MeiliDocuments {
    /// Each document as indented JSON.
    pub documents: Vec<String>,
    /// All documents of the index, or the (estimated) hits of a search.
    pub total: f64,
}

/// Index names: what Meilisearch allows (letters, digits, `-`, `_`), checked before a URL is made.
pub fn check_uid(uid: &str) -> Result<()> {
    if uid.is_empty() || uid.len() > 400 || !uid.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        bail!("Not an index name: {uid}");
    }
    Ok(())
}

impl Api {
    pub fn new(port: u16, key: Option<String>) -> Result<Api> {
        let http = crate::runtime::local_http().timeout(Duration::from_secs(30)).build()?;
        Ok(Api { base: format!("http://127.0.0.1:{port}"), key, http })
    }

    fn send(&self, req: reqwest::blocking::RequestBuilder) -> Result<Value> {
        let req = match &self.key {
            Some(k) => req.bearer_auth(k),
            None => req,
        };
        let res = req.send().context("connecting to Meilisearch")?;
        let status = res.status();
        let body: Value = res.json().unwrap_or(Value::Null);
        if !status.is_success() {
            let msg = body.get("message").and_then(Value::as_str).unwrap_or("no reason given");
            bail!("Meilisearch: {msg} ({status})");
        }
        Ok(body)
    }

    fn get(&self, path: &str) -> Result<Value> {
        self.send(self.http.get(format!("{}{path}", self.base)))
    }

    /// Wait until a queued task is done; its error when it failed.
    fn wait_task(&self, uid: u64, timeout: Duration, cancelled: &dyn Fn() -> bool) -> Result<Value> {
        let start = Instant::now();
        loop {
            let task = self.get(&format!("/tasks/{uid}"))?;
            match task.get("status").and_then(Value::as_str) {
                Some("succeeded") => return Ok(task),
                Some("failed") | Some("canceled") => {
                    let msg = task.pointer("/error/message").and_then(Value::as_str).unwrap_or("the task failed");
                    bail!("Meilisearch: {msg}");
                }
                _ if start.elapsed() > timeout => bail!("Meilisearch is still working on it (task {uid}); see its Tasks later"),
                _ if cancelled() => bail!("Cancelled"),
                _ => std::thread::sleep(Duration::from_millis(250)),
            }
        }
    }

    pub fn indexes(&self) -> Result<Vec<MeiliIndex>> {
        let list = self.get("/indexes?limit=1000")?;
        let stats = self.get("/stats")?;
        Ok(parse_indexes(&list, &stats))
    }

    /// The first documents of an index, or the hits of a search when `query` is not empty.
    pub fn documents(&self, uid: &str, query: &str) -> Result<MeiliDocuments> {
        check_uid(uid)?;
        let (docs, total) = if query.trim().is_empty() {
            let r = self.get(&format!("/indexes/{uid}/documents?limit={MAX_DOCS}"))?;
            (r.get("results").cloned(), r.get("total").and_then(Value::as_f64))
        } else {
            let r = self.send(self.http.post(format!("{}/indexes/{uid}/search", self.base)).json(&serde_json::json!({ "q": query, "limit": MAX_DOCS })))?;
            (r.get("hits").cloned(), r.get("estimatedTotalHits").or_else(|| r.get("totalHits")).and_then(Value::as_f64))
        };
        let documents: Vec<String> = docs.as_ref().and_then(Value::as_array).into_iter().flatten().map(|d| serde_json::to_string_pretty(d).unwrap_or_default()).collect();
        Ok(MeiliDocuments { total: total.unwrap_or(documents.len() as f64), documents })
    }

    pub fn delete_index(&self, uid: &str) -> Result<()> {
        check_uid(uid)?;
        let task = self.send(self.http.delete(format!("{}/indexes/{uid}", self.base)))?;
        let id = task.get("taskUid").and_then(Value::as_u64).context("Meilisearch did not queue the delete")?;
        self.wait_task(id, Duration::from_secs(60), &|| false)?;
        tracing::info!("Meilisearch: deleted index {uid}");
        Ok(())
    }

    /// Create a dump (every index, settings and keys) in the dumps folder; returns its file name.
    pub fn create_dump(&self, log: &dyn Fn(String), cancelled: &dyn Fn() -> bool) -> Result<String> {
        let task = self.send(self.http.post(format!("{}/dumps", self.base)))?;
        let id = task.get("taskUid").and_then(Value::as_u64).context("Meilisearch did not queue the dump")?;
        log(format!("Meilisearch is writing the dump (task {id})..."));
        let done = self.wait_task(id, Duration::from_secs(3600), cancelled)?;
        let name = done.pointer("/details/dumpUid").and_then(Value::as_str).map(|u| format!("{u}.dump")).context("the dump task has no file name")?;
        log(format!("Dump written: {name}"));
        tracing::info!("Meilisearch: dump {name} created");
        Ok(name)
    }
}

/// Indexes from `/indexes` with their counts from `/stats`, by name.
fn parse_indexes(list: &Value, stats: &Value) -> Vec<MeiliIndex> {
    let mut out: Vec<MeiliIndex> = list
        .get("results")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|i| {
            let uid = i.get("uid")?.as_str()?.to_string();
            let s = stats.pointer(&format!("/indexes/{uid}"));
            let num = |name: &str| s.and_then(|s| s.get(name)).and_then(Value::as_f64);
            Some(MeiliIndex {
                primary_key: i.get("primaryKey").and_then(Value::as_str).map(str::to_string),
                documents: num("numberOfDocuments").unwrap_or(0.0),
                size: num("rawDocumentDbSize"),
                indexing: s.and_then(|s| s.get("isIndexing")).and_then(Value::as_bool).unwrap_or(false),
                uid,
            })
        })
        .collect();
    out.sort_by(|a, b| a.uid.cmp(&b.uid));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn indexes_get_their_counts() {
        let list = json!({ "results": [{ "uid": "movies", "primaryKey": "id" }, { "uid": "books", "primaryKey": null }], "total": 2 });
        let stats = json!({ "indexes": { "movies": { "numberOfDocuments": 3, "rawDocumentDbSize": 4096, "isIndexing": false } } });
        let i = parse_indexes(&list, &stats);
        assert_eq!(i.iter().map(|x| x.uid.as_str()).collect::<Vec<_>>(), ["books", "movies"]);
        assert_eq!((i[1].documents, i[1].size, i[1].primary_key.as_deref()), (3.0, Some(4096.0), Some("id")));
        assert_eq!((i[0].documents, i[0].size, i[0].primary_key.as_deref()), (0.0, None, None));
    }

    #[test]
    fn index_names_are_checked() {
        assert!(check_uid("e2e_movies-2").is_ok());
        for bad in ["", "a/b", "a b", "../x", "é"] {
            assert!(check_uid(bad).is_err(), "{bad}");
        }
    }
}
