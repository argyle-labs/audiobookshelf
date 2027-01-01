use plugin_toolkit::media::{
    identity::canonicalize, Collection, CollectionDelete, CollectionKind, CollectionQuery, DedupeRequest,
    MaintenanceChange, MaintenanceReport, MediaError, MediaIdentity, MediaItem, MediaMutation,
    MediaScanRequest, MediaType, Metadata, MetadataSet, PathChange, RescanTarget, Scope, SeriesRef,
};
use plugin_toolkit::media::{LibraryEntry, LibraryState};
use plugin_toolkit::prelude::*;
use std::collections::BTreeMap;

use crate::api::{self, Abs, Item, Library};
use crate::tools::{self, DeleteArgs, UpdateArgs};

pub fn transport(e: plugin_toolkit::anyhow::Error) -> MediaError {
    if api::is_not_found(&e) {
        MediaError::NotFound(format!("{e:#}"))
    } else {
        MediaError::Transport(format!("{e:#}"))
    }
}

fn mutation(message: String) -> MediaMutation {
    MediaMutation {
        ok: true,
        message: Some(message),
    }
}

async fn libraries(abs: &Abs, ty: MediaType) -> Result<Vec<Library>> {
    let Some(want) = crate::abs_media_type(ty) else {
        return Ok(Vec::new());
    };
    Ok(abs
        .libraries()
        .await?
        .into_iter()
        .filter(|l| l.media_type == want)
        .collect())
}

async fn all_items(abs: &Abs, ty: MediaType) -> Result<Vec<Item>> {
    let mut out = Vec::new();
    for lib in libraries(abs, ty).await? {
        out.extend(abs.items(&lib.id).await?);
    }
    Ok(out)
}

pub fn item_identity(item: &Item, ty: MediaType) -> MediaIdentity {
    let mut identity = MediaIdentity {
        title: item.title.clone(),
        year: item.published_year.as_deref().and_then(|y| y.parse().ok()),
        external_ids: Vec::new(),
        series: item.series.first().map(|s| SeriesRef {
            name: s.name.clone(),
            sequence: s.sequence.clone(),
        }),
    };
    if let Some(asin) = &item.asin {
        identity = identity.with_external_id("asin", asin, ty);
    }
    if let Some(isbn) = &item.isbn {
        identity = identity.with_external_id("isbn", isbn, ty);
    }
    identity
}

/// External ids win when the caller has any; title is the fallback for id-less identities.
fn matches(item: &Item, want: &MediaIdentity, ty: MediaType) -> bool {
    if !want.external_ids.is_empty() {
        let have: Vec<_> = item_identity(item, ty)
            .external_ids
            .iter()
            .map(canonicalize)
            .collect();
        return want
            .external_ids
            .iter()
            .any(|e| have.contains(&canonicalize(e)));
    }
    item.title.eq_ignore_ascii_case(want.title.trim())
}

fn under(item: &Item, path: &str) -> bool {
    let path = path.trim_end_matches('/');
    item.path.as_deref().is_some_and(|p| {
        let p = p.trim_end_matches('/');
        p == path || p.starts_with(&format!("{path}/")) || path.starts_with(&format!("{p}/"))
    })
}

pub async fn scoped_items(abs: &Abs, ty: MediaType, scope: &Scope) -> Result<Vec<Item>> {
    Ok(match scope {
        Scope::All => all_items(abs, ty).await?,
        Scope::Library(id) => {
            if !libraries(abs, ty).await?.iter().any(|l| l.id == *id) {
                bail!("library {id} is not a {ty:?} library on this server");
            }
            abs.items(id).await?
        }
        Scope::Item(want) => all_items(abs, ty)
            .await?
            .into_iter()
            .filter(|i| matches(i, want, ty))
            .collect(),
        Scope::Path(p) => all_items(abs, ty)
            .await?
            .into_iter()
            .filter(|i| under(i, p))
            .collect(),
    })
}

