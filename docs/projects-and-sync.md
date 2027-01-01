# Projects and sync

[Spindle](../README.md)

## Projects

The **Projects** tab lists your projects with their chats nested beneath them. Click a project's name to open its page or its folder icon to show or hide its chats. The **+** on the Projects header creates a project.

**Create a project** asks what you are working on and what you want to achieve, with optional instructions. Choose a project style.

- **Classic** is the default. The project page starts a new conversation for each prompt. Existing projects keep this behavior.
- **Dynamic** creates a main conversation. Pick a model and use **Send to main**. Each request from the project page continues that conversation. Spindle asks the model to act as the orchestrator, split work into tasks, delegate each task to a helper, check the results and report back. It can answer questions directly. Helper calls count toward usage and follow the usual permission limits. Creating the project itself uses no model calls.

For example, ask the main thread to draft a field guide with separate forest and lake sections. Under **Orchestrator**, open a task to read its assignment and replies. Revisions sent to the same helper stay together. **← Main thread** returns to the orchestrator and **All project tasks** returns to the project. The Projects sidebar lists the main thread first and expands its task list by default. Use the chevron to collapse it.

The main thread keeps its own **Run on** choice. Its project and task history travel together when conversation sync is enabled. Archiving the main thread pauses coordination and lets you start independent chats. Restoring it resumes coordination. Moving or deleting it ends coordination. A branch is an independent chat.

The folder defaults to `Documents\Spindle Projects\<name>`. **Change** picks another location. A project's page shows its goal, composer, conversations, and controls for **Instructions**, **Name and goal**, **Files** (opens the artifacts folder), the folder path, **Sync and sharing** and **Delete project**. The project's goal and instructions are added to every chat in it. Files generated in a project chat go to that project's `artifacts` folder.

**Delete project** removes the project, conversations, queued work and schedules from Spindle. Type the project's name to confirm. Deleting synced conversations can also remove them from paired devices. Project files stay on disk unless you explicitly choose to delete them.

Project files follow the folder's access permissions. To work in an existing shared folder, open it as a project.

**Encrypted thread sync** pairs devices through that project folder. On each device, open the same LAN folder or a replicated copy that includes the hidden `.spindle` directory. Enter the same project passphrase. Enabling sync shares all existing and future threads in this project. Each completed turn and pending-work checkpoint becomes an authenticated, encrypted revision. Devices check for changes approximately every eight seconds. Offline edits that diverge appear as separate threads. A running task continues on its originating device. Receiving its checkpoint never dispatches another model request.

For a phone, choose **Export phone companion** in Projects. Open the exported HTML in a browser with Web Crypto on a trusted HTTPS origin or a supported local file. Choose the project metadata folder, or select its `sync-v1.json` and `thread-*.spindle` files together. Unlock it to read threads and prepare a draft. With a file picker, save the downloaded encrypted revision back to the same metadata folder. In desktop Spindle, open that thread and choose **Use draft in composer**. The companion keeps its key in memory and processes the selected files on the device. Inference runs in the desktop app.

Spindle encrypts the full local session for the signed-in Windows user, including queued prompts and attachment snapshots. Opening an earlier session migrates it atomically. Shared revisions use a random project salt, PBKDF2-HMAC-SHA256 (600,000 iterations) and AES-256-GCM. Keep the passphrase for recovery. Anyone with the passphrase and revision files can read the synced conversations. Credentials and executable queues stay on the originating device. Earlier explicitly published plaintext snapshots remain available under **Earlier plaintext shares**. Project output files, OS backups and copies of earlier sessions have their own storage protections.

## Run on and item invitations

**Run on** follows the last device that produced a reply in this chat. A new conversation inherits its project's last working device. Explicit chat choices take priority over explicit project choices, which take priority over these defaults. Reading a conversation leaves its destination alone. Select **Last active device** to follow execution again. A screen symbol marks a remote destination. Its dot signals current remote activity. Hover for the host name and status.

For work that belongs on another computer, open the project there and enable conversation sync between paired devices. On the controlling device, open the synced project and choose that host under **Run on**. The host must be available, recognize the same project and permit the work. Tools operate on the host's files. The controller keeps project metadata and conversation history. An offline host cannot execute a task. Selecting a different machine does not move the files.

When a remote task starts or finishes, Spindle prioritizes the conversation over a direct connection between those two devices. The host sends the saved reply and the requesting device checks for it without waiting for the regular batch. This requires an available direct route and respects conversation sharing, peer permissions and pause settings. Shared folders and HTTPS servers keep their check-in schedules. A relay-only server cannot deliver saved conversation history.

### Share a single item

