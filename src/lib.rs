use plugin_toolkit::service::{
    BoxFuture, Routes, Runtime, ServiceBackend, ServiceCapability, ServiceError, ServiceStatus,
    WorkloadSpec,
};

#[derive(Debug, Clone)]
pub struct AudiobookshelfBackend {
    provider: &'static str,
}

impl AudiobookshelfBackend {
    pub fn new(provider: &'static str) -> Self {
        Self { provider }
    }
}

impl ServiceBackend for AudiobookshelfBackend {
    fn provider(&self) -> &str {
        self.provider
    }

    fn runtimes(&self) -> Vec<Runtime> {
        vec![Runtime::Docker, Runtime::Podman, Runtime::Lxc, Runtime::Vm]
    }

    fn capabilities(&self) -> Vec<ServiceCapability> {
        vec![
            ServiceCapability::Deploy,
            ServiceCapability::Backup,
            ServiceCapability::Restore,
            ServiceCapability::Configure,
            ServiceCapability::Status,
        ]
    }

    fn default_port(&self) -> u16 {
        13378
    }

    fn data_paths(&self) -> Vec<String> {
        vec!["/config".to_string()]
    }

    fn workload_spec<'a>(
        &'a self,
        _runtime: Runtime,
        _instance: &'a str,
        _routes: &'a Routes,
    ) -> BoxFuture<'a, Result<WorkloadSpec, ServiceError>> {
        Box::pin(async move { Err(ServiceError::unimplemented("audiobookshelf.workload_spec")) })
    }

    fn configure<'a>(
        &'a self,
        _instance: &'a str,
        _routes: &'a Routes,
        _config: &'a str,
    ) -> BoxFuture<'a, Result<(), ServiceError>> {
        Box::pin(async move { Err(ServiceError::unimplemented("audiobookshelf.configure")) })
    }

    fn status<'a>(
        &'a self,
        _instance: &'a str,
        _routes: &'a Routes,
    ) -> BoxFuture<'a, Result<ServiceStatus, ServiceError>> {
        Box::pin(async move { Err(ServiceError::unimplemented("audiobookshelf.status")) })
    }
}

pub mod api;
pub mod audit;
pub mod seam;
pub mod tools;

use plugin_toolkit::clap;
use plugin_toolkit::media::{
    Capability, Collection, CollectionQuery, DedupeRequest, LibraryState, MaintenanceReport,
    MediaBackend, MediaError, MediaIdentity, MediaItem, MediaMutation, MediaScanRequest, MediaType,
    MediaUnit, MediaUrl, Metadata, MetadataSet, RescanTarget, Scope, Source, SourceKind,
};
use seam::transport;

#[plugin_toolkit::endpoint_resource(plugin = "audiobookshelf")]
pub struct AudiobookshelfEndpoint {
    pub name: String,
    #[secret]
    pub token: String,
    pub enabled: bool,
}

#[derive(Debug, Clone)]
pub struct AbsMedia {
    media_type: MediaType,
}

impl AbsMedia {
    pub fn served(media_type: MediaType) -> Self {
        Self { media_type }
    }

    async fn connect(&self) -> Result<api::Abs, MediaError> {
        let rows = endpoint_db::list()
            .map_err(|e| MediaError::Transport(format!("read endpoints: {e}")))?;
        let ep = rows
            .into_iter()
            .filter(|r| r.enabled)
            .min_by(|a, b| a.name.cmp(&b.name))
            .ok_or_else(|| MediaError::NotFound("no enabled audiobookshelf endpoint".into()))?;
        tools::connect(&ep.name)
            .await
            .map_err(|e| MediaError::Transport(format!("{e:#}")))
    }
}

#[plugin_toolkit::orca_async]
impl MediaBackend for AbsMedia {
    fn name(&self) -> &str {
        "audiobookshelf"
    }
    fn media_type(&self) -> MediaType {
        self.media_type
    }
    fn capabilities(&self) -> Vec<Capability> {
        vec![
            Capability::ServedBy,
            Capability::Url,
            Capability::Units,
            Capability::List,
            Capability::LibraryRemove,
            Capability::FixMatch,
            Capability::Rescan,
            Capability::Scan,
            Capability::Collections,
            Capability::Metadata,
            Capability::LibraryState,
            Capability::SeriesAudit,
            Capability::Dedupe,
        ]
    }
    fn endpoint(&self) -> String {
        String::new()
    }

    async fn url(&self) -> Result<MediaUrl, MediaError> {
        Ok(MediaUrl {
            primary: self.connect().await?.base_url().to_string(),
            alternates: Vec::new(),
        })
    }

    async fn units(&self) -> Result<Vec<MediaUnit>, MediaError> {
        let abs = self.connect().await?;
        units(&abs, self.media_type).await.map_err(transport)
    }

    async fn list(&self) -> Result<Vec<MediaItem>, MediaError> {
        let abs = self.connect().await?;
        seam::list(&abs, self.media_type).await.map_err(transport)
    }

    async fn library_remove(&self, item_id: &str) -> Result<MediaMutation, MediaError> {
        let abs = self.connect().await?;
        seam::library_remove(&abs, item_id).await.map_err(transport)
    }

    async fn fix_match(
        &self,
        item_id: &str,
        target_ref: &str,
    ) -> Result<MediaMutation, MediaError> {
        let abs = self.connect().await?;
        seam::fix_match(&abs, item_id, target_ref)
            .await
            .map_err(transport)
    }