async fn resolve(abs: &Abs, ty: MediaType, want: &MediaIdentity) -> Result<Item, MediaError> {
    let mut hits = scoped_items(abs, ty, &Scope::Item(want.clone()))
        .await
        .map_err(transport)?;
    match hits.len() {
        0 => Err(MediaError::NotFound(format!(
            "no item matches {:?}",
            want.title
        ))),
        1 => abs.item(&hits.remove(0).id).await.map_err(transport),
        n => Err(MediaError::Other(format!(
            "{n} items match {:?}; pass an external id to disambiguate",
            want.title
        ))),
    }
}

pub async fn list(abs: &Abs, ty: MediaType) -> Result<Vec<MediaItem>> {
    Ok(all_items(abs, ty)
        .await?
        .into_iter()
        .map(|i| MediaItem {
            status: if i.is_missing {
                Some("missing".into())
            } else if i.is_invalid {
                Some("invalid".into())
            } else {
                None
            },
            id: i.id,
            title: i.title,
            path: i.path,
        })
        .collect())
}

pub async fn library_state(abs: &Abs, ty: MediaType, scope: &Scope) -> Result<LibraryState> {
    let items: Vec<LibraryEntry> = scoped_items(abs, ty, scope)
        .await?
        .iter()
        .map(|i| LibraryEntry {
            identity: item_identity(i, ty),
            id: Some(i.id.clone()),
            editions: Vec::new(),
        })
        .collect();
    Ok(LibraryState {
        item_count: items.len() as u64,
        items,
    })
}

async fn scan_items(abs: &Abs, items: &[Item], dry_run: bool) -> Result<MediaMutation> {
    if !dry_run {
        for i in items {
            abs.scan_item(&i.id).await?;
        }
    }
    let ids: Vec<&str> = items.iter().map(|i| i.id.as_str()).collect();
    let verb = if dry_run { "would scan" } else { "scanned" };
    Ok(mutation(format!("{verb} items {}", ids.join(", "))))
}

async fn scan_libraries(abs: &Abs, libs: &[String], dry_run: bool) -> Result<MediaMutation> {
    if !dry_run {
        for id in libs {
            abs.scan(id, false).await?;
        }
    }
    let verb = if dry_run {
        "would start scan of"
    } else {
        "started scan of"
    };
    Ok(mutation(format!("{verb} libraries {}", libs.join(", "))))
}

pub async fn scan(abs: &Abs, ty: MediaType, req: &MediaScanRequest) -> Result<MediaMutation> {
    match &req.scope {
        Scope::All => {
            let ids: Vec<String> = libraries(abs, ty)
                .await?
                .into_iter()
                .map(|l| l.id)
                .collect();
            scan_libraries(abs, &ids, req.dry_run).await
        }
        Scope::Library(id) => {
            if !libraries(abs, ty).await?.iter().any(|l| l.id == *id) {
                bail!("library {id} is not a {ty:?} library on this server");
            }
            scan_libraries(abs, std::slice::from_ref(id), req.dry_run).await
        }
        scope => {
            let items = scoped_items(abs, ty, scope).await?;
            if items.is_empty() {
                bail!("no item in scope {scope:?}");
            }
            scan_items(abs, &items, req.dry_run).await
        }
    }
}

pub async fn rescan(abs: &Abs, ty: MediaType, target: &RescanTarget) -> Result<MediaMutation> {
    let items = all_items(abs, ty).await?;
    let mut hits: Vec<Item> = Vec::new();
    if !target.external_ids.is_empty() {
        let want = MediaIdentity {
            title: String::new(),
            year: None,
            external_ids: target.external_ids.clone(),
            series: None,
        };
        hits = items
            .iter()
            .filter(|i| matches(i, &want, ty))
            .cloned()
            .collect();
    }
    for p in [&target.old_path, &target.new_path].into_iter().flatten() {
        if hits.is_empty() {
            hits = items.iter().filter(|i| under(i, p)).cloned().collect();
        }
    }
    if hits.is_empty() {
        if let Some(t) = &target.title {
            let found: Vec<&Item> = items
                .iter()
                .filter(|i| i.title.eq_ignore_ascii_case(t))
                .collect();
            if found.len() == 1 {
                hits.push(found[0].clone());
            }
        }
    }
    if !hits.is_empty() {
        return scan_items(abs, &hits, false).await;
    }
    // A new or moved path has no row yet; only a library scan picks it up.
    match target.change {
        PathChange::Added | PathChange::Renamed => {
            let ids: Vec<String> = libraries(abs, ty)
                .await?
                .into_iter()
                .map(|l| l.id)
                .collect();
            scan_libraries(abs, &ids, false).await
        }
        PathChange::Deleted | PathChange::Replaced => {
            Ok(mutation("no matching item; nothing to rescan".into()))
        }
    }
}

