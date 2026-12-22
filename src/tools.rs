use plugin_toolkit::prelude::*;

use crate::api::{self, Abs, Item, Library, MetadataPatch, NameOnly, Series, SeriesEntry};
use crate::audit::{self, SeriesFinding};
use crate::endpoint_db;
use crate::gaps::{self, GapsSummary, SeriesGaps};
use std::collections::BTreeMap;

pub async fn connect(name: &str) -> Result<Abs> {
    let token = plugin_toolkit::secrets::resolve_scoped("audiobookshelf", name, "token")?;
    let row = endpoint_db::require(name)?;
    let base_url = route::resolve_reachable(name, &row.routes, false).await?;
    Abs::new(&base_url, token.expose_secret())
}

async fn book_libraries(abs: &Abs, library_id: Option<&str>) -> Result<Vec<Library>> {
    if let Some(id) = library_id {
        let lib = abs.library(id).await?;
        if lib.media_type != "book" {
            bail!(
                "library {id} is a {} library, not a book library",
                lib.media_type
            );
        }
        return Ok(vec![lib]);
    }
    Ok(abs
        .libraries()
        .await?
        .into_iter()
        .filter(|l| l.media_type == "book")
        .collect())
}

#[orca_struct]
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub id: String,
    pub error: String,
}

#[orca_struct(args)]
pub struct EndpointArgs {
    #[orca(description = "Registered audiobookshelf endpoint name.")]
    #[arg(long)]
    pub name: String,
}

#[orca_tool(
    id = "01a267f8-58ac-7def-a5a6-36d31f90e3a1",
    domain = "audiobookshelf",
    verb = "libraries.list",
    role = "read",
    description = "List libraries with media type and metadata provider."
)]
async fn audiobookshelf_libraries_list(args: EndpointArgs, _ctx: &ToolCtx) -> Result<Vec<Library>> {
    connect(&args.name).await?.libraries().await
}

#[orca_struct(args)]
pub struct ScanArgs {
    #[orca(description = "Registered audiobookshelf endpoint name.")]
    #[arg(long)]
    pub name: String,
    #[orca(description = "Library id.")]
    #[arg(long)]
    pub library_id: String,
    #[orca(description = "Re-scan every file, not only changed ones.")]
    #[arg(long)]
    #[serde(default)]
    pub force: bool,
}

#[orca_struct]
#[derive(Debug, Clone, PartialEq)]
pub struct ScanReport {
    pub library_id: String,
    pub force: bool,
    pub started: bool,
}

#[orca_tool(
    id = "01a267f8-58ac-71df-aa6e-23f993c0f97a",
    description = "Start a library scan (`POST /api/libraries/{id}/scan`). The scan runs in the background on the server.",
    domain = "audiobookshelf",
    verb = "library.scan",
    role = "admin",
    execute_gated = true
)]
async fn audiobookshelf_library_scan(args: ScanArgs, _ctx: &ToolCtx) -> Result<ScanReport> {
    connect(&args.name)
        .await?
        .scan(&args.library_id, args.force)
        .await?;
    Ok(ScanReport {
        library_id: args.library_id,
        force: args.force,
        started: true,
    })
}

#[orca_struct(args)]
pub struct ItemsArgs {
    #[orca(description = "Registered audiobookshelf endpoint name.")]
    #[arg(long)]
    pub name: String,
    #[orca(description = "Library id. Omitted, every book library.")]
    #[arg(long)]
    pub library_id: Option<String>,
}

#[orca_tool(
    id = "01a267f8-58ac-722b-b656-cf40269eb582",
    domain = "audiobookshelf",
    verb = "items.list",
    role = "read",
    description = "List library items with title, authors, narrators, series + sequence, ASIN and ISBN. Omitting `library_id` covers every book library, which makes this the inventory read for ebook and audiobook parity."
)]
async fn audiobookshelf_items_list(args: ItemsArgs, _ctx: &ToolCtx) -> Result<Vec<Item>> {
    let abs = connect(&args.name).await?;
    let mut out = Vec::new();
    for lib in book_libraries(&abs, args.library_id.as_deref()).await? {
        out.extend(abs.items(&lib.id).await?);
    }
    Ok(out)
}

#[orca_tool(
    id = "01a267f8-58ac-7414-b6b2-1228b4eb5aa2",
    domain = "audiobookshelf",
    verb = "series.list",
    role = "read",
    description = "List series per library with their book counts. Omitting `library_id` covers every book library."
)]
async fn audiobookshelf_series_list(args: ItemsArgs, _ctx: &ToolCtx) -> Result<Vec<Series>> {
    let abs = connect(&args.name).await?;
    let mut out = Vec::new();
    for lib in book_libraries(&abs, args.library_id.as_deref()).await? {
        out.extend(abs.series(&lib.id).await?);
    }
    Ok(out)
}

