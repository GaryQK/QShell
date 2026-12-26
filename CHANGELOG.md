# Changelog

## 0.1.1

- Security fixes for pasting, proxy commands and sudo passwords. Updating is recommended for everyone.
- Proxy commands need approval once on each device, including those saved before this version.
- Folders with many small files download and delete much faster, because files are handled side by side. A broken file channel is replaced once for all of them.
- Faster over distant connections: large folders are read many entries at a time, uploads keep more data under way, and Docker access is found with fewer round trips.
- Less work while idle: the metrics panel redraws only when readings change, and not at all while the window is minimized or in the tray. Monitoring and alerts continue.
- Operations, sync, settings and the text editor load on first use.

## 0.1.0

First release.

- Terminal with tabs, split panes, search, reconnecting and snippets
- Password, key, agent and keyboard-interactive logins, and jump hosts
- SOCKS5, SOCKS4a, HTTP and command proxies
- Local, remote and dynamic port forwarding
- File browser with an editor and a transfer queue
- Metrics, processes, systemd services and cron jobs
- Docker containers, Compose projects, images, volumes and networks
- Encrypted vault with an optional master password
- End-to-end encrypted sync through WebDAV or a folder
- Themes, theme import, and English and Simplified Chinese
- Signed updates on desktop, with optional automatic checks and downloads

### In detail

- Docker: add a log center for up to four containers on one host, accessible from Containers and Compose. Merge complete lines with source labels, isolate failures, filter locally and export the paused selection. Cancel pending inspections and streams on close or lock. Keep container configuration out of log viewer responses.

- SFTP editor: compare content and peer-bound revisions instead of relying on timestamps. Review remote conflicts without a blind overwrite, and preserve the original when a server refuses replacement. Add an explicit Find / replace button.
- SFTP editor: optionally encrypt pre-write originals locally on saved hosts. Restore to a draft or clear the current file's history after confirmation. Retain up to ten versions per file and 50 SFTP versions per device, independent of existing Compose history.
- SSH terminal: pause pending automatic retries while the device reports offline. Resume the countdown on connectivity return without replaying input. Keep manual reconnect available for local networks.

- Synology: add opt-in storage refresh on the visible diagnostics page and show direct LVM-to-MD mappings when available. Keep filesystem usage, array membership and SMART health independent.
- Alerts: include saved-host NAS snapshots, per-drive temperature trends and counter increases. Distinguish missing readings and threshold changes from confirmed recoveries. No automatic SMART scans or elevation.

- Docker: list retained QShell containers and review a linked predecessor before restoring it. Verify both instances and the saved endpoint again before switching. Preserve the displaced instance and try to restore both names on failed startup.
- Docker: show container health, filter problems and group new issues and recoveries into in-app alerts that can be muted. Add a visibility-aware summary refresh for missing events.

- Docker: review standalone restart policy updates in place, or recreate eligible QShell containers with loopback TCP ports, read-only binds, environment edits and bridge/none networking. Check the host, original and candidate before switching, and retain the old instance.
- Compose: add encrypted, device-local pre-write history for saved hosts, with comparison, draft-only restore and confirmed clearing. Keep at most ten versions per document and 200 overall. No automatic deployment.

- Docker: add reviewed, cancellable batch registry checks with tag deduplication, per-replica results, local tag drift indicators and selective retry.
- Docker: add read-only storage review for unused images, stopped containers, unused volumes and build cache. Exclude uncertain references and distinguish unavailable sizes from zero.

- Docker: separate local image drift, manual read-only registry digest checks, explicit pulls and confirmed replacement. Handle missing evidence, multi-platform differences and interrupted pull streams.
- Compose: add project status filters, service search, replica logs and image checks, confirmed pull-and-deploy and forced recreation. Verify saved destinations and configuration paths, and stop on failed pulls.

- Terminal: configurable bounded reconnects, cancellable countdown and login, stable-connection reset, saved endpoint checks, stale-event isolation and user-reviewed OSC 7 directory restoration. Release channels even when display acknowledgements stop.
- Files: retry a missing remembered SFTP directory without silently switching destinations, with an explicit home action.
- Synology: show independent source checks and a redacted clipboard summary. Accept external USB/SATA volume paths, alternate LVM invocation and marked failed service rows.

- Operations: add reviewed batch commands for up to eight saved hosts, with bounded per-host output, timeouts, cancellation and a result summary.
- Synology: add manual read-only LVM group capacity, SMB share paths and package unit state. Keep unknown readings distinct from healthy or inactive states.
- Files: configure local queue concurrency, per-job rate and bounded automatic SFTP resumes. Check partial data in both directions, show attempts and cancel waiting jobs promptly.

- Operations: monitor up to eight explicitly selected saved hosts, sharing live streams with terminal and single-host metrics. Show stale streams and permit manual retry. Clear the watchlist on vault lock.
- Alerts: add per-device CPU, memory, mount usage and CPU temperature limits, consecutive-reading checks, acknowledgements, in-app notices and a bounded session event list.
- Docker: add local severity filtering, case-sensitive literal search, match counters and navigation, jump to latest and bounded streaming redraws. Discard pending exports and close log streams on context changes.

- Desktop Files: add dual-pane SFTP copies with native local folder selection, bidirectional drag handles, batch queueing and skip/keep-both conflicts. Folder copies stay in SFTP coordinates on NAS systems.
- Operations: add opt-in, device-local performance history for saved hosts. View 1-hour, 24-hour and 7-day trends offline, pause sampling or clear the host’s readings. Only the existing live metrics stream supplies samples.

- Docker: add live CPU, memory, network and block I/O trends on running container cards, reusing the existing stats poll. Missing or reset counters are not graphed as traffic.
- Synology: add on-demand SMART snapshots, drive temperatures, power-on hours, device warnings and adjustable temperature alerts. Administrator access is a separate user action.

- Desktop: resume single-file SFTP uploads on saved hosts after a restart. The pending transfers list now covers both directions. Upload recovery verifies the full local source and reads back the remote prefix; forgetting an upload leaves the remote partial file untouched.
- Compose: edit project YAML over SSH rather than the SFTP root. Review changes, validate merged overrides and detect host or content conflicts before saving as the login user. Deployment remains separate.

- Desktop: opt in to recover a regular SFTP download after stopping or restarting QShell. Recovery requires a saved host and confirmation; existing files are never replaced by this mode.
- Synology diagnostics: show per-volume usage, free space, missing RAID members and rebuild or sync progress when available.

- Speed: share Docker connections between requests, and render only the visible part of long lists.
