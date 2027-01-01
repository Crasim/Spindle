# Spindle HTTPS sync point

This optional PHP application provides short HTTPS exchanges on shared hosting. Direct LAN or VPN sync works independently. The website stores encrypted records and delivery metadata in SQLite outside the document root. It has no model-provider login, browser chat, file storage service, shell or execution route.

## Connect an existing group

On Windows, opening Spindle from a different folder can show an empty workspace. If old conversations and paired devices are missing, close the preview and reopen your usual Spindle shortcut. With that single workspace open, run **Open my workspace.cmd** in the preview folder. Check the displayed folder and exit the original via its tray menu. The launcher verifies the adjacent preview and starts it in that folder. It does not import, merge or reset a workspace. Build this pair of files with `python tools/package-windows-preview.py target/debug/spindle.exe target/windows-preview`.

1. Open the dashboard on the primary SSL domain under `/spindle-sync/index.php`. Use the dashboard password from the private local access file. A new one-time code from **Connect a group** lasts 10 minutes. The initial code in the access file works once.
2. Pick one already paired device as the group owner. In **Settings → Sync → Network and servers**, enter the full address and one-time code. The current preview defaults to **Relay only**. Leave **Include encrypted chat and project history** unchecked for a jobs-only connection. Selecting it can send existing eligible history on the first exchange. Select **Add server**. The owner registers current active group members, including offline ones.
3. On each other already paired device running a compatible build, use **Add server** with the same address and an empty code field. Do not create another group. **Server saved on this device** confirms the configuration. Look for **Last contact** in the first Sync card to verify that the site answered. An owner can recommend timing under **Check-ins**. A device that has made an explicit choice keeps it.
4. For a new device, start QR pairing on the owner. Scan on the other device and compare the displayed number before approving it on the owner. Long QR invitations can rendezvous through HTTPS. Short typed codes use a direct address on this host. Timing preferences travel in the authenticated welcome. Faster settings require a local choice. Pairing does not grant remote job permissions.
5. For an initial test, choose **Sync now** on each device. The dashboard tracks accepted records, fetches, last contact and revocations. It does not show message text or prove that a remote action succeeded. Use the receipt in Spindle for that.

### Limit a whole group to relay only

In the dashboard, choose **Restrict group to relay only**. This blocks uploads, listings and downloads of conversation and project history for every member, including earlier builds. Earlier encrypted copies retain their original expiry time. The dashboard shows the signing device prefix, count and last expiry. Re-enabling history can expose unexpired copies to paired devices. A client can opt out locally even if the site allows history.

Older previews with a **Relay only** checkbox used the opposite default. Select **Relay only** under the server's **Check-ins** before using those builds. With the current preview the first Sync card shows the group restriction and a **Ready for remote work** button. It checks immediately, then once per minute for 15 minutes.

## If the laptop looks empty

| What you see | What to check |
| --- | --- |
| No paired desktop and no earlier conversations in Spindle | Open the original shortcut under the same Windows account. If it shows your workspace, use the launcher above. Leave pairing and reset alone. |
| Device IDs and counts on the website | This is the activity dashboard. Open Spindle to see names, projects and messages. |
| The correct paired devices but no older messages on the new device | Relay only carries device updates and addressed work. Use direct sync for conversation history or deliberately enable history on both devices. Check that the project or chat is included in sync. |
| A device shows **Waiting for first check-in** | The owner admitted it. That device still needs a compatible build, the same server URL in its paired workspace and a successful **Sync now**. Leave the setup code empty. |
| The job shows **Waiting for host** | Check the receiving device’s last contact and grant. Use **Sync now** on the receiver and then on the sender. Check the original job ID before sending another request. |

## Remote work

On the device doing the work, open **Settings → Sync → Devices → Manage** for the sender. Enable **Allow host jobs from this device** only for a trusted device. A read-only check from the sender is `/remote inventory DEVICE`, where DEVICE is a name or unique prefix from `/remote devices`. Check `/remote status`. A sandbox, browser, model or project still needs its own access.

Use **Ready for remote work** on the receiving point for up to 15 minutes, or select **Sync now** manually on both sides. A new delivery can wait until the receiver checks. Low cannot discover a change on a disconnected host without a signal. For unattended receivers, configure an optional idle interval that is short enough for the queue lifetime. The client tries the direct peer first. A job already delivered directly is excluded from the hosted upload. Existing request IDs and receipts remain the duplicate-execution guard. Keep the direct connection available for attachments, project trees, bulk output and long-running interactive work.