#[orca_struct(args)]
pub struct UpdateArgs {
    #[orca(description = "Registered audiobookshelf endpoint name.")]
    #[arg(long)]
    pub name: String,
    #[orca(description = "Library item id.")]
    #[arg(long)]
    pub item_id: String,
    #[arg(long)]
    pub title: Option<String>,
    #[orca(description = "Replaces the author list. Comma-separated on the CLI.")]
    #[arg(long, value_delimiter = ',')]
    pub authors: Option<Vec<String>>,
    #[orca(description = "Remove every author from the item.")]
    #[arg(long, conflicts_with = "authors")]
    #[serde(default)]
    pub clear_authors: bool,
    #[orca(description = "Replaces the narrator list. Comma-separated on the CLI.")]
    #[arg(long, value_delimiter = ',')]
    pub narrators: Option<Vec<String>>,
    #[orca(description = "Remove every narrator from the item.")]
    #[arg(long, conflicts_with = "narrators")]
    #[serde(default)]
    pub clear_narrators: bool,
    #[orca(
        description = "Replaces the item's series list. Each entry is `Name` or `Name #sequence`; repeat the flag on the CLI."
    )]
    #[arg(long)]
    pub series: Option<Vec<String>>,
    #[orca(description = "Remove every series from the item.")]
    #[arg(long, conflicts_with = "series")]
    #[serde(default)]
    pub clear_series: bool,
    #[orca(description = "Audible ASIN (or ISBN-10) the provider matches this item by.")]
    #[arg(long, conflicts_with = "clear_asin")]
    pub asin: Option<String>,
    #[orca(description = "Remove the item's ASIN.")]
    #[arg(long)]
    #[serde(default)]
    pub clear_asin: bool,
}

#[orca_struct]
#[derive(Debug, Clone, PartialEq)]
pub struct UpdateReport {
    pub item_id: String,
    pub dry_run: bool,
    pub before: Item,
    pub title: Option<String>,
    pub authors: Option<Vec<String>>,
    pub narrators: Option<Vec<String>>,
    pub series: Option<Vec<SeriesEntry>>,
    pub asin: Option<Option<String>>,
    pub updated: bool,
}

fn normalize_asin(raw: &str) -> Result<String> {
    let asin = raw.trim().to_ascii_uppercase();
    if asin.len() != 10 || !asin.chars().all(|c| c.is_ascii_alphanumeric()) {
        bail!("asin must be 10 alphanumeric characters, got {raw:?}");
    }
    Ok(asin)
}

pub fn build_patch(args: &UpdateArgs, before: &Item) -> Result<MetadataPatch> {
    let authors = replacement_names("author", &args.authors, args.clear_authors)?;
    let narrators = replacement_names("narrator", &args.narrators, args.clear_narrators)?;
    if args.clear_series && args.series.is_some() {
        bail!("pass series or clear_series, not both");
    }
    if args.clear_asin && args.asin.is_some() {
        bail!("pass asin or clear_asin, not both");
    }
    let series = if args.clear_series {
        Some(Vec::new())
    } else {
        args.series.as_ref().map(|list| {
            list.iter()
                .map(|s| api::series_entry(s))
                .collect::<Vec<_>>()
        })
    };
    if let Some(list) = &series {
        let mut seen = std::collections::BTreeSet::new();
        for s in list {
            if s.name.is_empty() {
                bail!("series names must not be empty");
            }
            // ABS keys series by lowercased name, so case variants are the same series.
            if !seen.insert(s.name.to_lowercase()) {
                bail!("series {:?} is listed more than once", s.name);
            }
        }
    }
    let asin = if args.clear_asin {
        Some(None)
    } else {
        args.asin
            .as_deref()
            .map(normalize_asin)
            .transpose()?
            .map(Some)
    };
    Ok(MetadataPatch {
        title: args.title.clone().filter(|t| *t != before.title),
        authors: authors
            .filter(|a| *a != before.authors)
            .map(|a| a.into_iter().map(|name| NameOnly { name }).collect()),
        narrators: narrators.filter(|a| *a != before.narrators),
        series: series.filter(|s| !same_series(s, &before.series)),
        asin: asin.filter(|new| {
            let old = before.asin.as_deref();
            match new {
                Some(a) => !old.is_some_and(|o| o.eq_ignore_ascii_case(a)),
                None => old.is_some(),
            }
        }),
    })
}

fn replacement_names(
    kind: &str,
    names: &Option<Vec<String>>,
    clear: bool,
) -> Result<Option<Vec<String>>> {
    if clear && names.is_some() {
        bail!("pass {kind}s or clear_{kind}s, not both");
    }
    if clear {
        return Ok(Some(Vec::new()));
    }
    let Some(names) = names else {
        return Ok(None);
    };
    let trimmed: Vec<String> = names.iter().map(|n| n.trim().to_string()).collect();
    if trimmed.iter().any(String::is_empty) {
        bail!("{kind} names must not be empty");
    }
    Ok(Some(trimmed))
}

