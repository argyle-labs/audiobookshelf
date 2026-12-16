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

## Library tools (`audiobookshelf.*`, over CLI / REST / MCP)
| Verb | Role | What it does |
|---|---|---|
| `libraries.list` | read | Libraries with media type and metadata provider. |
| `library.scan` | admin, execute-gated | Start a library scan. |
| `items.list` | read | Items with title, authors, narrators, series + sequence, ASIN, ISBN, `is_missing`, `is_invalid`, `duration` (seconds), `audio_file_count` and `size` (bytes, whole item folder). |
| `series.list` | read | Series per library with book counts. |
| `item.update` | admin, dryRun | Replace title, authors, narrators, series or ASIN; `clear_authors` / `clear_narrators` / `clear_series` / `clear_asin` empty them (passing a clear flag with a value is rejected). Series is a list of `Name` or `Name #sequence` entries; the split is on the last ` #` only when what follows is a sequence (letters, digits, `.`, `-`), so `Club #9 Stories` is one name. Duplicate names (case-insensitive) are rejected. ABS matches series by lowercased name, so a case-only rename is a no-op and is not sent. |
| `item.delete` | admin, execute-gated, dryRun | `DELETE /api/items/{id}`; `hard` also deletes the files on disk. ABS returns success even when removing the files fails (it only logs it). ABS's own item-missing reply (404 `Not Found`) is a no-op (`already_gone`); any other 404 is an error. |
| `item.match` | admin, execute-gated | Match one item or a whole library against the provider. |
| `series.prune` | admin, execute-gated, dryRun | Remove series with zero books. ABS has no series delete and drops a series when its last book leaves it, so one healthy item with no series (searched across up to 5 pages of 25) hosts the detach: one PATCH adds every empty series by name, a second restores the host's series. The host is re-read before each PATCH, including after a failed attach that may have landed; an edit landing between a read and its PATCH can still be overwritten. The host's series end unchanged, but its `updatedAt` bumps and its metadata file is rewritten. Empty series whose name collides case-insensitively with another series (including two empty case-variants of each other) or that have no name are skipped. `removed` lists only ids that are gone when the series are re-listed; `host_issues` reports a host left in a changed state. Empty series are hidden when the library's `hideSingleBookSeries` is on or the token is tag/explicit-restricted; both produce a warning, as does an unreadable `/api/me`. A `library_id` that is not a book library is rejected. |
| `series.audit` | read | Series/sequence drift against the provider. |
| `series.gaps` | read | Missing, duplicate and unsequenced books per series. |