/// `target_ref` pins the provider lookup to an ASIN or ISBN; empty re-matches by the item's own ids.
pub async fn fix_match(abs: &Abs, item_id: &str, target_ref: &str) -> Result<MediaMutation> {
    let mut item = abs.item(item_id).await?;
    let target = target_ref.trim();
    let (source, raw) = target.split_once(':').unwrap_or(("", target));
    let digits: String = raw.chars().filter(|c| *c != '-').collect();
    match source.to_ascii_lowercase().as_str() {
        _ if raw.is_empty() => {}
        "asin" | "" if raw.len() == 10 && raw.chars().all(|c| c.is_ascii_alphanumeric()) => {
            item.asin = Some(raw.to_ascii_uppercase());
        }
        "isbn" | "" if matches!(digits.len(), 10 | 13) => item.isbn = Some(digits),
        _ => bail!("target_ref must be an ASIN or ISBN, got {target_ref:?}"),
    }
    let provider = abs.library(&item.library_id).await?.provider;
    let updated = abs.match_item(&item, &provider, true).await?;
    Ok(mutation(format!(
        "matched {} against {provider}: {}",
        item.id,
        if updated { "updated" } else { "no change" }
    )))
}

pub async fn library_remove(abs: &Abs, item_id: &str) -> Result<MediaMutation> {
    let args = DeleteArgs {
        item_id: item_id.to_string(),
        hard: false,
    };
    let r = tools::delete_item(abs, args, false).await?;
    Ok(mutation(if r.already_gone {
        format!("{item_id} already gone")
    } else {
        format!("removed {item_id} from the library; files kept on disk")
    }))
}