/// ABS matches series by lowercased name, so a case-only rename is not a change it applies.
fn same_series(new: &[SeriesEntry], old: &[SeriesEntry]) -> bool {
    new.len() == old.len()
        && new.iter().zip(old).all(|(n, o)| {
            n.name.to_lowercase() == o.name.to_lowercase() && n.sequence == o.sequence
        })
}

#[orca_tool(
    id = "01a267f8-58ac-74bf-a869-b5180c59e94b",
    description = "Update an item's title, authors, narrators, series (one or more, each with a sequence), and ASIN (`PATCH /api/items/{id}/media`). Fields left out are untouched; fields already matching are not sent. `dryRun` returns the change without writing.",
    domain = "audiobookshelf",
    verb = "item.update",
    role = "admin",
    execute_gated = false,
    dry_run_aware = true
)]
async fn audiobookshelf_item_update(args: UpdateArgs, ctx: &ToolCtx) -> Result<UpdateReport> {
    let abs = connect(&args.name).await?;
    update_item(&abs, args, ctx.dry_run()).await
}

pub async fn update_item(abs: &Abs, args: UpdateArgs, dry_run: bool) -> Result<UpdateReport> {
    let before = abs.item(&args.item_id).await?;
    let patch = build_patch(&args, &before)?;
    let empty = patch == MetadataPatch::default();
    let updated = if dry_run || empty {
        false
    } else {
        abs.update_metadata(&args.item_id, &patch).await?
    };
    Ok(UpdateReport {
        item_id: args.item_id,
        dry_run,
        before,
        title: patch.title,
        authors: patch
            .authors
            .map(|a| a.into_iter().map(|n| n.name).collect()),
        narrators: patch.narrators,
        series: patch.series,
        asin: patch.asin,
        updated,
    })
}

#[orca_struct(args)]
pub struct DeleteArgs {
    #[orca(description = "Registered audiobookshelf endpoint name.")]
    #[arg(long)]
    pub name: String,
    #[orca(description = "Library item id.")]
    #[arg(long)]
    pub item_id: String,
    #[orca(description = "Also delete the item's files from disk.")]
    #[arg(long)]
    #[serde(default)]
    pub hard: bool,
}

#[orca_struct]
#[derive(Debug, Clone, PartialEq)]
pub struct DeleteReport {
    pub item_id: String,
    pub dry_run: bool,
    pub hard: bool,
    pub before: Option<Item>,
    pub deleted: bool,
    pub already_gone: bool,
}

#[orca_tool(
    id = "01a267f8-58ac-7c3e-9d41-6b2f0a8e7c15",
    description = "Delete a library item (`DELETE /api/items/{id}`). `hard` also deletes its files from disk; audiobookshelf reports success even when removing the files fails (it only logs the error), so check the share after a hard delete. Series and authors left with no books are removed by audiobookshelf. An item that is already gone is a no-op. `dryRun` returns the item without deleting.",
    domain = "audiobookshelf",
    verb = "item.delete",
    role = "admin",
    execute_gated = true,
    dry_run_aware = true
)]
async fn audiobookshelf_item_delete(args: DeleteArgs, ctx: &ToolCtx) -> Result<DeleteReport> {
    let abs = connect(&args.name).await?;
    delete_item(&abs, args, ctx.dry_run()).await
}

pub async fn delete_item(abs: &Abs, args: DeleteArgs, dry_run: bool) -> Result<DeleteReport> {
    let mut report = DeleteReport {
        item_id: args.item_id.clone(),
        dry_run,
        hard: args.hard,
        before: None,
        deleted: false,
        already_gone: false,
    };
    match abs.item(&args.item_id).await {
        Ok(item) => report.before = Some(item),
        Err(e) if api::is_not_found(&e) => {
            report.already_gone = true;
            return Ok(report);
        }
        Err(e) => return Err(e),
    }
    if dry_run {
        return Ok(report);
    }
    match abs.delete_item(&args.item_id, args.hard).await {
        Ok(()) => report.deleted = true,
        Err(e) if api::is_not_found(&e) => report.already_gone = true,
        Err(e) => return Err(e),
    }
    Ok(report)
}

#[orca_struct(args)]
pub struct PruneArgs {
    #[orca(description = "Registered audiobookshelf endpoint name.")]
    #[arg(long)]
    pub name: String,
    #[orca(description = "Library id. Omitted, every book library.")]
    #[arg(long)]
    pub library_id: Option<String>,
}

#[orca_struct]
#[derive(Debug, Clone, PartialEq)]
pub struct PruneReport {
    pub dry_run: bool,
    pub empty: Vec<Series>,
    pub removed: Vec<String>,
    pub skipped: Vec<Failure>,
    pub failed: Vec<Failure>,
    pub host_issues: Vec<Failure>,
    pub warnings: Vec<String>,
}

const HOST_PAGE: usize = 25;
const HOST_PAGES: usize = 5;

