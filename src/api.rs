use plugin_toolkit::api_client::ApiClientBuilder;
use plugin_toolkit::json::UpstreamJson;
use plugin_toolkit::prelude::*;
use plugin_toolkit::progenitor_client::QueryParam;
use plugin_toolkit::reqwest::{Client as HttpClient, RequestBuilder};
use plugin_toolkit::secrets::Secret;
use plugin_toolkit::serde_json;

const PAGE: usize = 500;

pub struct Abs {
    base_url: String,
    http: HttpClient,
}

#[orca::object(partial_eq)]
pub struct Library {
    pub id: String,
    pub name: String,
    pub media_type: String,
    pub provider: String,
    pub hide_single_book_series: bool,
}

#[orca::object(eq, ord)]
pub struct SeriesEntry {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub name: String,
    pub sequence: Option<String>,
}

#[orca::object(partial_eq)]
pub struct Item {
    pub id: String,
    pub library_id: String,
    pub media_type: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub authors: Vec<String>,
    pub narrators: Vec<String>,
    pub series: Vec<SeriesEntry>,
    pub asin: Option<String>,
    pub isbn: Option<String>,
    pub published_year: Option<String>,
    pub is_missing: bool,
    pub is_invalid: bool,
    pub duration: Option<f64>,
    pub audio_file_count: Option<usize>,
    pub size: Option<u64>,
    pub path: Option<String>,
}

#[orca::object(partial_eq)]
pub struct Series {
    pub id: String,
    pub name: String,
    pub library_id: String,
    pub book_count: usize,
}

#[orca::object(partial_eq)]
pub struct ProviderBook {
    pub title: String,
    pub authors: Vec<String>,
    pub series: Vec<SeriesEntry>,
    pub asin: Option<String>,
    pub isbn: Option<String>,
}

#[orca::object(default, eq, verbatim, serialize_only, no_schema)]
pub struct MetadataPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authors: Option<Vec<NameOnly>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub narrators: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub series: Option<Vec<SeriesEntry>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asin: Option<Option<String>>,
}

#[orca::object(eq, verbatim, serialize_only, no_schema)]
pub struct NameOnly {
    pub name: String,
}

#[orca::object(verbatim, serialize_only, no_schema, no_clone)]
struct MetadataBody<'a> {
    metadata: &'a MetadataPatch,
}

#[orca::object(serialize_only, no_schema)]
struct MatchRequest {
    provider: String,
    override_details: bool,
    override_cover: bool,
    title: String,
    author: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    asin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    isbn: Option<String>,
}