    async fn rescan(&self, target: &RescanTarget) -> Result<MediaMutation, MediaError> {
        let abs = self.connect().await?;
        seam::rescan(&abs, self.media_type, target)
            .await
            .map_err(transport)
    }

    async fn scan(&self, req: &MediaScanRequest) -> Result<MediaMutation, MediaError> {
        let abs = self.connect().await?;
        seam::scan(&abs, self.media_type, req)
            .await
            .map_err(transport)
    }

    async fn collection_get(&self, query: &CollectionQuery) -> Result<Vec<Collection>, MediaError> {
        let abs = self.connect().await?;
        seam::collection_get(&abs, self.media_type, query)
            .await
            .map_err(transport)
    }

    async fn metadata_get(&self, identity: &MediaIdentity) -> Result<Metadata, MediaError> {
        let abs = self.connect().await?;
        seam::metadata_get(&abs, self.media_type, identity).await
    }

    async fn metadata_set(&self, req: &MetadataSet) -> Result<MediaMutation, MediaError> {
        let abs = self.connect().await?;
        seam::metadata_set(&abs, self.media_type, req).await
    }

    async fn library_state(&self, scope: &Scope) -> Result<LibraryState, MediaError> {
        let abs = self.connect().await?;
        seam::library_state(&abs, self.media_type, scope)
            .await
            .map_err(transport)
    }

    async fn dedupe(&self, req: &DedupeRequest) -> Result<MaintenanceReport, MediaError> {
        let abs = self.connect().await?;
        seam::dedupe(&abs, self.media_type, req)
            .await
            .map_err(transport)
    }
}

pub fn abs_media_type(media_type: MediaType) -> Option<&'static str> {
    match media_type {
        MediaType::Audiobooks => Some("book"),
        MediaType::Podcasts => Some("podcast"),
        _ => None,
    }
}

pub async fn units(
    abs: &api::Abs,
    media_type: MediaType,
) -> plugin_toolkit::anyhow::Result<Vec<MediaUnit>> {
    let Some(want) = abs_media_type(media_type) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for lib in abs
        .libraries()
        .await?
        .into_iter()
        .filter(|l| l.media_type == want)
    {
        for item in abs.items(&lib.id).await? {
            if let Some(u) = to_unit(abs.base_url(), &item, media_type) {
                out.push(u);
            }
        }
    }
    Ok(out)
}