#[orca_tool(
    id = "01a267f8-58ac-7e82-a1f7-3d95c4b06e28",
    description = "Remove series with zero books. Audiobookshelf has no series delete; it drops a series when its last book leaves it. So one healthy item with no series hosts the detach: one `PATCH /api/items/{id}/media` adds every empty series by name, a second restores the host's series. The host's series end where they started, but its updatedAt changes and its metadata file is rewritten. The host is re-read before each PATCH; an edit to it landing between that read and the PATCH can still be overwritten. Empty series whose name matches another series case-insensitively are skipped, since audiobookshelf resolves series by lowercased name; so are nameless ones. `removed` lists only ids the series list no longer returns; `host_issues` reports any host the detach could not put back. Empty series are invisible when the library hides single-book series or the token is tag/explicit-restricted; both are reported in `warnings`. Omitting `library_id` covers every book library. `dryRun` lists the empty series without writing.",
    domain = "audiobookshelf",
    verb = "series.prune",
    role = "admin",
    execute_gated = true,
    dry_run_aware = true
)]
async fn audiobookshelf_series_prune(args: PruneArgs, ctx: &ToolCtx) -> Result<PruneReport> {
    let abs = connect(&args.name).await?;
    prune_series(&abs, args.library_id.as_deref(), ctx.dry_run()).await
}

pub async fn prune_series(
    abs: &Abs,
    library_id: Option<&str>,
    dry_run: bool,
) -> Result<PruneReport> {
    let mut report = PruneReport {
        dry_run,
        empty: Vec::new(),
        removed: Vec::new(),
        skipped: Vec::new(),
        failed: Vec::new(),
        host_issues: Vec::new(),
        warnings: Vec::new(),
    };
    match abs.token_is_restricted().await {
        Ok(true) => report.warnings.push(
            "token is limited by tag or explicit-content permissions; audiobookshelf hides empty series from it".into(),
        ),
        Ok(false) => {}
        Err(e) => report.warnings.push(format!(
            "could not read token permissions, so empty series may be hidden: {e:#}"
        )),
    }
    for lib in book_libraries(abs, library_id).await? {
        if lib.hide_single_book_series {
            report.warnings.push(format!(
                "library {} hides single-book series, which also hides empty series",
                lib.id
            ));
        }
        prune_library(abs, &lib, &mut report).await?;
    }
    Ok(report)
}

fn skip(report: &mut PruneReport, id: &str, why: String) {
    report.skipped.push(Failure {
        id: id.to_string(),
        error: why,
    });
}

async fn prune_library(abs: &Abs, lib: &Library, report: &mut PruneReport) -> Result<()> {
    let all = abs.series(&lib.id).await?;
    let empty: Vec<Series> = all.iter().filter(|s| s.book_count == 0).cloned().collect();
    if empty.is_empty() {
        return Ok(());
    }
    report.empty.extend(empty.iter().cloned());
    let mut prunable = Vec::new();
    for s in empty {
        if s.name.trim().is_empty() {
            skip(report, &s.id, "series has no name to detach by".into());
            continue;
        }
        let key = s.name.to_lowercase();
        match all.iter().find(|o| o.id != s.id && o.name.to_lowercase() == key) {
            // ABS resolves a name to one of the variants, so neither can be targeted.
            Some(other) if other.book_count == 0 => skip(
                report,
                &s.id,
                format!("empty case-variant of empty series {}; audiobookshelf cannot tell them apart by name", other.id),
            ),
            Some(other) => skip(report, &s.id, format!("name collides with series {}", other.id)),
            None => prunable.push(s),
        }
    }
    if report.dry_run || prunable.is_empty() {
        return Ok(());
    }
    let Some(host_id) = find_host(abs, &lib.id).await? else {
        report.failed.extend(prunable.into_iter().map(|s| Failure {
            id: s.id,
            error: "no healthy item without series to host the detach".into(),
        }));
        return Ok(());
    };
    let host = abs.item(&host_id).await?;
    prunable.retain(|s| {
        let collides = host
            .series
            .iter()
            .any(|h| h.name.to_lowercase() == s.name.to_lowercase());
        if collides {
            skip(
                report,
                &s.id,
                format!("name collides with a series on host item {}", host.id),
            );
        }
        !collides
    });
    if prunable.is_empty() {
        return Ok(());
    }
    detach_series(abs, &host, &prunable, report).await;
    let remaining: std::collections::BTreeSet<String> = abs
        .series(&lib.id)
        .await?
        .into_iter()
        .map(|s| s.id)
        .collect();
    for s in prunable {
        if remaining.contains(&s.id) {
            report.failed.push(Failure {
                id: s.id,
                error: "still listed after prune".into(),
            });
        } else {
            report.removed.push(s.id);
        }
    }
    Ok(())
}

async fn find_host(abs: &Abs, library_id: &str) -> Result<Option<String>> {
    for page in 0..HOST_PAGES {
        let items = abs.items_page(library_id, HOST_PAGE, page).await?;
        let last = items.len() < HOST_PAGE;
        if let Some(host) = items
            .into_iter()
            .find(|i| i.series.is_empty() && !i.is_missing && !i.is_invalid)
        {
            return Ok(Some(host.id));
        }
        if last {
            break;
        }
    }
    Ok(None)
}

