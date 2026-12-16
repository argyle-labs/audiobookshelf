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
| `items.list` | read | Items with title, authors, narrators, series + sequence, ASIN, ISBN, `is_missing`, `is_invalid`, `duration` (seconds), `audio_file_count` and `size` (bytes). |
| `series.list` | read | Series per library with book counts. |
| `item.update` | admin, dryRun | Replace title, authors, narrators, series (one or more `Name #sequence` entries) or ASIN. |
| `item.delete` | admin, dryRun | `DELETE /api/items/{id}`; `hard` also deletes the files on disk. |
| `item.match` | admin, execute-gated | Match one item or a whole library against the provider. |
| `series.prune` | admin, dryRun | Remove series with zero books. ABS has no series delete, so each one is attached to a host item and detached again, which triggers ABS's own empty-series removal. |
| `series.audit` | read | Series/sequence drift against the provider. |
| `series.gaps` | read | Missing, duplicate and unsequenced books per series. |