pub fn to_unit(base_url: &str, item: &api::Item, media_type: MediaType) -> Option<MediaUnit> {
    if item.title.is_empty() {
        return None;
    }
    let identity = seam::item_identity(item, media_type);
    Some(MediaUnit {
        media_type,
        identity,
        variants: Vec::new(),
        sources: vec![Source {
            method: SourceKind::AppStream,
            by: "audiobookshelf".to_string(),
            url: Some(format!(
                "{}/item/{}",
                base_url.trim_end_matches('/'),
                item.id
            )),
        }],
        downloaded_by: Vec::new(),
        served_by: vec!["audiobookshelf".to_string()],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use plugin_toolkit::media::PathChange;
    use plugin_toolkit::serde_json::{self, json};
    use std::sync::{Arc, Mutex};

    #[test]
    fn declares_provider() {
        let b = AudiobookshelfBackend::new("audiobookshelf");
        assert_eq!(b.provider(), "audiobookshelf");
    }

    #[test]
    fn media_facet_advertises_served_by_url_and_units() {
        let m = AbsMedia::served(MediaType::Audiobooks);
        assert_eq!(m.name(), "audiobookshelf");
        assert_eq!(m.media_type(), MediaType::Audiobooks);
        for cap in [
            Capability::ServedBy,
            Capability::Url,
            Capability::Units,
            Capability::List,
            Capability::LibraryRemove,
            Capability::FixMatch,
            Capability::Rescan,
            Capability::Scan,
            Capability::Collections,
            Capability::Metadata,
            Capability::LibraryState,
            Capability::SeriesAudit,
            Capability::Dedupe,
        ] {
            assert!(m.capabilities().contains(&cap), "missing {cap:?}");
        }
    }

    type Call = (String, String, plugin_toolkit::json::UpstreamJson);

    fn serve_with<F>(
        route: impl Fn(&str, &str) -> Option<(u16, String)> + 'static,
        body: F,
    ) -> Vec<Call>
    where
        F: FnOnce(),
    {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        plugin_toolkit::capsink::with_cap_sink(
            Box::new(move |cap: &str, req: &str| {
                assert_eq!(cap, "http.request");
                let req: plugin_toolkit::json::UpstreamJson = serde_json::from_str(req).unwrap();
                let url = req["url"].as_str().unwrap().to_string();
                let method = req["method"].as_str().unwrap().to_string();
                let auth = req["headers"].as_array().unwrap().iter().any(|h| {
                    h[0].as_str().unwrap().eq_ignore_ascii_case("authorization")
                        && h[1] == "Bearer tok"
                });
                assert!(auth, "missing bearer on {url}");
                let raw: Vec<u8> =
                    serde_json::from_value::<plugin_toolkit::abi::HttpRequest>(req.clone())
                        .unwrap()
                        .body;
                let sent = serde_json::from_slice(&raw)
                    .unwrap_or(plugin_toolkit::json::UpstreamJson::Null);
                let path = url.trim_start_matches("http://abs.test").to_string();
                log.lock()
                    .unwrap()
                    .push((method.clone(), path.clone(), sent));
                let (status, body) =
                    route(&method, &path).unwrap_or((404, "Not Found".to_string()));
                Ok(
                    plugin_toolkit::serde_json::to_string(&plugin_toolkit::abi::HttpResponse {
                        status,
                        headers: vec![],
                        body: body.into_bytes(),
                    })
                    .unwrap(),
                )
            }),
            body,
        );
        let out = seen.lock().unwrap().clone();
        out
    }

    fn serve<F>(
        routes: Vec<(&'static str, plugin_toolkit::json::UpstreamJson)>,
        body: F,
    ) -> Vec<String>
    where
        F: FnOnce(),
    {
        serve_with(
            move |_, path| {
                routes
                    .iter()
                    .find(|(p, _)| path == *p || path.starts_with(&format!("{p}?")))
                    .map(|(_, b)| (200, b.to_string()))
            },
            body,
        )
        .into_iter()
        .map(|(m, p, _)| format!("{m} http://abs.test{p}"))
        .collect()
    }

    fn block<T>(f: impl std::future::Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(f)
    }

    fn abs() -> api::Abs {
        api::Abs::new(
            "http://abs.test/",
            &plugin_toolkit::secrets::Secret::new("tok".to_string()),
        )
        .unwrap()
    }

    #[test]
    fn units_map_book_library_items_over_delegated_http() {
        let mut got = Vec::new();
        let calls = serve(
            vec![
                (
                    "/api/libraries",
                    json!({"libraries": [
                        {"id": "lib_books", "mediaType": "book", "provider": "audible"},
                        {"id": "lib_pods", "mediaType": "podcast"}
                    ]}),
                ),
                (
                    "/api/libraries/lib_books/items",
                    json!({"total": 1, "results": [{
                        "id": "li_wok", "libraryId": "lib_books",
                        "media": {"metadata": {
                            "title": "The Way of Kings",
                            "asin": "B0041JKFJW",
                            "isbn": "0-7653-2635-5",
                            "seriesName": "The Stormlight Archive #1"
                        }}
                    }]}),
                ),
            ],
            || got = block(units(&abs(), MediaType::Audiobooks)).unwrap(),
        );
        assert_eq!(calls.len(), 2, "{calls:?}");
        assert!(calls[1].contains("limit=500"), "{calls:?}");
        assert_eq!(got.len(), 1);
        let u = &got[0];
        assert_eq!(u.identity.title, "The Way of Kings");
        let s = u.identity.series.as_ref().unwrap();
        assert_eq!(s.name, "The Stormlight Archive");
        assert_eq!(s.sequence.as_deref(), Some("1"));
        let ids: Vec<(&str, &str)> = u
            .identity
            .external_ids
            .iter()
            .map(|e| (e.source.as_str(), e.id.as_str()))
            .collect();
        assert!(ids.contains(&("asin", "B0041JKFJW")), "{ids:?}");
        assert!(ids.contains(&("isbn", "9780765326355")), "{ids:?}");
        assert_eq!(
            u.sources[0].url.as_deref(),
            Some("http://abs.test/item/li_wok")
        );
    }

    #[test]
    fn units_are_empty_for_a_type_abs_does_not_serve() {
        let calls = serve(vec![], || {
            assert!(block(units(&abs(), MediaType::Movies)).unwrap().is_empty())
        });
        assert!(calls.is_empty());
    }

    #[test]
    fn http_errors_surface_with_status() {
        serve(vec![], || {
            let e = block(abs().libraries()).unwrap_err().to_string();
            assert!(e.contains("HTTP 404"), "{e}");
        });
    }

    #[test]
    fn search_uses_asin_and_library_provider() {
        let calls = serve(
            vec![(
                "/api/search/books",
                json!([{"title": "Dune", "asin": "B002V1OF70", "series": [{"series": "Dune", "sequence": "1"}]}]),
            )],
            || {
                let mut it = api::parse_item(
                    &json!({"id": "li_1", "media": {"metadata": {"title": "Dune", "asin": "B002V1OF70"}}}),
                    "lib",
                );
                it.authors = vec!["Frank Herbert".into()];
                let r = block(abs().search_books(&it, "audible")).unwrap();
                assert_eq!(r[0].series[0].name, "Dune");
            },
        );
        assert!(calls[0].contains("provider=audible"), "{calls:?}");
        assert!(calls[0].contains("title=B002V1OF70"), "{calls:?}");
    }

    #[test]
    fn update_patches_item_media() {
        let calls = serve(
            vec![("/api/items/li_1/media", json!({"updated": true}))],
            || {
                let patch = api::MetadataPatch {
                    title: Some("X".into()),
                    ..Default::default()
                };
                assert!(block(abs().update_metadata("li_1", &patch)).unwrap());
            },
        );
        assert_eq!(calls, vec!["PATCH http://abs.test/api/items/li_1/media"]);
    }

    #[test]
    fn items_page_until_total_with_minified() {
        let page = |n: usize, start: usize| {
            let results: Vec<_> = (start..start + n)
                .map(|i| json!({"id": format!("li_{i}"), "media": {"metadata": {"title": "t"}}}))
                .collect();
            json!({"total": 600, "results": results}).to_string()
        };
        let mut got = Vec::new();
        let calls = serve_with(
            move |_, path| {
                if path.contains("page=0") {
                    Some((200, page(500, 0)))
                } else if path.contains("page=1") {
                    Some((200, page(100, 500)))
                } else {
                    None
                }
            },
            || got = block(abs().items("lib")).unwrap(),
        );
        assert_eq!(got.len(), 600);
        assert_eq!(calls.len(), 2);
        assert!(
            calls.iter().all(|c| c.1.contains("minified=1")),
            "{calls:?}"
        );
    }

    fn update_routes() -> impl Fn(&str, &str) -> Option<(u16, String)> {
        |method, path| match (method, path) {
            ("GET", p) if p.starts_with("/api/items/li_1?") => Some((
                200,
                json!({"id": "li_1", "libraryId": "lib", "media": {"metadata": {
                    "title": "Dune", "authors": [{"name": "Frank Herbert"}],
                    "series": [{"name": "Dune", "sequence": "1"}]
                }}})
                .to_string(),
            )),
            ("PATCH", "/api/items/li_1/media") => Some((200, json!({"updated": true}).to_string())),
            _ => None,
        }
    }

    fn update_args() -> tools::UpdateArgs {
        tools::UpdateArgs {
            name: "abs".into(),
            item_id: "li_1".into(),
            title: None,
            authors: Some(vec![" Frank Herbert ".into(), "Kevin J. Anderson".into()]),
            narrators: None,
            series: Some(vec!["Dune #2".into()]),
            clear_series: false,
            asin: None,
            clear_asin: false,
            clear_authors: false,
            clear_narrators: false,
        }
    }

    #[test]
    fn update_sends_the_patch_body_over_the_wire() {
        let calls = serve_with(update_routes(), || {
            let r = block(tools::update_item(&abs(), update_args(), false)).unwrap();
            assert!(r.updated);
        });
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[1].0, "PATCH");
        assert_eq!(
            calls[1].2,
            json!({"metadata": {
                "authors": [{"name": "Frank Herbert"}, {"name": "Kevin J. Anderson"}],
                "series": [{"name": "Dune", "sequence": "2"}]
            }})
        );
    }

    #[test]
    fn dry_run_update_sends_no_patch() {
        let calls = serve_with(update_routes(), || {
            let r = block(tools::update_item(&abs(), update_args(), true)).unwrap();
            assert!(r.dry_run && !r.updated);
            assert!(r.series.is_some());
        });
        assert!(calls.iter().all(|c| c.0 == "GET"), "{calls:?}");
    }

    fn delete_routes(gone: bool) -> impl Fn(&str, &str) -> Option<(u16, String)> {
        move |method, path| match (method, path) {
            _ if gone => None,
            ("GET", p) if p.starts_with("/api/items/li_1?") => Some((
                200,
                json!({"id": "li_1", "libraryId": "lib", "media": {"metadata": {"title": "Dune"}}})
                    .to_string(),
            )),
            ("DELETE", p) if p.starts_with("/api/items/li_1") => Some((200, "OK".into())),
            _ => None,
        }
    }

    fn run_delete(gone: bool, hard: bool, dry_run: bool) -> (tools::DeleteReport, Vec<Call>) {
        let mut got = None;
        let calls = serve_with(delete_routes(gone), || {
            let args = tools::DeleteArgs {
                name: "abs".into(),
                item_id: "li_1".into(),
                hard,
            };
            got = Some(block(tools::delete_item(&abs(), args, dry_run)).unwrap());
        });
        (got.unwrap(), calls)
    }

    fn deletes(calls: &[Call]) -> Vec<String> {
        calls
            .iter()
            .filter(|c| c.0 == "DELETE")
            .map(|c| c.1.clone())
            .collect()
    }

    #[test]
    fn delete_sends_hard_only_when_asked() {
        let (r, calls) = run_delete(false, true, false);
        assert!(r.deleted && !r.already_gone);
        assert_eq!(deletes(&calls), vec!["/api/items/li_1?hard=1"]);
        let (_, calls) = run_delete(false, false, false);
        assert_eq!(deletes(&calls), vec!["/api/items/li_1"]);
        let (r, calls) = run_delete(false, true, true);
        assert!(!r.deleted && r.before.is_some());
        assert!(deletes(&calls).is_empty());
    }

    #[test]
    fn delete_of_a_missing_item_is_a_no_op() {
        let (r, calls) = run_delete(true, true, false);
        assert!(r.already_gone && !r.deleted && r.before.is_none());
        assert!(deletes(&calls).is_empty());
    }

    #[derive(Default, Clone, Copy)]
    struct PruneCase {
        hide_single: bool,
        restricted: bool,
        no_host: bool,
        collision: bool,
        case_pair: bool,
        attach_fails: bool,
        restore_fails: bool,
        me_fails: bool,
    }

    fn prune_routes(case: PruneCase) -> impl Fn(&str, &str) -> Option<(u16, String)> {
        let patches = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        move |method, path| {
            use std::sync::atomic::Ordering::SeqCst;
            let attached = patches.load(SeqCst) == 1;
            let detached = patches.load(SeqCst) >= 2 && !case.restore_fails;
            let body = match (method, path) {
                ("GET", "/api/me") if case.me_fails => return Some((500, "boom".into())),
                ("GET", "/api/me") => json!({"type": "user", "permissions": {
                    "accessAllTags": !case.restricted, "accessExplicitContent": true
                }}),
                ("GET", "/api/libraries/lib") => json!({"id": "lib", "mediaType": "book",
                    "settings": {"hideSingleBookSeries": case.hide_single}}),
                ("GET", p) if p.starts_with("/api/libraries/lib/series") => {
                    let mut results =
                        vec![json!({"id": "ser_full", "name": "Dune", "books": [{}]})];
                    if !detached {
                        results.push(json!({"id": "ser_empty", "name": "Heorot", "books": []}));
                    }
                    if case.case_pair {
                        results.push(json!({"id": "ser_lower", "name": "heorot", "books": []}));
                    }
                    if case.collision {
                        results.push(json!({"id": "ser_twin", "name": "dune", "books": []}));
                    }
                    json!({"total": results.len(), "results": results})
                }
                ("GET", p) if p.starts_with("/api/libraries/lib/items") => {
                    let series = if case.no_host { "Dune #1" } else { "" };
                    json!({"total": 2, "results": [
                        {"id": "li_sick", "isMissing": true, "media": {"metadata": {"title": "X"}}},
                        {"id": "li_1", "media": {"metadata": {"title": "Y", "seriesName": series}}}
                    ]})
                }
                ("GET", p) if p.starts_with("/api/items/li_1?") => {
                    let series = if attached {
                        json!([{"id": "ser_empty", "name": "Heorot", "sequence": null}])
                    } else {
                        json!([])
                    };
                    json!({"id": "li_1", "libraryId": "lib", "media": {"metadata": {"title": "Y", "series": series}}})
                }
                ("PATCH", "/api/items/li_1/media") => {
                    let n = patches.fetch_add(1, SeqCst);
                    if case.attach_fails && n == 0 {
                        return Some((504, "timeout".into()));
                    }
                    if case.restore_fails && n >= 1 {
                        return Some((500, "boom".into()));
                    }
                    json!({"updated": true})
                }
                _ => return None,
            };
            Some((200, body.to_string()))
        }
    }

    fn run_prune(case: PruneCase, dry_run: bool) -> (tools::PruneReport, Vec<Call>) {
        let mut got = None;
        let calls = serve_with(prune_routes(case), || {
            got = Some(block(tools::prune_series(&abs(), Some("lib"), dry_run)).unwrap())
        });
        (got.unwrap(), calls)
    }

    fn patch_bodies(calls: &[Call]) -> Vec<plugin_toolkit::json::UpstreamJson> {
        calls
            .iter()
            .filter(|c| c.0 == "PATCH")
            .map(|c| c.2.clone())
            .collect()
    }

    #[test]
    fn prune_batches_attach_and_restore_on_a_healthy_host_and_verifies() {
        let (r, calls) = run_prune(PruneCase::default(), false);
        assert_eq!(r.empty.len(), 1);
        assert_eq!(r.removed, vec!["ser_empty"]);
        assert!(r.failed.is_empty() && r.host_issues.is_empty() && r.warnings.is_empty());
        assert_eq!(
            patch_bodies(&calls),
            vec![
                json!({"metadata": {"series": [{"name": "Heorot", "sequence": null}]}}),
                json!({"metadata": {"series": []}}),
            ]
        );
        assert!(calls.iter().all(|c| !c.1.contains("page=1")), "{calls:?}");
    }

    #[test]
    fn prune_dry_run_writes_nothing() {
        let (r, calls) = run_prune(PruneCase::default(), true);
        assert_eq!(r.empty.len(), 1);
        assert!(r.removed.is_empty());
        assert!(patch_bodies(&calls).is_empty());
    }

    #[test]
    fn prune_retries_a_failed_restore_and_reports_the_host() {
        let case = PruneCase {
            restore_fails: true,
            ..Default::default()
        };
        let (r, calls) = run_prune(case, false);
        assert_eq!(patch_bodies(&calls).len(), 3);
        assert_eq!(r.host_issues.len(), 1);
        assert!(
            r.host_issues[0]
                .error
                .contains("host item li_1 left with series"),
            "{:?}",
            r.host_issues
        );
        assert!(r.removed.is_empty());
        assert_eq!(r.failed[0].id, "ser_empty");
    }

    #[test]
    fn prune_without_a_host_item_fails_each_series() {
        let case = PruneCase {
            no_host: true,
            ..Default::default()
        };
        let (r, calls) = run_prune(case, false);
        assert!(patch_bodies(&calls).is_empty());
        assert_eq!(r.failed.len(), 1);
        assert!(r.failed[0].error.contains("no healthy item"));
    }

    #[test]
    fn prune_skips_case_insensitive_name_collisions() {
        let case = PruneCase {
            collision: true,
            ..Default::default()
        };
        let (r, _) = run_prune(case, false);
        assert_eq!(r.skipped.len(), 1);
        assert_eq!(r.skipped[0].id, "ser_twin");
        assert_eq!(r.removed, vec!["ser_empty"]);
    }

    #[test]
    fn prune_re_reads_and_restores_after_an_attach_error_that_landed() {
        let case = PruneCase {
            attach_fails: true,
            ..Default::default()
        };
        let (r, calls) = run_prune(case, false);
        assert_eq!(patch_bodies(&calls).len(), 2);
        assert_eq!(r.host_issues.len(), 1);
        assert!(r.host_issues[0]
            .error
            .contains("attaching empty series failed"));
        assert_eq!(r.removed, vec!["ser_empty"]);
    }

    #[test]
    fn prune_reports_empty_case_variants_as_a_pair() {
        let case = PruneCase {
            case_pair: true,
            ..Default::default()
        };
        let (r, calls) = run_prune(case, false);
        assert!(patch_bodies(&calls).is_empty());
        let mut ids: Vec<_> = r.skipped.iter().map(|f| f.id.as_str()).collect();
        ids.sort();
        assert_eq!(ids, vec!["ser_empty", "ser_lower"]);
        assert!(r.skipped.iter().all(|f| f.error.contains("case-variant")));
    }

    #[test]
    fn delete_fails_on_a_404_that_is_not_abs_item_missing() {
        serve_with(
            |_, _| Some((404, "Cannot GET /api/items/li_1".into())),
            || {
                let args = tools::DeleteArgs {
                    name: "abs".into(),
                    item_id: "li_1".into(),
                    hard: false,
                };
                let e = block(tools::delete_item(&abs(), args, false)).unwrap_err();
                assert!(e.to_string().contains("HTTP 404"), "{e}");
            },
        );
    }

    #[test]
    fn prune_rejects_a_non_book_library() {
        serve(
            vec![
                (
                    "/api/me",
                    json!({"permissions": {"accessAllTags": true, "accessExplicitContent": true}}),
                ),
                (
                    "/api/libraries/pod",
                    json!({"id": "pod", "mediaType": "podcast"}),
                ),
            ],
            || assert!(block(tools::prune_series(&abs(), Some("pod"), true)).is_err()),
        );
    }

    #[test]
    fn prune_continues_with_a_warning_when_permissions_are_unreadable() {
        let case = PruneCase {
            me_fails: true,
            ..Default::default()
        };
        let (r, _) = run_prune(case, false);
        assert_eq!(r.removed, vec!["ser_empty"]);
        assert!(r.warnings[0].contains("could not read token permissions"));
    }

    #[test]
    fn prune_warns_when_empty_series_are_hidden() {
        let case = PruneCase {
            hide_single: true,
            restricted: true,
            ..Default::default()
        };
        let (r, _) = run_prune(case, true);
        assert_eq!(r.warnings.len(), 2, "{:?}", r.warnings);
        assert!(r.warnings.iter().any(|w| w.contains("single-book")));
        assert!(r.warnings.iter().any(|w| w.contains("permissions")));
    }

    #[test]
    fn match_sends_override_flags_and_ids() {
        let calls = serve_with(
            |m, p| {
                (m == "POST" && p == "/api/items/li_1/match")
                    .then(|| (200, json!({"updated": true}).to_string()))
            },
            || {
                let mut it = api::parse_item(
                    &json!({"id": "li_1", "media": {"metadata": {"title": "Dune", "asin": "B002V1OF70", "authorName": "Frank Herbert"}}}),
                    "lib",
                );
                it.isbn = None;
                assert!(block(abs().match_item(&it, "audible", true)).unwrap());
            },
        );
        assert_eq!(
            calls[0].2,
            json!({
                "provider": "audible", "overrideDetails": true, "overrideCover": false,
                "title": "Dune", "author": "Frank Herbert", "asin": "B002V1OF70"
            })
        );
    }

    #[test]
    fn matchall_starts_a_library_match() {
        let calls = serve(vec![("/api/libraries/lib/matchall", json!("OK"))], || {
            block(abs().match_library("lib")).unwrap()
        });
        assert_eq!(
            calls,
            vec!["GET http://abs.test/api/libraries/lib/matchall"]
        );
    }

    #[test]
    fn non_json_success_fails_a_write() {
        serve_with(
            |_, _| Some((200, "OK".to_string())),
            || {
                let patch = api::MetadataPatch {
                    title: Some("X".into()),
                    ..Default::default()
                };
                let e = block(abs().update_metadata("li_1", &patch)).unwrap_err();
                assert!(e.to_string().contains("expected JSON"), "{e}");
            },
        );
    }

    #[test]
    fn error_bodies_are_truncated_and_scrubbed() {
        serve_with(
            |_, _| {
                Some((
                    500,
                    format!(
                        r#"{{"apiToken":"supersecretvalue123","pad":"{}"}}"#,
                        "x".repeat(2000)
                    ),
                ))
            },
            || {
                let e = block(abs().libraries()).unwrap_err().to_string();
                assert!(e.len() < 400, "{}", e.len());
                assert!(!e.contains("supersecretvalue123"), "{e}");
            },
        );
    }

    #[test]
    fn connect_fails_when_the_token_secret_is_missing() {
        let caps = Arc::new(Mutex::new(Vec::new()));
        let log = caps.clone();
        let e = plugin_toolkit::capsink::with_cap_sink(
            Box::new(move |cap: &str, _: &str| {
                log.lock().unwrap().push(cap.to_string());
                match cap {
                    "secret.op" => Ok(serde_json::to_string(&plugin_toolkit::abi::SecretReply {
                        value: None,
                        found: false,
                    })
                    .unwrap()),
                    _ => Err(format!("unexpected {cap}")),
                }
            }),
            || block(tools::connect("abs")).err().unwrap(),
        );
        assert!(format!("{e:#}").contains("audiobookshelf"), "{e:#}");
        assert_eq!(*caps.lock().unwrap(), vec!["secret.op"]);
    }

    fn library_routes(m: &str, p: &str) -> Option<(u16, String)> {
        let body = match (m, p.split('?').next().unwrap()) {
            ("GET", "/api/libraries") => json!({"libraries": [
                {"id": "lib_books", "mediaType": "book", "provider": "audible"},
                {"id": "lib_pods", "mediaType": "podcast"}
            ]}),
            ("GET", "/api/libraries/lib_books") => {
                json!({"id": "lib_books", "mediaType": "book", "provider": "audible"})
            }
            ("GET", "/api/libraries/lib_books/items") => json!({"total": 3, "results": [
                {"id": "li_a", "path": "/audiobooks/Bob/1", "size": 1000, "media": {"duration": 10.0, "numAudioFiles": 1,
                    "metadata": {"title": "We Are Legion", "asin": "B01L08BJO6", "seriesName": "Bobiverse #1", "authorName": "Dennis E. Taylor"}}},
                {"id": "li_b", "path": "/audiobooks/Bob/1 (mp3)", "size": 9000, "media": {"duration": 10.0, "numAudioFiles": 12,
                    "metadata": {"title": "We Are Legion (mp3)", "seriesName": "Bobiverse #1"}}},
                {"id": "li_c", "path": "/audiobooks/Bob/2", "isMissing": true, "media": {"metadata": {"title": "For We Are Many", "seriesName": "Bobiverse #3"}}}
            ]}),
            ("GET", "/api/items/li_a") => {
                json!({"id": "li_a", "libraryId": "lib_books", "media": {"metadata": {
                "title": "We Are Legion", "asin": "B01L08BJO6",
                "authors": [{"name": "Dennis E. Taylor"}], "narrators": ["Ray Porter"],
                "series": [{"id": "ser_b", "name": "Bobiverse", "sequence": "1"}]}}})
            }
            ("GET", "/api/items/li_b") => {
                json!({"id": "li_b", "libraryId": "lib_books", "media": {"metadata": {"title": "We Are Legion (mp3)"}}})
            }
            ("GET", "/api/libraries/lib_books/series") => json!({"total": 1, "results": [
                {"id": "ser_b", "name": "Bobiverse", "books": [
                    {"id": "li_a", "media": {"metadata": {"title": "We Are Legion", "asin": "B01L08BJO6"}}}
                ]}
            ]}),
            ("POST", "/api/items/li_a/match") | ("PATCH", "/api/items/li_a/media") => {
                json!({"updated": true})
            }
            ("POST", _) | ("DELETE", _) => json!("OK"),
            _ => return None,
        };
        Some((200, body.to_string()))
    }

    fn writes(calls: &[Call]) -> Vec<String> {
        calls
            .iter()
            .filter(|(m, _, _)| m != "GET")
            .map(|(m, p, _)| format!("{m} {p}"))
            .collect()
    }

    fn run<T>(f: impl FnOnce(&api::Abs) -> T) -> (T, Vec<Call>) {
        let mut out = None;
        let calls = serve_with(library_routes, || out = Some(f(&abs())));
        (out.unwrap(), calls)
    }

    fn asin(id: &str) -> MediaIdentity {
        MediaIdentity {
            title: String::new(),
            year: None,
            external_ids: vec![plugin_toolkit::media::ExternalId {
                source: "asin".into(),
                id: id.into(),
            }],
            series: None,
        }
    }

    #[test]
    fn list_reports_items_of_the_type_with_path_and_health() {
        let (items, _) = run(|a| block(seam::list(a, MediaType::Audiobooks)).unwrap());
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].path.as_deref(), Some("/audiobooks/Bob/1"));
        assert_eq!(items[0].status, None);
        assert_eq!(items[2].status.as_deref(), Some("missing"));
    }

    #[test]
    fn library_state_scopes_by_identity() {
        let (st, _) = run(|a| {
            block(seam::library_state(
                a,
                MediaType::Audiobooks,
                &Scope::Item(asin("b01l08bjo6")),
            ))
            .unwrap()
        });
        assert_eq!(st.item_count, 1);
        assert_eq!(st.items[0].id.as_deref(), Some("li_a"));
    }

    #[test]
    fn scan_all_starts_each_library_and_dry_run_writes_nothing() {
        let req = |dry_run| MediaScanRequest {
            scope: Scope::All,
            dry_run,
        };
        let (_, calls) = run(|a| block(seam::scan(a, MediaType::Audiobooks, &req(true))).unwrap());
        assert!(writes(&calls).is_empty());
        let (_, calls) = run(|a| block(seam::scan(a, MediaType::Audiobooks, &req(false))).unwrap());
        assert_eq!(writes(&calls), vec!["POST /api/libraries/lib_books/scan"]);
    }

    #[test]
    fn scan_path_targets_the_items_under_it() {
        let req = MediaScanRequest {
            scope: Scope::Path("/audiobooks/Bob/2/".into()),
            dry_run: false,
        };
        let (_, calls) = run(|a| block(seam::scan(a, MediaType::Audiobooks, &req)).unwrap());
        assert_eq!(writes(&calls), vec!["POST /api/items/li_c/scan"]);
    }

    #[test]
    fn rescan_locates_by_id_then_path_and_falls_back_for_new_paths() {
        let target = |change, external_ids, new_path: Option<&str>| RescanTarget {
            change,
            external_ids,
            old_path: None,
            new_path: new_path.map(String::from),
            title: None,
        };
        let ids = asin("B01L08BJO6").external_ids;
        let (_, calls) = run(|a| {
            block(seam::rescan(
                a,
                MediaType::Audiobooks,
                &target(PathChange::Replaced, ids, None),
            ))
            .unwrap()
        });
        assert_eq!(writes(&calls), vec!["POST /api/items/li_a/scan"]);
        let t = target(PathChange::Added, Vec::new(), Some("/audiobooks/New"));
        let (_, calls) = run(|a| block(seam::rescan(a, MediaType::Audiobooks, &t)).unwrap());
        assert_eq!(writes(&calls), vec!["POST /api/libraries/lib_books/scan"]);
        let t = target(PathChange::Deleted, Vec::new(), None);
        let (_, calls) = run(|a| block(seam::rescan(a, MediaType::Audiobooks, &t)).unwrap());
        assert!(writes(&calls).is_empty());
    }

    #[test]
    fn fix_match_pins_the_target_asin_and_uses_the_library_provider() {
        let (m, calls) = run(|a| block(seam::fix_match(a, "li_a", "asin:b0abcdefgh")).unwrap());
        assert!(m.ok);
        let (_, _, body) = calls.iter().find(|(m, _, _)| m == "POST").unwrap();
        assert_eq!(body["asin"], "B0ABCDEFGH");
        assert_eq!(body["provider"], "audible");
        assert_eq!(body["overrideDetails"], true);
        let (r, _) = run(|a| block(seam::fix_match(a, "li_a", "nonsense")));
        assert!(r.is_err());
    }

    #[test]
    fn library_remove_is_a_soft_delete() {
        let (_, calls) = run(|a| block(seam::library_remove(a, "li_a")).unwrap());
        assert_eq!(writes(&calls), vec!["DELETE /api/items/li_a"]);
    }

    #[test]
    fn collection_get_returns_series_with_member_identities() {
        let q = CollectionQuery {
            id: None,
            kind: None,
        };
        let (c, _) = run(|a| block(seam::collection_get(a, MediaType::Audiobooks, &q)).unwrap());
        assert_eq!(c.len(), 1);
        assert_eq!(
            (c[0].id.as_str(), c[0].name.as_str()),
            ("ser_b", "Bobiverse")
        );
        assert_eq!(c[0].items[0].external_ids[0].id, "B01L08BJO6");
        let q = CollectionQuery {
            id: None,
            kind: Some(plugin_toolkit::media::CollectionKind::Readlist),
        };
        let (c, calls) =
            run(|a| block(seam::collection_get(a, MediaType::Audiobooks, &q)).unwrap());
        assert!(c.is_empty() && calls.is_empty());
    }

    #[test]
    fn metadata_get_maps_fields_by_identity() {
        let (md, _) = run(|a| {
            block(seam::metadata_get(
                a,
                MediaType::Audiobooks,
                &asin("B01L08BJO6"),
            ))
            .unwrap()
        });
        assert_eq!(md.fields["id"], "li_a");
        assert_eq!(md.fields["narrators"], "Ray Porter");
        assert_eq!(md.fields["series"], "Bobiverse #1");
        let mut by_title = asin("x");
        by_title.external_ids.clear();
        by_title.title = "no such book".into();
        let (r, _) = run(|a| block(seam::metadata_get(a, MediaType::Audiobooks, &by_title)));
        assert!(matches!(r, Err(MediaError::NotFound(_))));
    }

    #[test]
    fn metadata_set_patches_mapped_keys_and_honours_dry_run() {
        let req = |dry_run, key: &str, v: &str| MetadataSet {
            metadata: Metadata {
                identity: asin("B01L08BJO6"),
                fields: [(key.to_string(), v.to_string())].into(),
            },
            dry_run,
        };
        let (m, calls) = run(|a| {
            block(seam::metadata_set(
                a,
                MediaType::Audiobooks,
                &req(true, "series", "Bobiverse #1, Saga #2"),
            ))
            .unwrap()
        });
        assert!(writes(&calls).is_empty());
        assert!(m.message.unwrap().contains("would update"));
        let (_, calls) = run(|a| {
            block(seam::metadata_set(
                a,
                MediaType::Audiobooks,
                &req(false, "narrators", ""),
            ))
            .unwrap()
        });
        let (_, p, body) = calls.iter().find(|(m, _, _)| m == "PATCH").unwrap();
        assert_eq!(p, "/api/items/li_a/media");
        assert_eq!(body["metadata"]["narrators"], json!([]));
        let (r, _) = run(|a| {
            block(seam::metadata_set(
                a,
                MediaType::Audiobooks,
                &req(true, "genre", "x"),
            ))
        });
        assert!(matches!(r, Err(MediaError::Other(_))));
    }

    #[test]
    fn dedupe_keeps_the_single_file_copy_and_dry_run_deletes_nothing() {
        let req = |dry_run| DedupeRequest {
            scope: Scope::All,
            dry_run,
        };
        let (r, calls) =
            run(|a| block(seam::dedupe(a, MediaType::Audiobooks, &req(true))).unwrap());
        assert!(!r.applied && writes(&calls).is_empty());
        assert_eq!(r.changes.len(), 1);
        assert!(r.changes[0]
            .detail
            .as_deref()
            .unwrap()
            .starts_with("li_b duplicates li_a"));
        let (r, calls) =
            run(|a| block(seam::dedupe(a, MediaType::Audiobooks, &req(false))).unwrap());
        assert!(r.applied);
        assert_eq!(writes(&calls), vec!["DELETE /api/items/li_b"]);
    }

    #[test]
    fn default_series_audit_reads_series_sequence_from_units() {
        let (u, _) = run(|a| block(units(a, MediaType::Audiobooks)).unwrap());
        let req = plugin_toolkit::media::SeriesAuditRequest { series: None };
        let r = plugin_toolkit::media::series_audit_from_units(&u, &req);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].series, "Bobiverse");
        assert_eq!(r[0].missing_count, 1);
    }
}