fn series_key(list: &[SeriesEntry]) -> std::collections::BTreeSet<(String, Option<String>)> {
    list.iter()
        .map(|s| (s.name.to_lowercase(), s.sequence.clone()))
        .collect()
}

fn series_names(list: &[SeriesEntry]) -> Vec<&str> {
    list.iter().map(|s| s.name.as_str()).collect()
}

async fn detach_series(abs: &Abs, host: &Item, prunable: &[Series], report: &mut PruneReport) {
    let mut issue = |error: String| {
        report.host_issues.push(Failure {
            id: host.id.clone(),
            error,
        })
    };
    let patch = |series| MetadataPatch {
        series: Some(series),
        ..Default::default()
    };
    let mut attached = host.series.clone();
    attached.extend(prunable.iter().map(|s| SeriesEntry {
        id: None,
        name: s.name.clone(),
        sequence: None,
    }));
    // A failed attach may still have landed (e.g. a timeout), so the host is always re-read.
    if let Err(e) = abs
        .update_metadata(&host.id, &patch(attached.clone()))
        .await
    {
        issue(format!("attaching empty series failed: {e:#}"));
    }
    let now = match abs.item(&host.id).await {
        Ok(now) => Some(series_key(&now.series)),
        Err(e) => {
            issue(format!("re-reading host before restore failed: {e:#}"));
            None
        }
    };
    if now.as_ref() == Some(&series_key(&host.series)) {
        return;
    }
    if let Some(now) = &now {
        if *now != series_key(&attached) {
            issue(format!("series changed during prune; left as {now:?}"));
            return;
        }
    }
    let restore = patch(host.series.clone());
    let restored = match abs.update_metadata(&host.id, &restore).await {
        Ok(_) => Ok(()),
        Err(_) => abs.update_metadata(&host.id, &restore).await.map(|_| ()),
    };
    if let Err(e) = restored {
        issue(format!(
            "host item {} left with series {:?}: {e:#}",
            host.id,
            series_names(&attached)
        ));
    }
}

#[orca_struct(args)]
pub struct MatchArgs {
    #[orca(description = "Registered audiobookshelf endpoint name.")]
    #[arg(long)]
    pub name: String,
    #[orca(description = "Library item id, to match one item.")]
    #[arg(long, conflicts_with = "library_id")]
    pub item_id: Option<String>,
    #[orca(description = "Library id, to match every item in it.")]
    #[arg(long)]
    pub library_id: Option<String>,
    #[orca(description = "Metadata provider. Omitted, the library's configured provider.")]
    #[arg(long)]
    pub provider: Option<String>,
    #[orca(description = "Overwrite existing details with the provider's (single item only).")]
    #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
    #[serde(default = "yes")]
    pub override_details: bool,
}

fn yes() -> bool {
    true
}

#[orca_struct]
#[derive(Debug, Clone, PartialEq)]
pub struct MatchReport {
    pub item_id: Option<String>,
    pub library_id: String,
    pub provider: String,
    pub updated: bool,
    pub started: bool,
}

#[orca_tool(
    id = "01a267f8-58ac-7db8-b8c0-151cf52b5428",
    description = "Match metadata against the provider (Audible by default) and apply it: one item (`POST /api/items/{id}/match`) or a whole library (`GET /api/libraries/{id}/matchall`, which runs in the background). Run `series.audit` first to see what would change.",
    domain = "audiobookshelf",
    verb = "item.match",
    role = "admin",
    execute_gated = true
)]
async fn audiobookshelf_item_match(args: MatchArgs, _ctx: &ToolCtx) -> Result<MatchReport> {
    let abs = connect(&args.name).await?;
    match (args.item_id, args.library_id) {
        (Some(item_id), None) => {
            let item = abs.item(&item_id).await?;
            let provider = match args.provider {
                Some(p) => p,
                None => abs.library(&item.library_id).await?.provider,
            };
            let updated = abs
                .match_item(&item, &provider, args.override_details)
                .await?;
            Ok(MatchReport {
                item_id: Some(item_id),
                library_id: item.library_id,
                provider,
                updated,
                started: false,
            })
        }
        (None, Some(library_id)) => {
            if args.provider.is_some() {
                bail!("a library match uses the library's provider; drop provider");
            }
            let lib = abs.library(&library_id).await?;
            abs.match_library(&library_id).await?;
            Ok(MatchReport {
                item_id: None,
                library_id,
                provider: lib.provider,
                updated: false,
                started: true,
            })
        }
        _ => bail!("pass exactly one of item_id or library_id"),
    }
}