## Timing and limits

| Profile | Minimum gap | Signal window | Batch delay | Idle checks |
| --- | ---: | ---: | ---: | ---: |
| Low | 30 min | 60 min | 5 min | Off |
| Balanced | 5 min | 15 min | 1 min | Off |
| Fast | 30 s | 2 min | 15 s | Off |
| Custom | 30 s to 1 day | Up to 7 days | Up to the gap | Optional |

Manual refresh, pairing, explicit jobs and active control messages are separate from background checks. Direct discovery and existing standalone-server live sockets have separate keepalives. The timing applies on this device. Ready checks once per minute, stops on restart or after 15 minutes and never travels in a pairing invitation. Presence expires in 20 seconds. An addressed live control can wait on the site for 90 seconds. Its signed deadline caps retries at two minutes from the original input. Check the original job or thread before resending an unconfirmed action.

The application enforces 32 MiB of queued envelope data per group, 1 MiB per record, seven days for conversation changes and 15 minutes for addressed deliveries. Expired entries stop being served immediately. Physical cleanup happens on subsequent authenticated activity. The dashboard counts retained entries including records already fetched. The queue is not a backup. Recover missing history from a paired device. Use hosting appropriate for the content and account terms. Conversation text can contain sensitive data even when file transfers are disabled.

## Install and verify

For a command-line setup on a previously enrolled peer, use `spindle sync relay-point https://example.org/spindle-sync/index.php` for jobs only. The explicit `history-point` command enables both history and jobs if the group permits it. Use the masked setup field on the owner to keep credentials out of command history. Run `spindle sync status` to find a destination number. For example, `spindle sync checkins 4 ready` enables 15 minutes of check-ins for destination 4. Use `stop` to finish early. The other options are `low`, `balanced`, `fast`, `store`, `relay` and `both`.

To test failover, record the initial network setting. Temporarily turn off only direct Spindle peer sync on the sender, leave the web point active and request a read-only inventory. Confirm the job ID completes on the sender and that the dashboard shows an addressed delivery and a return receipt. Restore the original peer setting. A queued request by itself proves only the outbound route.

Use PHP 8.1 or newer with PDO SQLite, sodium, sessions and HTTPS. The PHP account needs permission to create its own private data directory alongside the document root. The site must pass the standard HTTPS flag. The service never trusts a caller-supplied forwarded-protocol header.

Extract the **spindle-sync-host.zip** release asset on your computer. From that folder, run `python tools/package-sync-host.py https://example.org/spindle-sync/index.php target/my-point` using your own site address. Use Python 3.10 or newer. Keep `owner-access.txt` in private storage outside the web root and source control. Upload **only** the generated `target/my-point/spindle-sync.zip`. Extract it into an empty directory at that exact address. Remove the uploaded archive afterward. Repack from the same local folder to retain the dashboard password. Back up the access file before cleaning build outputs. Point address changes require a new setup.

For an existing preview host at the same address, back up its private database and settings. Update `index.php`, `dashboard.php`, `app.css` and `.htaccess` from `web/sync-point` together. Keep the existing `settings.php` file. The first request migrates the database. Check each existing group's policy before connecting clients. Set **Restrict group to relay only** for groups that should keep history off the host.

The group is identified by its existing secret-derived space ID. The first registering device signs subsequent device admissions. Each member signs requests using Spindle's existing Ed25519 identity, including the host, route, cursor, body digest, timestamp and nonce. The server sees pseudonymous device IDs, traffic, sizes and record kinds. It can delay or drop data. The group key remains with clients. A recipient-specific queue does not make a separate encryption key for each member. Limit each group to trusted devices. This version does not add a separate offline CA, post-quantum device credentials or a group-owner transfer mechanism.

The read-only `?capabilities` contract reserves future web integration. Viewer mode is off. The dashboard refreshes on demand. No provider credentials or model operations are supported by the web app.

Build tests with `cargo test --locked --bin spindle --no-run`. Pass the emitted test binary to `python tools/test-sync-host.py PATH_TO_TEST_BINARY`. The local test needs PHP and Python cryptography. For an authorized deployed smoke test add `--site-access PATH_TO_OWNER_ACCESS_FILE`. That creates a disposable group on the site. Use the ordinary direct sync path for individual outside-group item invitations requiring the standalone account service.