1. Open a conversation, then **Settings › Sync › Share one item › Create or join a share**.
2. Supply the path of a shared folder, or the HTTPS address of a Spindle sync server in store or both mode. The server admin token is needed for creation only. Use the existing server command under [Sync across devices](#sync-across-devices) behind HTTPS. Use a dedicated folder without unrelated data.
3. Choose **Share this thread** or **Share project chats**. The latter includes archived and future project conversations. Review titles and message text for personal information before sharing. The share excludes file contents stored separately, attached images, tool receipts, account credentials, models, settings and grants. Anything pasted into an ordinary message can still be shared.
4. **Copy invitation** and give the destination and code privately to each participant. Anyone with both can read and contribute. Do not send the server admin token. Devices may use different local paths for the same folder.
5. On another device enter the destination, paste the code, and select **Join shared item**. Set a projects folder first when joining a project. Spindle creates a separate local project for the chats. Use **Sync now** to check immediately. Normal refresh runs while Spindle is active. Concurrent lines of conversation can appear as branches.

The invitation has no authority to run tools. A received transcript stays outside the recipient's ordinary device pool. Creating a share does not turn off the sender's existing sync settings. A participant may still copy text elsewhere. **Stop here** disconnects this installation only. It does not recall earlier messages, erase other devices' copies or revoke an invitation. For a changed audience, stop using the old share and create a fresh one. Use normal paired-device sync for direct live work.

## Sharing models between devices

On the device with the provider configured, open **Settings › Sync › Devices**, manage the receiving device, and select models under **Share my models with this device**. Either device can host. After syncing, the recipient can select those models in the normal model picker. Provider credentials stay on the host. Tools and files belong to the device running the chat. To run the whole chat on the host, choose that device under **Run on**.

Spindle tries the device’s advertised DNS names and addresses directly. A LAN or a reachable VPN such as Tailscale works without a hosted sync server. If the devices have no direct route, both can use the same updated HTTPS sync server. The model host opens an outbound connection, so it can serve behind cellular or home NAT. Keep Spindle running on the host. On Android, enable background work to serve while using another app.

- **A scoped key for another app.** On the receiving device, open the host's device card and choose **Use shared models in another app**. Copy the base URL and API key into the app's OpenAI-compatible provider settings. That key grants the same model selection. The host can choose **Rotate shared key** and Spindle distributes the replacement automatically. Update manually configured apps after rotation.
- **An independent key for an unpaired client.** On the host, turn on **Model API for other devices** and copy its URL and key. This key grants access to models configured on this host, including configured cloud models. Rotate it or turn it off from the same card.
- **LAN or VPN access from another app.** On the host, enable **Allow direct LAN / VPN connections (HTTP)** in **Settings › Sync › Devices**. Use the same scoped or independent key with any listed address, for example `http://mundell-pc-3.local:18180/v1` at home or your host’s actual Tailscale DNS name on the VPN. A short name such as `mundell-pc-3` also works wherever the operating system can resolve it. Direct HTTP carries the key and prompts in cleartext on ordinary LANs. A Tailscale route encrypts traffic through the VPN.
- **One URL while roaming.** If the calling app runs alongside a paired Spindle, enable **Model API for local apps** on the caller, use `http://127.0.0.1:18179/v1` with its local key, and select the shared model. Spindle can reconnect by a different name or IP for the next request. An app pointed directly at a `.local` URL relies on that name continuing to resolve. Use the VPN name for that app when roaming.
- **Supported API.** List models with `GET /models` under the copied base URL, then pass a returned model ID to `POST /chat/completions`. Text chat supports streaming, temperature, output limits on supporting providers, and token usage. Both endpoints take `Authorization: Bearer <key>`. [Gateway hosting](hosting.md#hosting-models-across-networks)

## Sync across devices

**Using shared web hosting?** See [Set up an optional HTTPS sync point](https-sync-point.md) for the PHP application, dashboard, device enrollment, queue limits and relay-only setup. This preview can exchange encrypted changes and small addressed jobs using ordinary HTTPS. Provider streaming and single-item account invitations still need the standalone server or their documented direct alternatives.

**Paired devices can sync directly.** On a shared LAN or reachable VPN, you can leave the server settings empty. A phone and laptop can exchange saved conversations while the desktop is off. A live job still runs on the device selected under **Run on**. Separate [single-item invitations](#share-a-single-item) currently require a shared folder or sync server.

When another device is working in a synced chat, the chat shows its name, current step and reply as it arrives. Steering, queued messages, attachments and answers go to the device doing the work. To answer permission requests remotely, enable **Allow this device to answer permission prompts for my running threads** on the host under **Devices → Manage**. If the connection drops, you can wait for it to reconnect or choose **Continue on this device**.

### Reading a conversation during catch-up

Spindle gives the open conversation priority within regular sync rounds. Large new chats can appear in their usual sidebar position before their messages arrive. **Waiting for earlier messages** means the selected history still needs records. **Another branch is catching up** means you can keep reading the verified conversation while Spindle repairs a separate branch.

Hover over **Send** or press and hold it on a touch screen for details. A **green check** means this copy recently matched a sync destination. The details include its name and the time. An offline device might still have changes. A **hollow circle** means this version is unconfirmed. An **amber mark** indicates missing history, a separate branch to review or a conflict. Local-only conversations have no badge.

### When a remote request loses contact

Spindle keeps the last preview while reconnecting. The original job may still be running. **Continue on this device** is a separate choice and can repeat work.

For a new remote request or a queued follow-up, Spindle saves the submission on this device. Interrupted attachment transfers can continue from the receiving device’s last retained chunk. If the receiver lost its partial copy, the upload starts again. Once the complete request could have arrived, recovery asks the original device for its decision. The receiver keeps receipts for seven days and extends them for active jobs. Acceptance means the job was saved. Restored jobs can still be paused.

If the outcome is uncertain, **Check again** requests status, **Copy prompt** recovers the text and **Dismiss** clears the local pending entry. Dismissal cannot stop remote work. Verify the original device before resending. Old approvals, answers, steering and stop commands are excluded from automatic recovery. Live attachment delivery leaves your project file settings unchanged.

See [conversation sync measurements](conversation-sync-verification.md) for traffic and test coverage.

### Managing shared conversations

Use **Branches** above the conversation to switch between its versions on desktop or Android. Switching the version you’re reading keeps the shared main branch in place.

Settings › Sync keeps conversations, projects, settings, skills, memories and API keys the same on your devices, end-to-end encrypted (servers and shared folders only hold encrypted records). Sign-ins like ChatGPT's stay per device.

- **Start syncing** in Settings › Sync, then add your other devices. LAN discovery uses UDP 47614, and direct sync normally listens on TCP 47613. If discovery misses a device, enter its DNS name or IP in **Network and servers**, or run `/sync peer ADDRESS`. Add `:port` when the other device uses a different listener port.
- Spindle shares each device's current IPs and available DNS names in encrypted sync records. It refreshes the list during sync and resolves names each time it reconnects. When available, Spindle discovers Tailscale MagicDNS automatically. **Network and servers › This device’s DNS names** accepts comma-separated aliases, including a LAN name and the full VPN name. Use names already registered by your router, operating system or VPN. You can supply these on Android as well.
- A shared folder or sync server can also carry changes between networks. Run a server with `spindle sync-server --data DIR --admin-token TOKEN [--mode store|relay|both] [--mailbox-hours N]`.
- **Private hosting:** Run the sync store behind an HTTPS endpoint restricted to your devices. [Deployment guide](hosting.md)
- **Device name:** defaults to the computer's name; change it with Rename on Settings › Sync, or `/sync rename NAME`. Other devices see the new name on their next sync.
- **Add a device:** Add a device shows a QR code and a short code; on the new device choose Join and paste the link, or type the code with the server's address. The new device then shows a number from 1 to 100; type it on the existing device to finish (three wrong numbers end the pairing). That way, someone who guessed the code still needs to see the new device's screen. With an account saved on your server, a new device can also join by signing in.
- **Large histories:** Pairing compresses the transfer when both devices support it. New chat revisions send changed turns in smaller records. Spindle compresses those records before encryption once all active devices support the format. Large catch-ups continue across multiple sync rounds. Keep devices current before joining a pool that already has compressed history.
- **Repair a conversation:** Sync retries missing chat records. If a copy still has a gap, open **Conversation settings** on a device with the complete history and choose **Resend full conversation**. Spindle republishes the conversation under its existing ID.
- **Compaction summaries:** Find the exact text under **Conversation settings › Context compaction › View summary**. Summaries sync with their chats and apply on another device when the summarized messages match.
- **Branches:** when two devices continue a chat before syncing, Spindle keeps both histories. **View** shows the other branch. **Merge** appends its new messages in order to the current chat and includes the shared history once. The merged chat syncs to other devices. You can also make a branch the default history or delete it.
- **Reading late replies** keeps a linked answer with its question. Spindle places other completed exchanges by request time, using reply time when needed. It labels these previews **Separate branch**. Edited versions, alternate answers to one question and exchanges without usable timestamps remain in **Branches**. Previews leave the model's active history unchanged until you merge.
- **Send** shows a green check for a complete sync within the last 150 seconds, a hollow circle when freshness is uncertain and an amber exclamation mark for missing or separate history or a pending sync decision. A partial connection can update the last successful sync time while the circle stays hollow.
- **Sync before sending** checks for newer messages for up to 750 milliseconds. If the check times out, a device is offline or records are still missing, Spindle uses local history and keeps syncing.
- Enable **Ask before sending if sync is unavailable** to wait up to three seconds and choose **Check again** or **Send with local history** when the check is inconclusive. A conflict detected before sending always prompts you to choose.
- **Sync defaults** apply to this device. Use **Installed skills** to control skill sync. **Providers without credentials** is off by default and requires opt-in on both devices. Shared loopback endpoints use the sending device's hostname and keep their original port and path. Use **Hostname for providers on this device** if the default name cannot be reached on your network.
- Under **Settings › Sync › Projects**, choose **Keep on this device** to stop sending and applying chat changes here. Copies already shared remain on other devices. Choosing **Sync** again can share edits made while sync was off. If both copies changed, check the branches.
- Ordinary project files stay local. To transfer a copy, choose **Export project** and check **Include the project's files**. The ZIP also includes the project chats.
- **Devices → Manage** lets you choose which changes to receive from a peer. On the execution host, **Allow sandboxed jobs from this device** enables remote work. Use the job type checkboxes to limit what the peer can run. **Allow host jobs from this device** permits a capability inventory. On Windows and Linux you can separately permit **Read public pages with the isolated browser**. A model can then submit a remote job with operation `web_open` and the public URL in `path`. The host checks both permissions and its web-access setting.
- **Stop sync** pauses the project across the pool and keeps local copies. **Resume sync** lets devices catch up. Persistent project IDs let a device reuse an existing copy after a rename or re-pair.
- **Delete project on all synced devices** requests removal across the pool. **Also delete project files on all devices** starts unchecked. Offline devices receive the request when they reconnect. A device with local-only chats keeps its copy and records the reason in sync activity. Review it there and delete locally if appropriate.
- **Devices:** turn off **Receive sync** to pause new updates from a device. **Manage** controls incoming categories, individual projects, and permission to run sandboxed jobs on this device. To retire an installation, choose **Remove device** in its card. Removed devices stay under **Show removed devices** for reference.
- New projects carry a UUID in `.spindle/sync-id.json`. Older projects keep their saved sync IDs. To join a confirmed legacy duplicate, use `/sync link-projects <duplicate ID> <original ID>`. Spindle groups the chats under the original project and keeps both folders on disk. Paired devices learn the link on their next sync.
- **Unread:** a dot marks a conversation with new messages or branch updates you haven't viewed on this device. Open the conversation to clear it.
- **Startup and background:** In **Settings › Appearance**, **Keep Spindle running in the tray** keeps the current workspace active when its window closes. **Start Spindle when I sign in** starts sync and schedules at login. **Exit Spindle** in the tray, **Ctrl+Q**, or `spindle service stop` stops the current instance and holds its queued work.
- Command line options include `spindle sync [now | status | check | devices | create NAME | folder PATH | server URL [ADMIN] | account USER PASSWORD | join-account URL USER DEVICE PASSWORD | pair | pair NUMBER | join LINK-OR-CODE [WHERE] [NAME] | rename NAME | peer ADDRESS | remove DEVICE | switch NAME on|off | project DIR conversations=on|off|global hidden=on|off]`.

### When a device is waiting

Open **Settings › Sync › Check connection** on the waiting device. Each peer gets a result and a suggested next step. **Technical details** shows the individual address attempts, listener port, recent connections and local interfaces. **Copy** includes those details. A successful identity check confirms that the two Spindle installations can communicate at that moment. The last sync result records whether the data exchange succeeded.

| Finding | What to check |
| --- | --- |
| A hostname fails to resolve | Try the peer’s current LAN or VPN address under **Network and servers**. For a Tailscale name, check that both devices are connected to the same tailnet and MagicDNS is available. |
| The peer has a private address on a different subnet | Connect both devices to the same LAN or a VPN that routes between their addresses. Guest Wi-Fi may isolate devices even on the same network. |
| TCP is refused or times out | Compare the port with the one shown on the other device. A refusal means something answered the TCP attempt. A timeout can come from a sleeping device, missing route or firewall. |
| TCP works but Spindle rejects the connection | Check which device answered and whether both devices appear as active members of the same space. |

For off-site IPv4 problems, expand **Check router for double NAT or carrier-grade NAT** and enter the **Internet/WAN IPv4** shown by the router. The check runs locally. A private WAN address suggests an upstream router. An address in `100.64.0.0/10` is consistent with ISP address sharing. A phone or VPN interface can also use that range, so use the router reading. [IETF shared address space](https://www.rfc-editor.org/rfc/rfc6598)

An always-on, paired Spindle device can carry encrypted records between two devices that connect at different times. Each needs a working route to that intermediary. Spindle retries alternate LAN, VPN and IPv6 addresses and gives the last authenticated route a head start. When a peer or shared folder reports its full inventory, Spindle resends records missing after a restore.