#[orca_struct(args)]
pub struct AuditArgs {
    #[orca(description = "Registered audiobookshelf endpoint name.")]
    #[arg(long)]
    pub name: String,
    #[orca(description = "Library id. Omitted, every book library.")]
    #[arg(long)]
    pub library_id: Option<String>,
    #[orca(description = "Audit only these item ids. Comma-separated on the CLI.")]
    #[arg(long, value_delimiter = ',')]
    #[serde(default)]
    pub item_ids: Vec<String>,
    #[orca(
        description = "Stop after this many items (one provider lookup each). Default 50, max 500."
    )]
    #[arg(long)]
    pub limit: Option<usize>,
    #[orca(description = "Include items the provider returned nothing for.")]
    #[arg(long)]
    #[serde(default)]
    pub include_unmatched: bool,
}

const AUDIT_DEFAULT: usize = 50;
const AUDIT_MAX: usize = 500;

pub fn audit_limit(limit: Option<usize>) -> Result<usize> {
    match limit.unwrap_or(AUDIT_DEFAULT) {
        n if n > AUDIT_MAX => bail!("limit {n} exceeds the maximum of {AUDIT_MAX}"),
        n => Ok(n),
    }
}

#[orca_struct]
#[derive(Debug, Clone, PartialEq)]
pub struct AuditReport {
    pub checked: usize,
    pub findings: Vec<SeriesFinding>,
    pub failed: Vec<Failure>,
}

#[orca_tool(
    id = "01a267f8-58ac-7349-83d3-d8a7fea40e51",
    domain = "audiobookshelf",
    verb = "series.audit",
    role = "read",
    description = "Read-only series audit: look each item up with its library's metadata provider (`GET /api/search/books`, ASIN first) and report items whose series or sequence disagrees with the provider's. Writes nothing."
)]
async fn audiobookshelf_series_audit(args: AuditArgs, _ctx: &ToolCtx) -> Result<AuditReport> {
    let abs = connect(&args.name).await?;
    let mut report = AuditReport {
        checked: 0,
        findings: Vec::new(),
        failed: Vec::new(),
    };
    let limit = audit_limit(args.limit)?;
    'libs: for lib in book_libraries(&abs, args.library_id.as_deref()).await? {
        for item in abs.items(&lib.id).await? {
            if report.checked >= limit {
                break 'libs;
            }
            if !args.item_ids.is_empty() && !args.item_ids.contains(&item.id) {
                continue;
            }
            report.checked += 1;
            match abs.search_books(&item, &lib.provider).await {
                Ok(results) => {
                    if let Some(f) = audit::diff(&item, audit::best_match(&item, &results)) {
                        if args.include_unmatched || f.drift != audit::SeriesDrift::NoProviderMatch
                        {
                            report.findings.push(f);
                        }
                    }
                }
                Err(e) => report.failed.push(Failure {
                    id: item.id.clone(),
                    error: format!("{e:#}"),
                }),
            }
        }
    }
    Ok(report)
}

#[orca_struct(args)]
pub struct GapsArgs {
    #[orca(description = "Registered audiobookshelf endpoint name.")]
    #[arg(long)]
    pub name: String,
    #[orca(description = "Library id. Omitted, every book library.")]
    #[arg(long)]
    pub library_id: Option<String>,
    #[orca(description = "Only series with gaps, duplicates or unsequenced books.")]
    #[arg(long)]
    #[serde(default)]
    pub findings_only: bool,
    #[orca(
        description = "Skip this many series (after findings_only) before returning. Default 0."
    )]
    #[arg(long)]
    #[serde(default)]
    pub offset: usize,
    #[orca(description = "Return at most this many series. Default 200, max 1000.")]
    #[arg(long)]
    pub limit: Option<usize>,
}

const GAPS_DEFAULT: usize = 200;
const GAPS_MAX: usize = 1000;

pub fn gaps_limit(limit: Option<usize>) -> Result<usize> {
    match limit.unwrap_or(GAPS_DEFAULT) {
        n if n > GAPS_MAX => bail!("limit {n} exceeds the maximum of {GAPS_MAX}"),
        n => Ok(n),
    }
}

#[orca_struct]
#[derive(Debug, Clone, PartialEq)]
pub struct GapsReport {
    pub summary: GapsSummary,
    pub matched: usize,
    pub truncated: bool,
    pub series: Vec<SeriesGaps>,
}

pub async fn series_gaps(abs: &Abs, args: &GapsArgs) -> Result<GapsReport> {
    let limit = gaps_limit(args.limit)?;
    let libs = book_libraries(abs, args.library_id.as_deref()).await?;
    let mut all = Vec::new();
    for lib in &libs {
        let ids: BTreeMap<String, String> = abs
            .series(&lib.id)
            .await?
            .into_iter()
            .map(|s| (s.name, s.id))
            .collect();
        for ((library_id, name), (item_id, books)) in gaps::group(&abs.items(&lib.id).await?) {
            let id = item_id.or_else(|| ids.get(&name).filter(|id| !id.trim().is_empty()).cloned());
            all.push(gaps::analyze(id.as_deref(), &name, &library_id, books));
        }
    }
    let summary = gaps::summarize(libs.len(), &all);
    if args.findings_only {
        all.retain(SeriesGaps::has_findings);
    }
    let matched = all.len();
    let series: Vec<SeriesGaps> = all.into_iter().skip(args.offset).take(limit).collect();
    Ok(GapsReport {
        summary,
        matched,
        truncated: args.offset.saturating_add(series.len()) < matched,
        series,
    })
}

