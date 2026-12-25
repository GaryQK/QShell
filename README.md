<div align="center">
  <img src="src/assets/logo.svg" width="96" alt="" />
  <h1>QShell</h1>
  <p>A beautiful, secure SSH client for desktop and mobile.</p>
  <p>
    <a href="README.zh-CN.md">简体中文</a> ·
    <a href="https://github.com/GaryQK/QShell/releases">Download</a> ·
    <a href="CONTRIBUTING.md">Contribute</a>
  </p>
  <p>
    <a href="https://github.com/GaryQK/QShell/actions/workflows/ci.yml"><img src="https://github.com/GaryQK/QShell/actions/workflows/ci.yml/badge.svg" alt="CI status" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-5eead4" alt="MIT license" /></a>
  </p>
</div>

![A terminal with live server metrics](docs/images/en/terminal.png)

QShell puts SSH terminals, remote files, live metrics and Docker management in one window. You don't need a QShell agent on your server. File management, monitoring and administration depend on the services, commands and permissions available to your account.

[Quick start](#quick-start) · [Keyboard shortcuts](#keyboard-shortcuts) · [Synology and troubleshooting](#synology-and-troubleshooting) · [Updates](#updates) · [Build from source](#build-from-source)

## Quick start

1. Download an installer from [Releases](https://github.com/GaryQK/QShell/releases) or [build from source](#build-from-source). On desktop, QShell uses the system keychain when available. If prompted, set a master password of at least eight characters. Keep it safe: you cannot recover saved credentials without it.
2. In **Hosts → Quick connect**, enter `user@nas.local:22` or `user@[2001:db8::1]:2222` for IPv6. Leave the password blank to enter it when prompted. To keep a configuration, choose **Add host**, select an authentication method and any proxy or jump host, then choose **Save and connect**.
3. On first connection, verify the host key fingerprint against the server console or with your administrator. If a known host's fingerprint changes, confirm why before replacing it.
4. Use the folder button in the terminal toolbar to toggle the SFTP pane below the terminal. Drag the divider to resize it or double-click to reset its height. The pane follows the focused session. Container shells do not show the host's files.
5. On wide screens, open the metrics sidebar, or go to **Operations → Metrics**. Select a top process to locate it in the process list. Press `F1` for shortcuts.

## Features

**Terminal**
- Tabs, split panes, and typing into all panes at once
- Cancellable reconnect countdown and optional working directory restoration
- Jump hosts, SSH agent, encrypted keys and two-step logins
- Local, remote and SOCKS5 port forwarding
- Command palette and snippets

**Proxies**
- SOCKS5, SOCKS4a, HTTP CONNECT and `ProxyCommand`
- One default proxy, with overrides for each host
- Never falls back to a direct connection when a proxy fails

**Files**
- Browse a directory tree, remember paths, filter, select ranges, rename, delete and change permissions
- Edit UTF-8 files up to 2 MiB with content and target checks, conflict comparison and optional encrypted local backups
- Drag and drop to upload, with a transfer queue
- Folders travel as one compressed stream, which is fast for many small files

**Operations**
- Live per-core CPU, load, memory, swap, network traffic, TCP connections, disk usage and the top five processes
- Processes, systemd services with logs, and cron jobs
- Docker containers, Compose projects, images, volumes and networks

**Sync**
- End-to-end encrypted through WebDAV or a folder that a cloud storage app syncs
- Merges changes from several devices, including deletions
- Pairs a new device with a QR code

**Appearance**
- Seven themes, and imports from Windows Terminal, VS Code and iTerm2
- English and Simplified Chinese

| Hosts | Files |
| --- | --- |
| ![Host library](docs/images/en/hosts.png) | ![File browser](docs/images/en/files.png) |
| **Docker** | **Themes** |
| ![Docker containers](docs/images/en/docker.png) | ![Theme settings](docs/images/en/themes.png) |

## Everyday tasks

| Where | What to expect |
| --- | --- |
| Host card or Operations → Diagnostics / NAS | Check SSH, SFTP root access and installed tools without elevation. On Synology, view model, DSM version, available space, volume usage (warnings at 85% and 95%), missing RAID members and rebuild progress. Member status from `/proc/mdstat` is not a SMART assessment. |
| Operations → Diagnostics / NAS → Synology inventory | Request a read-only snapshot of LVM groups, SMB shares and package services. |
| Operations → Batch commands | Review the command and selected saved hosts before running. View results by host. |
| Operations → Diagnostics / NAS → Drive health | On a detected Synology DSM host, choose **Read drives** for a SMART snapshot, temperature and power-on hours. Missing data is not reported as zero or healthy. |
| Terminal tabs | Drag to reorder, double-click to rename, right-click to duplicate, close other tabs or save a quick connection without credentials. Drag sidebar dividers to resize or double-click to reset. |
| Hosts or terminal → Workspace | Restore groups of saved hosts in new tabs with splits and SFTP paths, never previous commands. Workspaces, bookmarks and layout use local WebView storage. Avoid secrets in titles and paths. |
| Command buffer | Type a prefix and press `Tab` or click a suggestion. The history button shows buffer submissions in this session only; locking clears them. Raw terminal input is not captured. |
| Terminal file pane → Link | Enable following if the shell emits OSC 7. Map roots explicitly if needed, e.g. SSH `/volume1` to SFTP `/`. In reverse, review the staged `cd` command and press Enter. An unmodified directory command is sent only to its own pane, even in broadcast mode. |
| Files → Right-click | Copy or cut and paste within one host without overwriting existing names. Create TAR.GZ archives or extract into a new folder via SFTP through the client. No links; up to 4096 entries and 64 MiB including headers before and after compression. |
| Files → Transfers | Pause, continue or retry. Use **Transfer settings** in the toolbar to configure concurrency, rate and automatic resume attempts. Manual retries of ordinary transfers start over. |
| Files toolbar → Upload with recovery | Desktop, saved hosts only. Select one local file and resume later under **Files → Pending transfers**. |
| Files → Right-click a regular file → Download with recovery | Desktop, saved hosts only. Confirm under **Files → Pending transfers** to resume after a stop or restart. No automatic reconnect or overwrite. |
| File editor → Compare | Compare up to ten snapshots within the current editor. Restore into the editor, then save separately. Closing the file clears snapshots. |
| Metrics | CPU temperature, disk throughput and per-interface rates appear when available. |
| Desktop title bar → Hide to tray | Reopen from the tray. Closing checks for active tasks and unsaved edits. Force quitting interrupts them. |

### Settings → Terminal → Reconnect after SSH connection loss

- Choose **1, 3, 5 or 8 attempts** (default 5) or disable automatic reconnect. Delays are 1, 2, 5, 10, 15, 30, 30 and 30 seconds. The pane shows the remaining time and attempt number. **Reconnect** skips the wait; **Cancel** stops the countdown or pending login. The retry budget resets after 30 seconds of stable connectivity.
- When the device reports it is offline, automatic retries pause without spending additional attempts. The countdown resumes from the remaining time on reconnection. A LAN-only NAS may still be reachable: **Reconnect** remains available manually. Coming online does not restart a cancelled or vault-stopped retry.
- A normal shell exit, initial login failure, rejected credentials or rejected host key does not trigger automatic retries. Re-enter Docker shells manually. Closing a pane or locking the vault cancels pending reconnects. After unlock, reconnect manually. Open a new tab from the library if the saved host name, address, port, account, proxy selection or jump host reference changes.
- Reconnecting opens a **new shell** in the same pane. Local scrollback, splits and the file pane path remain. It does not restore remote processes, environment variables or incomplete interactions, or replay commands. If the previous shell supplied an OSC 7 directory, choose **Return to previous directory** and review the quoted `cd` command before sending it. It only goes to this pane, even during broadcast.
- The file pane requests its last SFTP path. If that directory is gone or no longer accessible, retry the same path or choose **Open SFTP home**. The shell path is not assumed to be valid in SFTP. Transfer retries are controlled separately below.

### Files → SFTP text editor

Open UTF-8 text up to 2 MiB from Files or the terminal file pane. The editor provides line numbers, syntax highlighting by filename and **Find / replace**. Use `Ctrl+H` to open search and `Ctrl+S` to save. This workflow is separate from SSH read-only browsing and Compose editing.

- **Back up locally before saving (encrypted)** is off by default and applies only while the file is open on a saved host. Before replacing changed text, QShell encrypts the remote original with the vault. It retains up to 10 versions per file and 50 SFTP versions per device, independent of Compose history. A failed backup blocks saving. A backup may remain if the remote write fails. No long-term remote backup or sync copy is created.
- **Local file history** shows a diff. **Restore to editor** changes only the draft and can be undone. Save separately to publish. Confirming **Clear history** removes local backups for this file, not the remote file. Reading and clearing require an unlocked vault, the same SSH peer and a matching current revision. Deleting the host or changing its address, port or username clears its backups. Quick connections only keep snapshots in the open editor.
- **Compare with server** appears on a conflict, even when the remote size and timestamp did not change. Red shows server lines; green shows draft lines. **Load server version** replaces the draft. **Keep draft on new baseline** adopts the displayed server revision without merging: manually incorporate remote edits you want to keep. Neither choice writes to the server. Saving again rechecks the revision. If the SSH peer or symlink destination changes, save the draft separately and reopen the file.
- Saves stage a sibling file and never unlink the original to work around a missing overwrite-rename capability. Saving can fail if the server refuses replacement or cannot report or preserve permissions. Special mode bits are unsupported. ACLs, extended attributes and hard-link relationships may not survive replacement. These checks do not lock the file against other writers. Verify the remote contents after an interrupted or uncertain save before retrying.

### Files → Transfer settings

- Click the sliders next to the host picker. Save when the queue is idle; paused jobs still occupy slots. Limits are local to this device, not synced. Defaults: 3 concurrent jobs (range 1–8), no rate limit, 1 automatic resume attempt per file.
- Enter 0 for unlimited or 64–1048576 KiB/s per job. Ordinary, dual-pane and persistent transfers share this queue. Pacing is by payload chunk, so short bursts are possible. Archive uploads count compressed bytes. This is not a network-wide bandwidth limit.
- Set 0–3 automatic resume attempts (0 disables them). Only interrupted or timed-out SFTP file data with previous progress is eligible. A surviving SSH login and checks of the file and partial contents are required. The queue reports attempts. No automatic login, directory or archive replay, final rename retry, conflict bypass or automatic restart of persistent jobs.

### Operations → Batch commands

1. Select 1–8 saved hosts and enter a non-interactive command (up to 8192 bytes). Click **Review hosts and command**. Verify accounts, addresses, ports and command before **Confirm and run**. No quick connections, automatic elevation or retries.
2. Up to three hosts run concurrently. Connection setup has a 60-second timeout and execution a separate 30-second timeout per host. Each result shows the exit code and up to the first 64 KiB each of stdout and stderr. Only exit code zero counts as success.
3. **Cancel batch** stops scheduling and requests closure of the batch SSH channels. Leaving the page or locking the vault also cancels and clears the results. Remote processes can survive cancellation or timeout, and changes are not rolled back. Check the remote state before running again.

### Synology inventory (read-only)

After DSM detection choose **Read inventory**. Administrator access is a separate action, never automatic. This is a one-off snapshot with a 20-second query timeout.

**Source checks** report LVM groups, LVM → RAID mappings, SMB configuration, package directory and unit queries independently. A successful read does not imply usable records or healthy hardware. **Copy diagnostic summary** copies only the requested access mode, fixed status codes and record counts. It excludes host details, accounts, paths, package identifiers and raw output. Review the clipboard before sharing.

- **LVM groups:** total and unallocated space from `vgs` (or `lvm vgs` when the standalone command is missing), up to 64 groups. Unallocated capacity is not free filesystem space. Neither LVM groups nor RAID arrays identify DSM storage pools or establish pool health.
- **LVM → RAID:** only successful `vgs` and `pvs` queries can link a group to a direct `/dev/mdN` device. The latest available RAID reading supplies member state. Indirect paths are not inferred. After changing the layout, refresh both inventory and storage.
- **Shares:** only names and explicit `/volumeN/`, `/volumeUSBN/` and `/volumeSATAN/` paths (N is numeric) in readable Samba configuration. No file contents or access lists are displayed.
- **Package services:** package identifiers from `/var/packages` and states of loaded `pkgctl-*.service` units. An active unit does not establish application health. Shares and packages are capped at 256 each. Unavailable data is not treated as a stopped service or a healthy system.

### Dual-pane SFTP (desktop)

1. In **Files**, select a host with working SFTP. Click **Dual pane** and choose a trusted local folder in the system picker. Local files appear on the left and remote files on the right, stacked on narrow screens. This mode is not available inside the terminal or in read-only SSH browsing.
2. Open the source and destination folders, select files or directories, then click the middle arrow or drag a row handle across. Dragging a checked row copies the visible selection. Press `Esc` to cancel a drag. Copies go to the **current folder** on the other side. Exit dual pane for external drops from the OS file manager.
3. Pause, resume or cancel in the queue. Skip conflicts or keep both names; no overwrites or directory merges. Folder transfers use SFTP directly even when shell and SFTP roots differ. Downloads require hard links (e.g. NTFS). Completed items may remain after a failure or cancellation. Dual-pane jobs do not resume across restarts.
4. Local browsing stays under the selected folder and skips symlinks and Windows reparse points. Choosing a new root, closing dual pane, changing hosts, leaving Files or locking the vault revokes the previous grant. Accepted jobs can still finish. After revocation, choose a folder and start a new transfer rather than retrying the old one.

### Synology storage and snapshot alerts

Open **Operations → Diagnostics / NAS** for a saved DSM host. After the initial check, choose **Refresh storage** or opt into **Refresh storage every minute**. The timer runs only while the page is visible and stops on leaving. It reads DSM metadata, filesystem usage and RAID status without repeating SFTP, Docker, privileged inventory or SMART probes. Check the previous snapshot time if refresh fails.

| Signal | Trigger | How to verify |
| --- | --- | --- |
| Filesystem | `/volumeN` usage at 95% or higher; 85% only changes the color | Refresh storage and check that usage is below 95% |
| Linux MD | Degraded or inactive array | Refresh and check for all members. Rebuild, check and sync progress alone cannot establish health |
| SMART | Warning or failure | Manually read drives again and verify a pass and previously abnormal counters |
| Drive temperature | At or above the selected limit | Read drives again. Changing the limit is logged separately, not as a recovery |

These alerts appear in **Operations → Dashboard → Alerts** without a live subscription or the three-sample delay. Repeated alerts are deduplicated. Escalation reopens an acknowledged alert. Denied, sleeping, timed out, missing or inconclusive readings leave previous alerts unverified, not recovered. Use the diagnostics link on an alert to recheck the affected host.

Quick connections only show results on the page. Saved hosts keep snapshot alerts, trends and drive limits in memory until the target changes, the host is deleted, the vault locks or the app exits. They are not synced or written to metrics history. Stopping dashboard streams does not dismiss snapshot alerts.

### Operations → Dashboard and alerts

1. Pick a saved host under **Operations → Dashboard** and click **Monitor host**. Add up to eight hosts individually. Simply opening the dashboard or choosing a name does not connect. Usual SSH authentication and host-key checks apply. The dashboard, terminal metrics sidebar and single-host metrics page share a stream for the same target.
2. Cards show CPU and memory trends from up to 60 recent readings, the fullest mount, CPU temperature when available, network rates and the last sample time. Use the card actions for live details or history. After sampling starts, a gap of 20 seconds marks the stream as interrupted, not necessarily the host as down. Check connectivity before retrying manually.
3. **Alert thresholds** apply to all dashboard hosts on this device. Defaults: CPU, memory and each mount at 90%; CPU temperature at 85 °C. These are adjustable notifications, not hardware safety ratings. Zero disables a rule. After the baseline, three consecutive readings at or above the threshold raise an alert; three below clear it. A missing value interrupts the streak and cannot signal recovery. Changing a limit resets that rule's active alerts.
4. In-app notices flag new alerts and interrupted streams. Use the desktop status bar to return to **Alerts**. Acknowledging marks the alert as read without suppressing recovery. **Session events** merges up to 100 live resource transitions and 100 NAS events by time. Clearing events leaves active alerts intact.
5. Dashboard monitoring continues across page changes. Removing a host from the dashboard, editing its endpoint or deleting it clears its dashboard events. Other live panels can still use a shared stream after removal from the dashboard. Locking the vault or quitting clears the watchlist and events. The list is not restored on unlock or startup. Only thresholds are saved locally, never synced. History recording remains a separate opt-in.

### Operations → History

- Choose a saved host, select **Enable history**, then **View live metrics** or use that host's terminal metrics panel or dashboard card. Recording defaults to off; save quick connections first. The first reading establishes a baseline. QShell stores roughly one sample every 30 seconds only while live monitoring runs and the vault is unlocked. No additional background login or backfill.
- Return to **History** to view local CPU, memory, network receive/send, disk read/write and available CPU temperature data offline. The 1-hour, 24-hour and 7-day views show 1-minute, 15-minute and hourly averages respectively. The highest average is not an instantaneous peak. Missing periods stay blank. Hover over a dot for the time and value.
- The local SQLite database holds the opt-in, host ID, timestamps and numeric readings in plaintext. No process names, commands or paths are recorded here. Neither the preference nor samples sync. Startup, history queries and writes prune samples older than seven days. **Pause history** preserves existing data. Confirm the trash action to remove all history for this host without changing the opt-in. Deleting the host or changing its address, port or username clears history and disables recording.

### Synology drive health

- **Read drives** runs as the SSH login user. If permission is denied, check the target and choose **Read as administrator** separately to use the existing sudo flow. Neither action starts a self-test or changes drive settings. Reading some devices may wake them.
- The snapshot lists up to 64 devices using `/sys/block` and reads health and attributes with `smartctl` if available. Device names are not necessarily DSM slot numbers. Reported fields depend on the controller, drive and DSM version. For missing tools, standby, permission errors or timeouts, check DSM Storage Manager.
- **Check drive** flags SMART warnings or nonzero counters such as reallocated, pending or offline uncorrectable sectors, NVMe critical warnings and media errors. **SMART passed** reflects the last device report only. It does not guarantee future reliability or indicate RAID health.
- Temperature alerts default to 55 °C, adjustable per host from 40 to 80 °C. This is not a manufacturer limit. The chart shows up to 60 valid manual temperature readings per drive in order, not at regular intervals. Missing readings are not zeroes. Arrows show counter increases since the last valid snapshot.
- No serial numbers are collected. Trends use device name, model and capacity. A detected model or capacity change or decreasing power-on hours restarts the series. A like-for-like replacement can go undetected. Verify disk health in DSM Storage Manager and with manufacturer diagnostics.

### Recovering uploads after restart

1. On desktop, open the destination on a saved host in **Files** or the terminal SFTP panel. Choose **Upload with recovery…** (up arrow) and select one regular local file. Drag-and-drop and ordinary uploads do not enable recovery. QShell locks and hashes the entire source before starting. Do not move or edit it. The final name must be free.
2. Choose **Stop and keep progress**. To resume, unlock the vault and confirm the host and paths in **Files → Pending transfers**. Checkpoints are saved about every 8 MiB. QShell checks the endpoint, account, SSH host key, local file identity and full SHA-256. It also **downloads the existing remote prefix for byte-by-byte comparison**. The verification byte count includes the local scan and remote readback, not new upload traffic.
3. The upload requests mode `0600` for `.<UUID>.qshell-part` in the destination folder, then renames it on completion. Use a private directory; a server or NAS ACL that cannot report restrictive permissions can prevent recovery. **Forget record** removes only local metadata. Note the path shown before confirming, then inspect and clean up the remote file manually. If the connection was lost at completion, check whether the final file already exists.

### Recovering downloads after restart

1. On a saved host, right-click one regular file in the SFTP browser and select **Download with recovery**. Pick a local folder that supports hard links (e.g. NTFS) and has no conflicting file. Standard uploads and downloads, folders, links and quick connections do not persist progress.
2. **Pause** keeps the task active. **Stop and keep progress** releases its transfer slot. After a restart, unlock the vault, open **Files → Pending transfers** and confirm the task. The list shows the last durable checkpoint, not necessarily the full length of the partial file. QShell checks the endpoint, account, SSH host key fingerprint, local file identity, SHA-256 of committed bytes, remote size and modification time, and bytes around the checkpoint. This is not a full rehash of the remote file. Keep the source unchanged.
3. Checkpoints are saved roughly every 8 MiB. The local database stores vault-encrypted paths and host identity, progress and a verification digest. These records are never synced. Downloaded data stays **unencrypted** in a `.<UUID>.qshell-part` file in the destination folder. Do not edit or move it. **Forget record** keeps this file unless you explicitly select removal. Successful downloads clean up the partial file and record.

### Docker operations

- **Containers → Resource trends**: click the CPU/memory badge on a running container for six trends and peak values: CPU, memory, network receive/send and disk read/write. CPU 100% means one full core. Inactive file cache is excluded from memory usage where available.
- The dialog reuses list polling, normally about every 5 seconds, and keeps at most 60 samples per container in memory. Rates need two consecutive valid readings. Missing or reset counters display `—`, not zero. Switching hosts, leaving the container list or locking the vault clears the trends.

- **Create container / Copy container template** uses an existing image on the server. Copies prefill only the image and TCP ports, bound to `127.0.0.1`. Choose unused ports. No credentials, permissions or volumes are copied.
- **Containers → Edit container settings**: use the settings icon on a container card, then **Preview changes** and check the destination before confirming. A restart-policy-only change is applied in place without restarting. A zero retry limit for `on-failure` means unlimited. Edit Compose and Swarm services through their project or service instead. Paused, auto-removed or restarting containers are not editable.
- **Settings requiring recreation** are limited to running, simple QShell containers. Privileged instances, volumes, complex networks, resource limits and custom devices are not supported. Enter one TCP mapping (`8080:80`, server loopback only) or read-only bind (`/volume1/docker/web:/app/data`) per line. Choose `bridge` or `none`; remove mappings for `none`. Use `KEY=value` to set variables or `-KEY` to remove non-image defaults. The review shows names only. Do not enter secrets. Read-only mounts still disclose data: verify the real NAS path and permissions.
- **Confirm recreation** requires Docker management access. Back up first: switching interrupts service and does not copy the writable layer. QShell checks the existing local image without pulling, verifies the candidate and rechecks the original before switching. After a successful startup check, the stopped original remains as `name-backup-…` with restart disabled. Recovery is best effort. After an interruption check both instances, their names, running states and restart policies before retrying.
- **Containers → Container backups** lists retained QShell instances. New configuration and image replacements record the predecessor ID, backup suffix and original restart policy on the successor. Only the linked direct predecessor can be restored, and only when stopped with automatic restart disabled and a supported configuration. Legacy, unlinked and running backups are read-only in this dialog.
- **Review rollback → Roll back and start**: verify the host, both container and image IDs, restart policy, network, ports and binds. Confirmation rechecks both instances. Switching interrupts service, retains the current instance, restores the previous name, starts the retained container and restores its policy after startup checks. It does not pull, delete instances or revert external directories. Back up data independently and verify both instances after errors or lost connections. Retaining the displaced instance does not establish a reverse rollback link.
- **Containers → Container health**: select **Issues only** to filter unhealthy, restarting, dead and nonzero-exit containers. Combine with search and logs. A running container without a reported probe is not counted as healthy. Status comes from Docker summaries and events, supplemented by a list read roughly every 30 seconds while the Docker page is visible. Failed reads do not imply recovery.
- Initial issues appear without notifications. Subsequent new issues and recoveries produce grouped in-app notices. Continuous faults do not repeat. Use the bell to mute. Switching host, leaving Docker or locking the vault resets alert state. No background monitoring service or automatic restarts.
- **Containers / Images → Check multiple images** lists tags from existing containers, including stopped ones. Search by container, repository or tag. Nothing is selected by default. When a summary shows only an image ID, QShell reads the original reference from the host. Pinned digests, unreadable and unsupported references are skipped. Opening this dialog does not contact registries.
- Select up to 50 tags, choose **Review registries**, verify the addresses, then **Check registry (read-only)**. Each normalized tag is queried once, at most two at a time. Replicas are compared separately against their own image digests. Filter to differences or unresolved results, and review failed or incomplete checks separately. Closing the dialog, switching hosts, leaving Docker or locking the vault cancels outstanding reads. Inventory changes require a fresh review. Requests already sent cannot be recalled.
- **Docker → Storage review** reads a snapshot on demand and never deletes resources. Candidates include unreferenced images (excluding shared layers), writable layers of stopped containers, volumes with zero references and unused non-shared build cache. Search or refresh the size-sorted list. `—` means unavailable; `+ ?` means a partial estimate. Unknown reference counts or status do not qualify. Candidate sizes are not guaranteed savings. Check backup containers and volumes from offline projects before taking any action.
- **Containers / Compose services → Check image update** reads the original image reference and compares the container image ID against the local tag on the selected server. A mismatch means local drift, not necessarily a registry update. Pinned digests, IDs and unsupported references cannot be checked by tag.
- **Check registry (read-only)** is manual. Verify the displayed address first. The selected Docker Engine requests metadata from the registry or its mirror, with a 20-second request timeout. QShell supplies no registry credentials, pulls no layers and does not change tags or restart anything. The manifest digest is compared separately with same-repository `RepoDigests` for the container image and the local tag. A multi-platform index change may not affect this platform. Missing digests, authentication failures, unsupported engines and network errors do not imply an up-to-date image.
- **Pull and recreate**: pulling in the check dialog requires separate confirmation. It downloads layers and may move the tag without changing existing containers. Manage Compose services through their project. Standalone replacement requires separate confirmation and is limited to simple QShell containers without mounts or custom environment variables. Successful replacement disables automatic restarts on the old container. Retaining the old container is not a data backup. Back up first. If switching fails, QShell attempts recovery; check both instances manually after network loss.
- **Compose overview**: filter by state or search project, directory, service, container or image. Counts reflect existing labeled containers only; fully removed projects are not discovered. Unhealthy, restarting, dead and nonzero-exit containers need attention. Open logs or image checks per replica. Missing paths or conflicting configuration labels disable project actions.
- **Compose actions**: review the host, configuration paths and detected services. **Pull** only downloads images. **Restart** does not apply new configuration. **Pull and deploy** validates, pulls and then runs `up -d`. A failed pull prevents deployment but does not roll back changed tags. **Force recreate** replaces services even without configuration changes. **Stop and remove** does not request volume deletion. Writable layers may be lost. Back up first. Actions may use sudo and use the current files on the server. Only use trusted projects, with a non-root absolute directory and ordered, regular YAML files in that same directory. Symlinks are unsupported.
- **Compose → Project file name** opens a trusted YAML file over SSH, independently of the SFTP root. The editor supports up to 16 regular `.yml` or `.yaml` files directly in the project directory. The edited file must be UTF-8 and at most 128 KiB. Validate the merged configuration in file order, then use **Save** or `Ctrl+S` to review changes. **Validate and save** does not deploy. Return to the project card to deploy separately.
- **Compose → Project file name → Local configuration history**: for saved hosts, the vault encrypts the original after validation and before writing changed content. Keep up to 10 versions per file and 200 total on this device. No sync or remote backup. Quick connections have only in-session history. An archive failure blocks writing; a failed remote write can still leave a recovery point.
- Select a timestamp to compare with the current draft. **Restore to editor** replaces only the draft and can be undone. Review **Save → Validate and save** separately; restoring never deploys. **Clear history** requires confirmation and affects only this file in its current scope. Reading or clearing requires an unlocked vault, access to the same SSH peer, project and file, and an unchanged remote revision. Removing the saved host or changing its address, port or username clears its history.
- Editing uses the SSH login account, not sudo. The directory must be writable and the file must be owned and writable by the account. Links are not supported. The host needs Compose, `sha256sum`, `stat` and `mktemp`. A host or content conflict blocks replacement: copy your changes and reopen the file. Replacement preserves POSIX mode and group but may not preserve extended ACLs or other metadata.
- **Compose → New Compose project** requires an existing absolute SSH directory and trusted YAML. Validate, create `compose.yaml` as the login user, then confirm deployment. Validation needs remote Compose and does not guarantee a healthy service.
- **Log center**: open **Docker → Containers**, or open a Compose project's log center to limit the list to its replicas. Search by container name, ID, image, project or service. Select 1–4 containers on the same host and click **Start**. Streams follow the selected IDs, not replacement containers with the same names.
- With multiple sources, timestamps default to on and the tail count applies to each container. Lines carry a `[container]` prefix and appear as complete lines arrive, not in timestamp order. Partial lines wait for a newline or the end of that stream. One failed source does not stop the others. Click a source or **All sources** to filter locally, even while paused, before exporting. The streams share a rolling display buffer of about 400,000 characters.
- **Logs**: select a tail of 100 / 500 / 2000 / 5000 lines or toggle timestamps to reopen the stream. Search is literal; **Aa** toggles case sensitivity. Filter by ERROR, WARN, INFO or DEBUG. These are heuristics based on common fields and level words, not Docker-defined metadata. Use **All levels** for unrecognized formats and multiline traces.
- **Find matches**: view filtered and total line counts plus all occurrences. Use `Enter` / `Shift+Enter` to step through the first 1000 highlighted matches. Pausing freezes the display, not the stream. Resume or use **Jump to latest** to follow the tail. Container logs retain roughly the last 400,000 characters and indicate truncation.
- **Desktop export** writes the filtered text snapshot at click time, including a paused view, not the entire server log. Plaintext exports may contain secrets. Closing the dialog, changing hosts, leaving Docker or locking the vault stops the container log stream and discards the view.

## Keyboard shortcuts

These bindings are for Windows and Linux. Press `F1` for the list on your platform, including macOS. Outside the terminal, `Ctrl+K` also opens the command palette and `Ctrl+/` opens the shortcut list.

| Action | Shortcut |
| --- | --- |
| Command palette | `Ctrl+Shift+P` or `Ctrl+Shift+K` |
| Host library / tabs 1–9 | `Alt+0` / `Alt+1` through `Alt+9` |
| Next / previous tab | `Ctrl+Tab` / `Ctrl+Shift+Tab` |
| Add host / duplicate tab / close tab | `Ctrl+Shift+N` / `Ctrl+Shift+T` / `Ctrl+Shift+W` |
| Split pane / toggle SFTP | `Ctrl+Shift+D` / `Ctrl+Shift+E` |
| Copy / paste / find in terminal | `Ctrl+Shift+C` / `Ctrl+Shift+V` / `Ctrl+Shift+F` |
| Increase / decrease / reset font size | `Ctrl++` / `Ctrl+-` / `Ctrl+0` |
| Switch between terminal and command buffer | `Alt+B` or double-tap `Ctrl` |
| In the buffer: run / new line / history | `Enter` / `Shift+Enter` / `↑` and `↓` |
| Select a range of files | Hold `Shift` and click the last file |
| Settings / lock vault (master password mode) | `Ctrl+,` / `Ctrl+Shift+L` |

## Synology and troubleshooting

**SSH works. Why is SFTP refused or timing out?**

SSH login and SFTP startup are separate steps. In DSM, check that SFTP is enabled on the SSH port you connected to and that your account has access to the folder. If the home directory is unavailable, QShell tries the SFTP root `/` on initial navigation. When offered, **Browse via SSH (read-only)** lists folders and file names only. It cannot open file contents, transfer files or make changes. The shell and SFTP roots may differ. Choose **Retry SFTP** once the service is available.

If browsing times out, refresh the directory. QShell can reopen a stale file channel on the same SSH connection and retry a listing once. It never automatically replays a write. Check the remote state before repeating a timed-out upload, rename or deletion.

**Why does Docker still ask for a sudo password?**

QShell first tries access methods that don't need a password prompt. When sudo requires a password and no manually verified credential is available, QShell tries the login password on that same SSH connection. Concurrent requests share the result. Key-based logins, a rejected password or a separate sudo password may require manual entry. QShell does not reuse one-time codes for sudo. Your account still needs the relevant permissions.

**Why are scheduled jobs read-only?**

**Operations → Scheduled jobs** allows editing only after successfully reading your user `crontab`. On Synology systems without a user `crontab`, you can still see accessible system schedules, DSM tasks and available systemd timers. Edit DSM tasks in DSM.

**Can I forward ports without saving a host?**

Yes. Add a temporary rule under **Operations → Port forwarding**. Closing the last terminal tab for that quick connection stops and removes its rules. Rules for saved hosts stay on this device. If a forward fails, check server permissions and whether the listening port is in use. Bind to `127.0.0.1` for local use only.

**Why are metrics missing or initially zero?**

The monitoring script reads Linux `/proc` over SSH and uses `df` for disk usage. CPU utilization, network rates and top processes require two samples. Wait a few seconds after connecting. If data is still missing, check read permissions and command availability.

## Platforms

| Platform | Status |
| --- | --- |
| Windows 10 and 11 | Tested |
| Android 8 and later | Tested on an Android 17 emulator |
| Linux | Core tests pass; the interface needs more testing |
| macOS | Built by CI; needs testing |
| iOS | Code is prepared, but no build has been made yet |

Reports from macOS, Linux and iOS users are very welcome.

On phones, the system may suspend QShell in the background and end its connections. Surviving terminal panes follow the reconnect policy above when you return. A terminated app cannot restore the old panes.

## Updates

Click the version in the status bar or go to **Settings → Updates**.

- **Check for updates automatically** and, on desktop, **Download updates automatically** are on by default. QShell checks GitHub for public stable releases about three seconds after unlocking at startup and every 24 hours thereafter. Disable downloads separately, or turn off automatic checks to stop both background actions. No host details or login credentials are sent to the update service.
- **Check for updates** only checks the version. After a manual check, choose **Download update**. Desktop builds check the release tag, download URL, package signature and signed version. On mobile or when no package matches your platform, use the releases page instead.
- Before choosing **Install and restart**, save your work, unlock the vault, close terminals, monitors, Docker log streams and forwards, then let transfers and sync finish. **Install automatically on exit** is off by default and applies only to this device. Installation is skipped if the vault is locked or work is still active. Verified packages stay in memory only. If you quit without installing, you will need to download again.

“No public stable release was found” does not mean you are up to date. If GitHub rate-limits a check, retry later. If signature or version verification fails, stop and report the issue to the maintainers.

## Security

- Passwords, private keys and passphrases are encrypted with XChaCha20-Poly1305 before entering the local database. The encryption key is protected by the system keychain or a key derived from the master password with Argon2id.
- Host names, addresses, usernames, tags, notes, snippets and the audit log are **not encrypted** in the local database. Do not put passwords in notes or snippets. Sync files are end-to-end encrypted.
- Locking the vault does not disconnect existing SSH sessions. Manually entered sudo passwords stay in memory until you lock QShell or quit.
- Pairing codes contain sync credentials and the sync passphrase. Keep them private. Use HTTPS for WebDAV over the internet to protect the login credentials.
- QShell collects no usage telemetry and has not had an independent security audit. See [SECURITY.md](SECURITY.md) for security boundaries and vulnerability reporting.

## Build from source

You need [Node.js](https://nodejs.org) 20 or later, [pnpm](https://pnpm.io) (version in [package.json](package.json)), [Rust](https://rustup.rs) 1.92 or later, and the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) for your system.

```sh
git clone https://github.com/GaryQK/QShell.git
cd QShell
pnpm install --frozen-lockfile
pnpm tauri dev      # Desktop app with the Rust backend
pnpm tauri build    # Installers in src-tauri/target/release/bundle/ by default
```

`pnpm dev` runs only the frontend. Native features such as SSH and update checks require Tauri. To isolate the development database (`qshell.db`), point `QSHELL_DATA_DIR` at a dedicated empty directory.

### Code map and checks

- The [feature views](src/features/) and [stores](src/stores/) use Vue, TypeScript and Pinia. Keep English and Chinese [translation keys](src/i18n/) in sync.
- The [frontend API](src/lib/api.ts) calls [Tauri commands](src-tauri/src/commands.rs). Backend modules include [SSH](src-tauri/src/ssh/), [SFTP](src-tauri/src/sftp/), [operations](src-tauri/src/ops/), [Docker](src-tauri/src/docker.rs) and [updates](src-tauri/src/updates.rs).

Run these checks from the project root:

```sh
pnpm typecheck
pnpm test
cargo test --locked --manifest-path src-tauri/Cargo.toml
cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
```

Integration tests that require real SSH servers are skipped by default. See [CONTRIBUTING.md](CONTRIBUTING.md) for the Docker test environment and mobile builds.

### Publishing a release

Local builds do not require an updater signing key. A `v*` tag triggers the [release workflow](.github/workflows/release.yml). The version after `v` must match `package.json`, `src-tauri/Cargo.toml` and `src-tauri/tauri.conf.json`. Before publishing the draft, check the installers, signatures and `latest.json`. See the [signed release guide (Chinese)](docs/updates.zh-CN.md) for setup and upgrade verification.

## License

[MIT](LICENSE). Built with [Tauri](https://tauri.app), [Vue](https://vuejs.org), [russh](https://github.com/Eugeny/russh) and [xterm.js](https://xtermjs.org).