impl Abs {
    pub fn new(base_url: &str, token: &Secret<String>) -> Result<Self> {
        let http = ApiClientBuilder::new().bearer(token).build()?;
        Ok(Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            http,
        })
    }

    /// True when ABS filters series lists by tag or explicit-content permissions,
    /// which hides series with no books.
    pub async fn token_is_restricted(&self) -> Result<bool> {
        let me = self.get_json("/api/me", &[]).await?;
        let perms = &me["permissions"];
        Ok(perms["accessAllTags"] != true || perms["accessExplicitContent"] != true)
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url, path)
    }

    async fn send(&self, label: String, req: RequestBuilder, write: bool) -> Result<UpstreamJson> {
        let resp = req.send().await.map_err(|e| anyhow!("{label}: {e}"))?;
        let status = resp.status();
        let body = resp.text().await.map_err(|e| anyhow!("{label}: {e}"))?;
        // ABS answers a missing item with a bare `Not Found`; other 404s (wrong base URL,
        // proxy pages) are real errors.
        if status.as_u16() == 404 && body == "Not Found" {
            return Err(NotFound(format!("{label}: HTTP 404 {}", error_excerpt(&body))).into());
        }
        if !status.is_success() {
            bail!("{label}: HTTP {} {}", status.as_u16(), error_excerpt(&body));
        }
        match serde_json::from_str(&body) {
            Ok(v) => Ok(v),
            Err(_) if !write && body.trim().is_empty() => Ok(UpstreamJson::Null),
            Err(_) if !write => Ok(UpstreamJson::String(body)),
            Err(_) => bail!("{label}: expected JSON, got {}", error_excerpt(&body)),
        }
    }

    async fn get_json(&self, path: &str, query: &[(&str, String)]) -> Result<UpstreamJson> {
        let req = query
            .iter()
            .fold(self.http.get(self.url(path)), |r, (k, v)| {
                r.query(&QueryParam::new(k, v))
            });
        self.send(format!("GET {path}"), req, false).await
    }

    async fn send_json<B: Serialize>(
        &self,
        method: &str,
        path: &str,
        body: &B,
    ) -> Result<UpstreamJson> {
        let req = match method {
            "POST" => self.http.post(self.url(path)),
            "PATCH" => self.http.patch(self.url(path)),
            _ => bail!("unsupported method {method}"),
        };
        self.send(format!("{method} {path}"), req.json(body), true)
            .await
    }

    pub async fn libraries(&self) -> Result<Vec<Library>> {
        let v = self.get_json("/api/libraries", &[]).await?;
        Ok(arr(&v["libraries"]).iter().map(parse_library).collect())
    }

    pub async fn library(&self, id: &str) -> Result<Library> {
        check_id(id)?;
        let v = self.get_json(&format!("/api/libraries/{id}"), &[]).await?;
        Ok(parse_library(v.get("library").unwrap_or(&v)))
    }

    pub async fn scan(&self, library_id: &str, force: bool) -> Result<()> {
        check_id(library_id)?;
        let path = if force {
            format!("/api/libraries/{library_id}/scan?force=1")
        } else {
            format!("/api/libraries/{library_id}/scan")
        };
        let req = self.http.post(self.url(&path));
        self.send(format!("POST {path}"), req, false)
            .await
            .map(|_| ())
    }

    pub async fn match_library(&self, library_id: &str) -> Result<()> {
        check_id(library_id)?;
        self.get_json(&format!("/api/libraries/{library_id}/matchall"), &[])
            .await
            .map(|_| ())
    }

    pub async fn items(&self, library_id: &str) -> Result<Vec<Item>> {
        check_id(library_id)?;
        let path = format!("/api/libraries/{library_id}/items");
        let mut out = Vec::new();
        for page in 0.. {
            let v = self
                .get_json(
                    &path,
                    &[
                        ("limit", PAGE.to_string()),
                        ("page", page.to_string()),
                        ("minified", "1".into()),
                    ],
                )
                .await?;
            let results = arr(&v["results"]);
            out.extend(results.iter().map(|i| parse_item(i, library_id)));
            let total = v["total"].as_u64().unwrap_or(0) as usize;
            if results.len() < PAGE || out.len() >= total {
                break;
            }
        }
        Ok(out)
    }

    pub async fn item(&self, item_id: &str) -> Result<Item> {
        check_id(item_id)?;
        let v = self
            .get_json(
                &format!("/api/items/{item_id}"),
                &[("expanded", "1".into())],
            )
            .await?;
        let lib = v["libraryId"].as_str().unwrap_or_default().to_string();
        Ok(parse_item(&v, &lib))
    }

    /// One page of items, for callers that need a few rather than the whole library.
    pub async fn items_page(
        &self,
        library_id: &str,
        limit: usize,
        page: usize,
    ) -> Result<Vec<Item>> {
        check_id(library_id)?;
        let v = self
            .get_json(
                &format!("/api/libraries/{library_id}/items"),
                &[
                    ("limit", limit.to_string()),
                    ("page", page.to_string()),
                    ("minified", "1".into()),
                ],
            )
            .await?;
        Ok(arr(&v["results"])
            .iter()
            .map(|i| parse_item(i, library_id))
            .collect())
    }

    pub async fn series(&self, library_id: &str) -> Result<Vec<Series>> {
        Ok(self
            .series_with_books(library_id)
            .await?
            .into_iter()
            .map(|(s, _)| s)
            .collect())
    }

    pub async fn series_with_books(&self, library_id: &str) -> Result<Vec<(Series, Vec<Item>)>> {
        check_id(library_id)?;
        let path = format!("/api/libraries/{library_id}/series");
        let mut out = Vec::new();
        for page in 0.. {
            let v = self
                .get_json(
                    &path,
                    &[("limit", PAGE.to_string()), ("page", page.to_string())],
                )
                .await?;
            let results = arr(&v["results"]);
            out.extend(results.iter().map(|s| {
                let lib = s["libraryId"].as_str().unwrap_or(library_id);
                let books: Vec<Item> = arr(&s["books"])
                    .iter()
                    .map(|b| parse_item(b, lib))
                    .collect();
                let series = Series {
                    id: str_of(&s["id"]),
                    name: str_of(&s["name"]),
                    library_id: lib.to_string(),
                    book_count: books.len(),
                };
                (series, books)
            }));
            let total = v["total"].as_u64().unwrap_or(0) as usize;
            if results.len() < PAGE || out.len() >= total {
                break;
            }
        }
        Ok(out)
    }

    pub async fn update_metadata(&self, item_id: &str, patch: &MetadataPatch) -> Result<bool> {
        check_id(item_id)?;
        let body = MetadataBody { metadata: patch };
        let v = self
            .send_json("PATCH", &format!("/api/items/{item_id}/media"), &body)
            .await?;
        Ok(v["updated"].as_bool().unwrap_or(false))
    }

    pub async fn scan_item(&self, item_id: &str) -> Result<()> {
        check_id(item_id)?;
        let path = format!("/api/items/{item_id}/scan");
        let req = self.http.post(self.url(&path));
        self.send(format!("POST {path}"), req, false)
            .await
            .map(|_| ())
    }

    pub async fn delete_item(&self, item_id: &str, hard: bool) -> Result<()> {
        check_id(item_id)?;
        let path = if hard {
            format!("/api/items/{item_id}?hard=1")
        } else {
            format!("/api/items/{item_id}")
        };
        let req = self.http.delete(self.url(&path));
        self.send(format!("DELETE {path}"), req, false)
            .await
            .map(|_| ())
    }

    pub async fn match_item(
        &self,
        item: &Item,
        provider: &str,
        override_details: bool,
    ) -> Result<bool> {
        check_id(&item.id)?;
        let body = MatchRequest {
            provider: provider.to_string(),
            override_details,
            override_cover: false,
            title: item.title.clone(),
            author: item.authors.first().cloned().unwrap_or_default(),
            asin: item.asin.clone(),
            isbn: item.isbn.clone(),
        };
        let v = self
            .send_json("POST", &format!("/api/items/{}/match", item.id), &body)
            .await?;
        Ok(v["updated"].as_bool().unwrap_or(false))
    }

    pub async fn search_books(&self, item: &Item, provider: &str) -> Result<Vec<ProviderBook>> {
        let title = item.asin.clone().unwrap_or_else(|| item.title.clone());
        let v = self
            .get_json(
                "/api/search/books",
                &[
                    ("provider", provider.to_string()),
                    ("title", title),
                    ("author", item.authors.first().cloned().unwrap_or_default()),
                    ("id", item.id.clone()),
                ],
            )
            .await?;
        Ok(arr(&v).iter().map(parse_provider_book).collect())
    }
}