#[orca_tool(
    id = "01a267f8-58ac-7366-8225-e9f7cda3e67b",
    domain = "audiobookshelf",
    verb = "series.gaps",
    role = "read",
    description = "Read-only sequence audit per series: missing integer sequences between 1 (or the lowest, when past 5) and the highest, duplicate sequences, books with no sequence, and range sequences (`1-3`) as omnibus editions that cover their span. Decimal sequences are novellas, never gaps."
)]
async fn audiobookshelf_series_gaps(args: GapsArgs, _ctx: &ToolCtx) -> Result<GapsReport> {
    let abs = connect(&args.name).await?;
    series_gaps(&abs, &args).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item() -> Item {
        Item {
            id: "li_1".into(),
            library_id: "lib".into(),
            media_type: "book".into(),
            title: "Dune".into(),
            subtitle: None,
            authors: vec!["Frank Herbert".into()],
            narrators: Vec::new(),
            series: vec![SeriesEntry {
                id: None,
                name: "Dune".into(),
                sequence: Some("1".into()),
            }],
            asin: None,
            isbn: None,
            published_year: None,
            is_missing: false,
            is_invalid: false,
            duration: None,
            audio_file_count: None,
            size: None,
        }
    }

    fn args() -> UpdateArgs {
        UpdateArgs {
            name: "abs".into(),
            item_id: "li_1".into(),
            title: None,
            authors: None,
            narrators: None,
            series: None,
            clear_series: false,
            asin: None,
            clear_asin: false,
            clear_authors: false,
            clear_narrators: false,
        }
    }

    #[test]
    fn patch_sends_only_changed_fields() {
        let mut a = args();
        a.title = Some("Dune".into());
        a.authors = Some(vec!["Frank Herbert".into()]);
        a.series = Some(vec!["Dune #1".into()]);
        assert_eq!(build_patch(&a, &item()).unwrap(), MetadataPatch::default());
        a.series = Some(vec!["Dune #2".into()]);
        let p = build_patch(&a, &item()).unwrap();
        assert_eq!(p.series.unwrap()[0].sequence.as_deref(), Some("2"));
        assert_eq!(p.title, None);
    }

    #[test]
    fn asin_is_trimmed_uppercased_and_sent_only_when_it_differs() {
        let mut a = args();
        a.asin = Some(" b074nbtrgl ".into());
        assert_eq!(
            build_patch(&a, &item()).unwrap().asin,
            Some(Some("B074NBTRGL".into()))
        );
        let mut it = item();
        it.asin = Some("B074NBTRGL".into());
        assert_eq!(build_patch(&a, &it).unwrap(), MetadataPatch::default());
    }

    #[test]
    fn rejects_malformed_asin() {
        for bad in ["", "B07 4", "B07/4", "A", "B074NBTRGLX", "B074NBTRG\u{e9}"] {
            let mut a = args();
            a.asin = Some(bad.into());
            assert!(build_patch(&a, &item()).is_err(), "{bad}");
        }
    }

    #[test]
    fn accepts_an_isbn10_with_a_trailing_x() {
        let mut a = args();
        a.asin = Some("080442957x".into());
        assert_eq!(
            build_patch(&a, &item()).unwrap().asin,
            Some(Some("080442957X".into()))
        );
    }

    #[test]
    fn clear_asin_sends_null_only_when_one_is_set() {
        let mut a = args();
        a.clear_asin = true;
        assert_eq!(build_patch(&a, &item()).unwrap(), MetadataPatch::default());
        let mut it = item();
        it.asin = Some("B074NBTRGL".into());
        let patch = build_patch(&a, &it).unwrap();
        assert_eq!(patch.asin, Some(None));
        let v = plugin_toolkit::serde_json::to_value(patch).unwrap();
        assert_eq!(v, json!({"asin": null}));
    }

    #[test]
    fn asin_serializes_to_the_abs_media_shape() {
        let mut a = args();
        a.asin = Some("B074NBTRGL".into());
        let v = plugin_toolkit::serde_json::to_value(build_patch(&a, &item()).unwrap()).unwrap();
        assert_eq!(v, json!({"asin": "B074NBTRGL"}));
    }

    #[test]
    fn rejects_empty_author_names() {
        let mut a = args();
        a.authors = Some(vec!["A".into(), " ".into()]);
        assert!(build_patch(&a, &item()).is_err());
    }

    #[test]
    fn series_takes_multiple_entries_with_sequences() {
        let mut a = args();
        a.series = Some(vec![
            "Dune #1".into(),
            "Saga, Part One #2.5".into(),
            "Cosmere".into(),
        ]);
        let s = build_patch(&a, &item()).unwrap().series.unwrap();
        assert_eq!(s.len(), 3);
        assert_eq!(s[1].name, "Saga, Part One");
        assert_eq!(s[1].sequence.as_deref(), Some("2.5"));
        assert_eq!(s[2].sequence, None);
        a.series = Some(vec!["  ".into()]);
        assert!(build_patch(&a, &item()).is_err());
    }

    #[test]
    fn narrators_replace_the_list_only_when_changed() {
        let mut a = args();
        a.narrators = Some(vec![" Scott Brick ".into()]);
        let v = plugin_toolkit::serde_json::to_value(build_patch(&a, &item()).unwrap()).unwrap();
        assert_eq!(v, json!({"narrators": ["Scott Brick"]}));
        let mut it = item();
        it.narrators = vec!["Scott Brick".into()];
        assert_eq!(build_patch(&a, &it).unwrap(), MetadataPatch::default());
        a.narrators = Some(vec!["".into()]);
        assert!(build_patch(&a, &item()).is_err());
    }

    #[test]
    fn clear_authors_and_narrators_send_empty_lists() {
        let mut a = args();
        a.clear_authors = true;
        a.clear_narrators = true;
        let mut it = item();
        it.narrators = vec!["N".into()];
        let v = plugin_toolkit::serde_json::to_value(build_patch(&a, &it).unwrap()).unwrap();
        assert_eq!(v, json!({"authors": [], "narrators": []}));
    }

    #[test]
    fn clear_with_a_value_is_rejected() {
        let mut a = args();
        a.clear_narrators = true;
        a.narrators = Some(vec!["N".into()]);
        assert!(build_patch(&a, &item()).is_err());
        let mut a = args();
        a.clear_series = true;
        a.series = Some(vec!["S".into()]);
        assert!(build_patch(&a, &item()).is_err());
        let mut a = args();
        a.clear_asin = true;
        a.asin = Some("B074NBTRGL".into());
        assert!(build_patch(&a, &item()).is_err());
    }

    #[test]
    fn case_only_series_rename_is_not_sent() {
        let mut a = args();
        a.series = Some(vec!["DUNE #1".into()]);
        assert_eq!(build_patch(&a, &item()).unwrap().series, None);
    }

    #[test]
    fn duplicate_series_entries_are_rejected() {
        let mut a = args();
        a.series = Some(vec!["Dune #1".into(), "dune #2".into()]);
        assert!(build_patch(&a, &item()).is_err());
    }

    #[test]
    fn gaps_limit_defaults_and_caps() {
        assert_eq!(gaps_limit(None).unwrap(), 200);
        assert_eq!(gaps_limit(Some(1000)).unwrap(), 1000);
        assert!(gaps_limit(Some(1001)).is_err());
    }

    #[test]
    fn audit_limit_defaults_and_caps() {
        assert_eq!(audit_limit(None).unwrap(), 50);
        assert_eq!(audit_limit(Some(500)).unwrap(), 500);
        assert!(audit_limit(Some(501)).is_err());
    }

    #[test]
    fn clear_series_sends_an_empty_list() {
        let mut a = args();
        a.clear_series = true;
        assert_eq!(build_patch(&a, &item()).unwrap().series, Some(Vec::new()));
    }

    #[test]
    fn patch_serializes_to_the_abs_media_shape() {
        let mut a = args();
        a.authors = Some(vec!["A".into(), "B".into()]);
        a.series = Some(vec!["S".into()]);
        let v = plugin_toolkit::serde_json::to_value(build_patch(&a, &item()).unwrap()).unwrap();
        assert_eq!(
            v,
            json!({"authors": [{"name": "A"}, {"name": "B"}], "series": [{"name": "S", "sequence": null}]})
        );
    }

    #[test]
    fn tools_declare_roles_and_gating() {
        let role = |n: &str| {
            plugin_toolkit::tool_registry::registered_tools()
                .iter()
                .find(|t| t.name() == n)
                .map(|t| t.required_role())
        };
        for n in [
            "audiobookshelf.libraries.list",
            "audiobookshelf.items.list",
            "audiobookshelf.series.list",
            "audiobookshelf.series.audit",
            "audiobookshelf.series.gaps",
        ] {
            assert_eq!(role(n), Some("read"), "{n}");
        }
        for n in [
            "audiobookshelf.library.scan",
            "audiobookshelf.item.update",
            "audiobookshelf.item.match",
            "audiobookshelf.item.delete",
            "audiobookshelf.series.prune",
        ] {
            assert_eq!(role(n), Some("admin"), "{n}");
        }
        let gated = plugin_toolkit::tool_registry::registered_tools()
            .iter()
            .filter(|t| t.execute_gated())
            .map(|t| t.name())
            .collect::<Vec<_>>();
        assert!(gated.contains(&"audiobookshelf.library.scan"));
        assert!(gated.contains(&"audiobookshelf.item.match"));
        assert!(gated.contains(&"audiobookshelf.item.delete"));
        assert!(gated.contains(&"audiobookshelf.series.prune"));
        assert!(!gated.contains(&"audiobookshelf.item.update"));
    }
}