pub async fn collection_get(
    abs: &Abs,
    ty: MediaType,
    query: &CollectionQuery,
) -> Result<Vec<Collection>> {
    if query
        .kind
        .as_ref()
        .is_some_and(|k| *k != CollectionKind::Series)
    {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for lib in libraries(abs, ty).await? {
        for (s, books) in abs.series_with_books(&lib.id).await? {
            if query.id.as_ref().is_some_and(|id| *id != s.id) {
                continue;
            }
            out.push(Collection {
                id: s.id,
                name: s.name,
                kind: CollectionKind::Series,
                items: books.iter().map(|b| item_identity(b, ty)).collect(),
            });
        }
    }
    Ok(out)
}

fn joined(list: &[String]) -> String {
    list.join(", ")
}

pub fn metadata_of(item: &Item, ty: MediaType) -> Metadata {
    let mut fields = BTreeMap::new();
    let mut put = |k: &str, v: Option<String>| {
        if let Some(v) = v.filter(|v| !v.is_empty()) {
            fields.insert(k.to_string(), v);
        }
    };
    put("id", Some(item.id.clone()));
    put("title", Some(item.title.clone()));
    put("subtitle", item.subtitle.clone());
    put("authors", Some(joined(&item.authors)));
    put("narrators", Some(joined(&item.narrators)));
    let series: Vec<String> = item
        .series
        .iter()
        .map(|s| match &s.sequence {
            Some(q) => format!("{} #{q}", s.name),
            None => s.name.clone(),
        })
        .collect();
    put("series", Some(joined(&series)));
    put("asin", item.asin.clone());
    put("isbn", item.isbn.clone());
    put("publishedYear", item.published_year.clone());
    Metadata {
        identity: item_identity(item, ty),
        fields,
    }
}

pub async fn metadata_get(
    abs: &Abs,
    ty: MediaType,
    identity: &MediaIdentity,
) -> Result<Metadata, MediaError> {
    Ok(metadata_of(&resolve(abs, ty, identity).await?, ty))
}

fn split_list(v: &str) -> Vec<String> {
    v.split(", ").map(|s| s.trim().to_string()).collect()
}

/// An empty value clears the field.
pub fn update_args(item_id: &str, fields: &BTreeMap<String, String>) -> Result<UpdateArgs> {
    let mut args = UpdateArgs {
        item_id: item_id.to_string(),
        title: None,
        authors: None,
        clear_authors: false,
        narrators: None,
        clear_narrators: false,
        series: None,
        clear_series: false,
        asin: None,
        clear_asin: false,
    };
    for (k, v) in fields {
        let v = v.trim();
        match k.as_str() {
            "title" if v.is_empty() => bail!("title cannot be cleared"),
            "title" => args.title = Some(v.to_string()),
            "authors" if v.is_empty() => args.clear_authors = true,
            "authors" => args.authors = Some(split_list(v)),
            "narrators" if v.is_empty() => args.clear_narrators = true,
            "narrators" => args.narrators = Some(split_list(v)),
            "series" if v.is_empty() => args.clear_series = true,
            "series" => args.series = Some(split_list(v)),
            "asin" if v.is_empty() => args.clear_asin = true,
            "asin" => args.asin = Some(v.to_string()),
            other => bail!("metadata key {other:?} is not settable; use title, authors, narrators, series or asin"),
        }
    }
    Ok(args)
}

pub async fn metadata_set(
    abs: &Abs,
    ty: MediaType,
    req: &MetadataSet,
) -> Result<MediaMutation, MediaError> {
    let item = resolve(abs, ty, &req.metadata.identity).await?;
    let args = update_args(&item.id, &req.metadata.fields)
        .map_err(|e| MediaError::Other(format!("{e:#}")))?;
    let r = tools::update_item(abs, args, req.dry_run)
        .await
        .map_err(transport)?;
    let mut changed = Vec::new();
    for (k, set) in [
        ("title", r.title.is_some()),
        ("authors", r.authors.is_some()),
        ("narrators", r.narrators.is_some()),
        ("series", r.series.is_some()),
        ("asin", r.asin.is_some()),
    ] {
        if set {
            changed.push(k);
        }
    }
    let verb = match (req.dry_run, changed.is_empty()) {
        (_, true) => "no change for",
        (true, false) => "would update",
        (false, false) => "updated",
    };
    Ok(mutation(format!(
        "{verb} {}: {}",
        item.id,
        changed.join(", ")
    )))
}

fn abridged(i: &Item) -> bool {
    [Some(&i.title), i.subtitle.as_ref()]
        .into_iter()
        .flatten()
        .any(|t| {
            let t = t.to_lowercase();
            t.contains("abridged") && !t.contains("unabridged")
        })
}

fn bitrate(i: &Item) -> u64 {
    match (i.size, i.duration) {
        (Some(size), Some(d)) if d > 0.0 => (size as f64 * 8.0 / d) as u64,
        _ => 0,
    }
}

/// Healthy first, then single-file, unabridged, and higher bitrate.
fn keeper_rank(i: &Item) -> (bool, bool, bool, u64) {
    (
        !i.is_missing && !i.is_invalid,
        i.audio_file_count == Some(1),
        !abridged(i),
        bitrate(i),
    )
}

fn find(parent: &mut [usize], x: usize) -> usize {
    let mut r = x;
    while parent[r] != r {
        r = parent[r];
    }
    parent[x] = r;
    r
}

/// Items sharing an ASIN, ISBN, or series + sequence, joined transitively.
pub fn duplicate_groups(items: &[Item], ty: MediaType) -> Vec<Vec<&Item>> {
    let mut parent: Vec<usize> = (0..items.len()).collect();
    let mut first: BTreeMap<String, usize> = BTreeMap::new();
    for (idx, i) in items.iter().enumerate() {
        let mut keys: Vec<String> = item_identity(i, ty)
            .external_ids
            .iter()
            .map(|e| {
                let e = canonicalize(e);
                format!("{}:{}", e.source, e.id)
            })
            .collect();
        keys.extend(i.series.iter().filter_map(|s| {
            let q = s.sequence.as_deref()?.trim();
            let q = q
                .parse::<f64>()
                .map_or_else(|_| q.to_lowercase(), |n| n.to_string());
            Some(format!("series:{}#{q}", s.name.to_lowercase()))
        }));
        for k in keys {
            match first.get(&k) {
                Some(&j) => {
                    let (a, b) = (find(&mut parent, idx), find(&mut parent, j));
                    parent[a] = b;
                }
                None => {
                    first.insert(k, idx);
                }
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<&Item>> = BTreeMap::new();
    for (idx, item) in items.iter().enumerate() {
        let root = find(&mut parent, idx);
        groups.entry(root).or_default().push(item);
    }
    groups.into_values().filter(|g| g.len() > 1).collect()
}

/// Losers are soft-deleted (files kept) so a wrong keeper choice is recoverable by a rescan.
pub async fn dedupe(abs: &Abs, ty: MediaType, req: &DedupeRequest) -> Result<MaintenanceReport> {
    let items = scoped_items(abs, ty, &req.scope).await?;
    let mut changes = Vec::new();
    for group in duplicate_groups(&items, ty) {
        let keeper = group
            .iter()
            .max_by(|a, b| {
                keeper_rank(a)
                    .cmp(&keeper_rank(b))
                    .then_with(|| b.id.cmp(&a.id))
            })
            .copied()
            .unwrap_or(group[0]);
        for loser in group.iter().filter(|i| i.id != keeper.id) {
            let mut action = "remove".to_string();
            let mut detail = format!("{} duplicates {} ({})", loser.id, keeper.id, keeper.title);
            if !req.dry_run {
                if let Err(e) = library_remove(abs, &loser.id).await {
                    action = "remove_failed".into();
                    detail = format!("{detail}: {e:#}");
                }
            }
            changes.push(MaintenanceChange {
                identity: Some(item_identity(loser, ty)),
                action,
                detail: Some(detail),
            });
        }
    }
    Ok(MaintenanceReport {
        applied: !req.dry_run,
        changes,
    })
}

pub async fn collection_delete(
    abs: &Abs,
    ty: MediaType,
    req: &CollectionDelete,
) -> Result<MediaMutation, MediaError> {
    for lib in libraries(abs, ty).await.map_err(transport)? {
        let Some(series) = abs
            .series(&lib.id)
            .await
            .map_err(transport)?
            .into_iter()
            .find(|s| s.id == req.id)
        else {
            continue;
        };
        if series.book_count > 0 {
            return Err(MediaError::Other(format!(
                "series {} still has {} books; audiobookshelf drops a series only once it is empty",
                series.id, series.book_count
            )));
        }
        let r = tools::prune_series(abs, Some(&lib.id), Some(&req.id), req.dry_run)
            .await
            .map_err(transport)?;
        if let Some(f) = r.skipped.iter().chain(&r.failed).find(|f| f.id == req.id) {
            return Err(MediaError::Other(f.error.clone()));
        }
        let mut notes = r.warnings;
        notes.extend(r.host_issues.into_iter().map(|f| format!("{}: {}", f.id, f.error)));
        let verb = if req.dry_run { "would remove" } else { "removed" };
        let mut message = format!("{verb} empty series {}", req.id);
        if !notes.is_empty() {
            message = format!("{message} ({})", notes.join("; "));
        }
        return Ok(mutation(message));
    }
    Err(MediaError::NotFound(format!("series {}", req.id)))
}