#[derive(Debug)]
pub struct NotFound(String);

impl std::fmt::Display for NotFound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NotFound {}

pub fn is_not_found(e: &plugin_toolkit::anyhow::Error) -> bool {
    e.downcast_ref::<NotFound>().is_some()
}

const ERROR_EXCERPT: usize = 256;

fn error_excerpt(body: &str) -> String {
    let body = plugin_toolkit::logging::scrub(body.trim());
    body.char_indices()
        .nth(ERROR_EXCERPT)
        .map_or(&*body, |(i, _)| &body[..i])
        .to_string()
}

pub fn check_id(id: &str) -> Result<()> {
    if id.is_empty()
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        bail!("invalid audiobookshelf id {id:?}");
    }
    Ok(())
}

fn arr(v: &UpstreamJson) -> &[UpstreamJson] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}

fn str_of(v: &UpstreamJson) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn opt_str(v: &UpstreamJson) -> Option<String> {
    match v {
        UpstreamJson::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        UpstreamJson::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn names(list: &UpstreamJson, joined: &UpstreamJson) -> Vec<String> {
    let from_list: Vec<String> = arr(list)
        .iter()
        .filter_map(|a| opt_str(&a["name"]).or_else(|| opt_str(a)))
        .collect();
    if !from_list.is_empty() {
        return from_list;
    }
    joined
        .as_str()
        .map(|s| {
            s.split(", ")
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

pub fn parse_series_name(joined: &str) -> Vec<SeriesEntry> {
    joined
        .split(", ")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(series_entry)
        .collect()
}

/// Parses `Name` or `Name #sequence`. Splits on the last ` #` only when the rest is a
/// valid sequence, so `Club #9 Stories` stays one name.
pub fn series_entry(raw: &str) -> SeriesEntry {
    let raw = raw.trim();
    match raw.rsplit_once(" #") {
        Some((name, seq)) if is_sequence(seq) => SeriesEntry {
            id: None,
            name: name.trim().to_string(),
            sequence: Some(seq.to_string()),
        },
        _ => SeriesEntry {
            id: None,
            name: raw.to_string(),
            sequence: None,
        },
    }
}

fn is_sequence(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
}

fn series_of(md: &UpstreamJson) -> Vec<SeriesEntry> {
    let list = arr(&md["series"]);
    if !list.is_empty() {
        return list
            .iter()
            .filter_map(|s| {
                let name = opt_str(&s["name"]).or_else(|| opt_str(&s["series"]))?;
                Some(SeriesEntry {
                    id: opt_str(&s["id"]),
                    name,
                    sequence: opt_str(&s["sequence"]),
                })
            })
            .collect();
    }
    if let Some(s) = md["series"].as_str() {
        return parse_series_name(s);
    }
    md["seriesName"]
        .as_str()
        .map(parse_series_name)
        .unwrap_or_default()
}

fn parse_library(l: &UpstreamJson) -> Library {
    Library {
        id: str_of(&l["id"]),
        name: str_of(&l["name"]),
        media_type: str_of(&l["mediaType"]),
        provider: str_of(&l["provider"]),
        hide_single_book_series: l["settings"]["hideSingleBookSeries"]
            .as_bool()
            .unwrap_or(false),
    }
}

pub fn parse_item(i: &UpstreamJson, library_id: &str) -> Item {
    let md = &i["media"]["metadata"];
    Item {
        id: str_of(&i["id"]),
        library_id: i["libraryId"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(library_id)
            .to_string(),
        media_type: str_of(&i["mediaType"]),
        title: str_of(&md["title"]),
        subtitle: opt_str(&md["subtitle"]),
        authors: names(&md["authors"], &md["authorName"]),
        narrators: names(&md["narrators"], &md["narratorName"]),
        series: series_of(md),
        asin: opt_str(&md["asin"]),
        isbn: opt_str(&md["isbn"]),
        published_year: opt_str(&md["publishedYear"]),
        is_missing: i["isMissing"].as_bool().unwrap_or(false),
        is_invalid: i["isInvalid"].as_bool().unwrap_or(false),
        duration: i["media"]["duration"].as_f64(),
        audio_file_count: i["media"]["numAudioFiles"].as_u64().map(|n| n as usize),
        size: i["size"].as_u64(),
        path: opt_str(&i["path"]),
    }
}

pub fn parse_provider_book(b: &UpstreamJson) -> ProviderBook {
    ProviderBook {
        title: str_of(&b["title"]),
        authors: b["author"]
            .as_str()
            .map(|s| {
                s.split(", ")
                    .map(str::trim)
                    .filter(|n| !n.is_empty())
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default(),
        series: series_of(b),
        asin: opt_str(&b["asin"]),
        isbn: opt_str(&b["isbn"]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_excerpt_scrubs_a_secret_straddling_the_cut() {
        let secret = "A1b2C3d4".repeat(5);
        let body = format!(
            "{} {{\"api_key\": \"{secret}\"}}",
            "é".repeat(ERROR_EXCERPT - 20)
        );
        let out = error_excerpt(&body);
        assert!(out.chars().count() <= ERROR_EXCERPT, "{out}");
        for w in secret.as_bytes().windows(4) {
            let w = std::str::from_utf8(w).unwrap();
            assert!(!out.contains(w), "fragment {w} leaked: {out}");
        }
    }

    #[test]
    fn minified_item_splits_joined_series_and_authors() {
        let v = json!({
            "id": "li_1", "libraryId": "lib_1", "mediaType": "book",
            "media": {"metadata": {
                "title": "Oathbringer",
                "authorName": "Brandon Sanderson",
                "seriesName": "The Stormlight Archive #3, Cosmere #7.5",
                "asin": "B06XKFW3P3"
            }}
        });
        let it = parse_item(&v, "x");
        assert_eq!(it.library_id, "lib_1");
        assert_eq!(it.authors, vec!["Brandon Sanderson"]);
        assert_eq!(
            it.series,
            vec![
                SeriesEntry {
                    id: None,
                    name: "The Stormlight Archive".into(),
                    sequence: Some("3".into())
                },
                SeriesEntry {
                    id: None,
                    name: "Cosmere".into(),
                    sequence: Some("7.5".into())
                },
            ]
        );
        assert_eq!(it.asin.as_deref(), Some("B06XKFW3P3"));
        assert_eq!(it.isbn, None);
    }

    #[test]
    fn expanded_item_reads_structured_series_and_authors() {
        let v = json!({
            "id": "li_2", "libraryId": "lib_1",
            "media": {"metadata": {
                "title": "Dune",
                "authors": [{"id": "a1", "name": "Frank Herbert"}],
                "series": [{"id": "s1", "name": "Dune", "sequence": "1"}, {"id": "s2", "name": "Saga", "sequence": null}]
            }}
        });
        let it = parse_item(&v, "");
        assert_eq!(it.authors, vec!["Frank Herbert"]);
        assert_eq!(it.series[0].sequence.as_deref(), Some("1"));
        assert_eq!(it.series[1].sequence, None);
    }

    #[test]
    fn item_reads_health_and_file_stats() {
        let it = parse_item(
            &json!({"id": "li_1", "isMissing": true, "isInvalid": false, "size": 2048,
                "media": {"duration": 3600.5, "numAudioFiles": 3, "size": 2000, "metadata": {"title": "A"}}}),
            "lib",
        );
        assert!(it.is_missing && !it.is_invalid);
        assert_eq!(it.duration, Some(3600.5));
        assert_eq!(it.audio_file_count, Some(3));
        assert_eq!(it.size, Some(2048));
        let bare = parse_item(&json!({"id": "li_2", "media": {"metadata": {}}}), "lib");
        assert_eq!((bare.audio_file_count, bare.size), (None, None));
    }

    #[test]
    fn series_entry_splits_only_on_a_trailing_sequence() {
        let e = series_entry("Club #9 Stories");
        assert_eq!((e.name.as_str(), e.sequence), ("Club #9 Stories", None));
        let e = series_entry("Club #9 Stories #2.5");
        assert_eq!(e.name, "Club #9 Stories");
        assert_eq!(e.sequence.as_deref(), Some("2.5"));
        assert_eq!(series_entry("Saga #1-3").sequence.as_deref(), Some("1-3"));
    }

    #[test]
    fn provider_book_reads_series_series_field() {
        let b = parse_provider_book(&json!({
            "title": "Dune", "author": "Frank Herbert, Someone", "asin": "B002V1OF70",
            "series": [{"series": "Dune", "sequence": "1"}]
        }));
        assert_eq!(b.authors.len(), 2);
        assert_eq!(b.series[0].name, "Dune");
        assert_eq!(b.series[0].sequence.as_deref(), Some("1"));
    }

    #[test]
    fn ids_reject_path_traversal() {
        assert!(check_id("li_abc-123").is_ok());
        assert!(check_id("../etc").is_err());
        assert!(check_id("").is_err());
    }
}
