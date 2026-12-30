//! The Typesense Collections tab: collections with their document counts and fields, a
//! collection's first documents and a search, delete a collection. Talks to the running Typesense
//! over its HTTP API on 127.0.0.1 with the admin API key.

use std::time::Duration;

use anyhow::{Context, Result, bail};
use reqwest::Url;
use serde::Serialize;
use serde_json::Value;
use specta::Type;

/// Documents shown at most per collection / search.
pub const MAX_DOCS: usize = 20;

pub struct Api {
    base: Url,
    key: String,
    http: reqwest::blocking::Client,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct TsField {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct TsCollection {
    pub name: String,
    pub documents: f64,
    pub fields: Vec<TsField>,
}

#[derive(Debug, Clone, Serialize, Type)]
pub struct TsDocuments {
    /// Each document as indented JSON.
    pub documents: Vec<String>,
    /// All documents of the collection, or the hits of a search.
    pub total: f64,
}

/// A collection name from the UI: any text Typesense allows, URL-encoded later; only empty, too
/// long or control characters are refused.
pub fn check_name(name: &str) -> Result<()> {
    if name.is_empty() || name.len() > 256 || name.chars().any(char::is_control) {
        bail!("Not a collection name: {name}");
    }
    Ok(())
}

impl Api {
    pub fn new(port: u16, key: String) -> Result<Api> {
        let http = crate::runtime::local_http().timeout(Duration::from_secs(30)).build()?;
        Ok(Api { base: Url::parse(&format!("http://127.0.0.1:{port}/"))?, key, http })
    }

    /// A URL from path segments (each one encoded) and query pairs.
    fn url(&self, segments: &[&str], query: &[(&str, &str)]) -> Url {
        let mut url = self.base.clone();
        url.path_segments_mut().expect("http URL").pop_if_empty().extend(segments);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        url
    }

    fn send(&self, req: reqwest::blocking::RequestBuilder) -> Result<Value> {
        let res = req.header("X-TYPESENSE-API-KEY", &self.key).send().context("connecting to Typesense")?;
        let status = res.status();
        let body: Value = res.json().unwrap_or(Value::Null);
        if !status.is_success() {
            let msg = body.get("message").and_then(Value::as_str).unwrap_or("no reason given");
            bail!("Typesense: {msg} ({status})");
        }
        Ok(body)
    }

    pub fn collections(&self) -> Result<Vec<TsCollection>> {
        Ok(parse_collections(&self.send(self.http.get(self.url(&["collections"], &[])))?))
    }

    /// The first documents of a collection, or the hits of a search when `query` is not empty.
    pub fn documents(&self, name: &str, query: &str) -> Result<TsDocuments> {
        check_name(name)?;
        let info = self.send(self.http.get(self.url(&["collections", name], &[])))?;
        let fields = query_fields(&info);
        let q = query.trim();
        let per_page = MAX_DOCS.to_string();
        if !q.is_empty() && fields.is_empty() {
            bail!("{name} has no text fields to search");
        }
        let query_by = fields.join(",");
        let mut params = vec![("q", if q.is_empty() { "*" } else { q }), ("per_page", per_page.as_str())];
        if !query_by.is_empty() {
            params.push(("query_by", query_by.as_str()));
        }
        let r = self.send(self.http.get(self.url(&["collections", name, "documents", "search"], &params)))?;
        let documents: Vec<String> = r
            .get("hits")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|h| h.get("document"))
            .map(|d| serde_json::to_string_pretty(d).unwrap_or_default())
            .collect();
        let total = r.get("found").and_then(Value::as_f64).unwrap_or(documents.len() as f64);
        Ok(TsDocuments { documents, total })
    }

    pub fn delete_collection(&self, name: &str) -> Result<()> {
        check_name(name)?;
        self.send(self.http.delete(self.url(&["collections", name], &[])))?;
        tracing::info!("Typesense: deleted collection {name}");
        Ok(())
    }
}

fn parse_collections(list: &Value) -> Vec<TsCollection> {
    let mut out: Vec<TsCollection> = list
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            Some(TsCollection {
                name: c.get("name")?.as_str()?.to_string(),
                documents: c.get("num_documents").and_then(Value::as_f64).unwrap_or(0.0),
                fields: c
                    .get("fields")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|f| Some(TsField { name: f.get("name")?.as_str()?.to_string(), kind: f.get("type")?.as_str()?.to_string() }))
                    .collect(),
            })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// The fields a search can go through: indexed text fields with a plain name (not the `.*` of an
/// auto schema).
fn query_fields(collection: &Value) -> Vec<String> {
    collection
        .get("fields")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|f| matches!(f.get("type").and_then(Value::as_str), Some("string" | "string[]" | "string*")))
        .filter(|f| f.get("index").and_then(Value::as_bool) != Some(false))
        .filter_map(|f| f.get("name")?.as_str())
        .filter(|n| !n.contains('*'))
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn collections_with_counts_and_fields() {
        let list = json!([
            { "name": "movies", "num_documents": 3, "fields": [{ "name": "title", "type": "string" }, { "name": "year", "type": "int32" }] },
            { "name": "books", "num_documents": 0, "fields": [] }
        ]);
        let c = parse_collections(&list);
        assert_eq!(c.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["books", "movies"]);
        assert_eq!(c[1].documents, 3.0);
        assert_eq!(c[1].fields.iter().map(|f| format!("{}:{}", f.name, f.kind)).collect::<Vec<_>>(), ["title:string", "year:int32"]);
    }

    #[test]
    fn searches_go_through_indexed_text_fields() {
        let c = json!({ "fields": [
            { "name": "title", "type": "string" }, { "name": "tags", "type": "string[]" },
            { "name": "secret", "type": "string", "index": false }, { "name": "year", "type": "int32" },
            { "name": ".*", "type": "auto" }
        ] });
        assert_eq!(query_fields(&c), ["title", "tags"]);
    }

    #[test]
    fn names_are_encoded_not_refused() {
        assert!(check_name("my movies/2026").is_ok());
        assert!(check_name("").is_err() && check_name("a\nb").is_err());
        let api = Api::new(8108, "k".into()).unwrap();
        assert_eq!(api.url(&["collections", "a/b ?"], &[("q", "x y")]).as_str(), "http://127.0.0.1:8108/collections/a%2Fb%20%3F?q=x+y");
    }
}
