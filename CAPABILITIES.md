# audiobookshelf — ServiceBackend contract

Pure-Rust plugin (**no bash/compose/provision scripts**) driven by the single
generic `service.*` surface plus the library tools below. Runtimes: **docker,podman,lxc,vm**.

## Per-plugin code (the only work this repo owns)
- [x] `provider` / `runtimes` / `default_port` / `capabilities` / `data_paths` — declarative descriptor
- [ ] `workload_spec(runtime)` — *what* to run; `deploy_target` renders it to a container / LXC / VM
- [ ] `configure` — apply audiobookshelf config via its upstream API
- [ ] `status` — health + rich diagnostics returned in the typed `ServiceStatus.info`

> Declarative descriptor is implemented and the plugin **registers + loads live**
> in orca today (`service.list` shows it). `workload_spec`/`configure`/`status`
> are being filled in per plugin.

## Provided generically by orca (NO code here)
- `deploy` — `service.deploy` → `deploy_target.launch(WorkloadSpec)`
- `backup` / `restore` — pluggable `BackupMethod` (tar; **PBS** for Proxmox guests)
- single `service.*` tool surface, exposed over CLI / REST / MCP

## Media seam (`MediaBackend`, Audiobooks + Podcasts)
Library functionality is exposed through orca's generic media verbs, not bespoke tools.

| Verb | What it does |
|---|---|
| `url` | Base URL for device setup. |
| `units` / `list` / `library_state` | Items per library of the type, with series + sequence, ASIN/ISBN, path and missing/invalid state. |
| `series_audit` | Default gap audit over `units` (series + sequence). |
| `scan` | `All`/`Library` start library scans; `Item`/`Path` scan only the matching items. Honours `dry_run`. |
| `rescan` | Re-reads one item located by external id, then path, then title; a new/renamed path with no row starts a library scan. |
| `fix_match` | Re-matches one item against its library's provider; `target_ref` (`asin:…`, `isbn:…`, or bare) pins the lookup. |
| `library_remove` | Soft delete: removes the item, keeps files on disk. |
| `collection_get` | Series (with member identities); other kinds are empty. |
| `metadata_get` / `metadata_set` | Keys `title`, `authors`, `narrators`, `series` (`Name #seq`, `, `-joined), `asin`; an empty value clears. Honours `dry_run`. |
| `dedupe` | Groups items sharing ASIN, ISBN or series + sequence; keeps the healthy, single-file, unabridged, higher-bitrate copy and soft-deletes the rest. Honours `dry_run`. |

## Library tools (`audiobookshelf.*`, not covered by the seam)
| Verb | Role | What it does |
|---|---|---|
| `libraries.list` | read | Libraries with media type and metadata provider. |
| `series.prune` | admin, execute-gated, dryRun | Remove series with zero books. ABS has no series delete and drops a series when its last book leaves it, so one healthy item with no series (searched across up to 5 pages of 25) hosts the detach: one PATCH adds every empty series by name, a second restores the host's series. The host is re-read before each PATCH, including after a failed attach that may have landed; an edit landing between a read and its PATCH can still be overwritten. The host's series end unchanged, but its `updatedAt` bumps and its metadata file is rewritten. Empty series whose name collides case-insensitively with another series (including two empty case-variants of each other) or that have no name are skipped. `removed` lists only ids that are gone when the series are re-listed; `host_issues` reports a host left in a changed state. Empty series are hidden when the library's `hideSingleBookSeries` is on or the token is tag/explicit-restricted; both produce a warning, as does an unreadable `/api/me`. A `library_id` that is not a book library is rejected. |
| `series.audit` | read | Series/sequence drift against the provider. |
