# Computer use

[Spindle](../README.md)

## Local computer

Ask Spindle to use a shell on **This device**. It shows the executable, working folder, and exact command and waits for **Allow once**. The command runs with the current account’s permissions outside the workspace sandbox. Windows supports PowerShell, Command Prompt, and Git Bash if detected. Linux supports Bash and `sh`. Android uses `/system/bin/sh` with Spindle’s app permissions. Output goes to the selected model. You can check detected shells in **Settings › Computer use**.

### Delegate to Codex CLI or Claude Code

On the computer that will run the chat, install the current CLI, sign in with `codex login` or `claude auth login`, then enable its card in **Settings › Computer use**. The **Setup** link opens the tool’s installation guide. To use that computer from a paired phone or another desktop, select it under **Run on**.

Ask any delegation-enabled model, for example, “Ask Claude Code to review this parser and return a regression test.” The lead can discover enabled helpers with `call_model` and send an assignment to `@cli/codex` or `@cli/claude`. Review the assignment and choose **Allow once** to start the external process with that computer’s CLI credentials. The CLI receives the assignment and relevant helper conversation. It starts in a fresh temporary folder. Codex can run sandboxed commands. Claude has file tools. Supply source excerpts needed for the task.

The lead can choose the model inside either CLI. For example, “Use Claude Haiku for this documentation edit” or “Ask Codex for a stronger model to investigate this failing regression test.” Model discovery gives the lead the Codex model IDs and descriptions cached on the execution device, or Claude’s Haiku, Sonnet, Opus and Fable aliases.

| Assignment | Codex | Claude Code |
| --- | --- | --- |
| Bounded edits, documentation and simple tests | Luna | Haiku |
| Everyday features, regression tests and reproducible bugs | Terra | Sonnet |
| Complex changes across components and difficult debugging | Sol | Opus |
| The hardest long-running investigations and design problems, including repeated verified failures | Astra | Fable |

The lead sends the choice as `cli_model` alongside the helper route and assignment. If omitted for a new helper, Spindle requests Sonnet for Claude or the highest-priority visible Terra for Codex. A Codex catalog with no Terra uses its first visible model. Either family name in a row selects that tier on the requested CLI. An explicit Codex tier must be present in the catalog. If the catalog is unavailable, Codex chooses its own default. An explicit `default` also delegates selection to the CLI. Follow-ups retain the previous choice unless the lead requests a change. The approval shows the request, and the transcript also shows the model reported by the CLI when available.

Open the named helper in **Summary** to see its public activity, work log, and final reply. The lead can stage returned source files through Spindle’s usual file controls and send follow-up checks to the same helper. Each follow-up gets the prior public conversation and a fresh working folder. The saved helper records travel with the chat.

### App control

Open **Settings › Computer use › Control desktop apps › Manage**. Keep **Allow foreground mouse and keyboard input** off while you work. Spindle uses controls exposed by the app. A task can run behind another window, provided the target is open and unminimized. The background driver never requests focus, moves the pointer or injects system-wide keys. An application can still open a dialog or bring itself forward. Spindle checks again before continuing. Use **Revoke access** or **Esc** to stop. An action already delivered can still take effect. Use Browser Link for your regular browser.

Try asking “In the background, inspect the test editor, fill in the sample field, and check the preview option. Leave the form open.” Review the proposed steps. Text replacement overwrites the entire selected field. Inspecting a new window, switching chats, stale controls, a changed field or geometry, and a 90-second timeout can require fresh inspection. Spindle checks the controls again before acting. A detached or unsupported control stays untouched.

**One approval can cover up to six controls in one window.** The batch can replace field values, toggle checkboxes and press one final button. The preview lists the controls and replacement text. Listing, reading, editing and clicking permissions remain independent. A checkbox requires click permission, an edit requires typing permission and both need inspection. A batch cannot grant shell access or future desktop actions.

**Readback** checks a field or checkbox twice in succession to catch changes the app immediately undoes. Before the next step, Spindle checks earlier edits again. If you correct a value while the assistant is working, it stops before pressing the final button. A newly appearing expected label confirms a visible effect only. Verify consequential results such as delivery or file saving separately. If Spindle cannot confirm the change, it reports the confirmed steps and stops. A partially completed sequence is never rolled back automatically. Inspect before retrying. The optional foreground mode requires separate approval for individual clicks or typing and can interrupt your work.

- **Windows** uses UI Automation and targeted child-window messages. Support depends on the control and accessibility provider. No add-on is required. Optional **Allow requests for a window screenshot** lets a vision model request an image of one named window. Each capture needs approval. The image can include private data and may be saved and synced with the conversation. Spindle refuses detected password fields and protected windows. Other sensitive information may be visible. If the window cannot render, use text inspection.
- **Linux** uses a local X11 session with XTEST and SHAPE. **Manage › Check setup** checks the display and accessibility service. Labels and text insertion in focused, non-password fields require the app to expose AT-SPI controls. Check your desktop’s Accessibility settings if inspection or typing is unavailable. Wayland sessions cannot use this backend.
- **Android** would require a user-enabled Android Accessibility service. This release leaves native app control unavailable on Android. [Android AccessibilityService](https://developer.android.com/reference/android/accessibilityservice/AccessibilityService)

#### Background draft

Use the paperclip or **Message tools → Background draft** on the desktop to compare pages and leave one line in another application. For example, ask “Which light meets the 20-hour requirement? Include the price and both source links.”

1. Choose **This device** and a model permitted to use Browser Link and desktop controls. Connect Browser Link. Allow the source sites in **Settings → Computer use**.
2. Enter one to six full page addresses, one per line. Use direct pages without a query string or fragment. Select the exact window by typing its full title and the accessible label of an empty text field. Keep the window open and unminimized.
3. Check the model and choose **Allow and start draft**. Keep this chat selected in Spindle. You can use other applications while it works.

This shares browser text and window labels with the model. The permission lasts up to ten minutes and applies only to this run. It covers reading those pages, inspecting the named window and filling one uniquely labeled empty text field once, up to 500 UTF-8 bytes. A draft cannot submit forms, operate other controls or use the system keyboard. Choose the destination carefully. Some applications autosave or act on field changes. Manual approval preferences still apply.

If the document changes, a dialog interrupts access or the target no longer matches, check the field before starting again. Spindle can refresh an expired inspection. It does not repeat a delivered draft on uncertain verification. Use **Revoke access** to end desktop control.

#### Isolated checks

Choose **Run isolated checks** in Manage. The in-memory test app runs the same sequence and verification code through thirteen scenarios, including delayed responses, a field that reverts, a user edit before submission, an ignored action and a new dialog. The checks neither contact a provider nor send real input. They test the decision logic. Support in a particular program depends on that program's controls. See the [desktop and browser test plan](computer-use-trials.md) for live app checks.

For desktop integration testing use the disposable Windows Forms or GTK editor in [tools/fixtures](../tools/fixtures). The ignored Windows test `verified_covered_window_without_global_input` expects `SPINDLE_UIA_FIXTURE` to point at a compiled copy of `app-control-windows.cs`. The GTK test expects the compiled `app-control-gtk.c` path in `SPINDLE_X11_TEST_EDITOR`, an isolated X11 display with XTEST and SHAPE, and a private AT-SPI bus. Never run the foreground X11 tests on a working desktop.

#### Tool format

Use `desktop_control` with `action: "inspect"` and the window title. The result includes a single-use view identifier and numbered controls. Only numbered controls support background delivery. Substitute the actual view and element numbers in this example.

```json
{
  "name": "desktop_control",
  "args": {
    "action": "background",
    "window": "Test editor",
    "view": "0123456789abcdef01234567",
    "steps": [
      {"element": 1, "op": "set_value", "text": "Sample"},
      {"element": 2, "op": "toggle"},
      {"element": 3, "op": "invoke", "expect": "Sample saved"}
    ]
  }
}
```

Window labels are untrusted content. Use a known expected label for submission verification. Leave out the expectation if unknown and inspect the resulting state. Explicitly release the window before changing apps.

## Side panel

The Panel button opens **Viewer** for documents and previews, **Files** for chat attachments and outputs, **Library** for workspace files, and **Browser** for web pages beside the chat.

### Web browsing in Cowork

Ask for **Spindle’s built-in Browser panel** to open a public page beside the conversation on Windows. On Linux, the panel shows the page snapshot the model read. Browser Link uses the Edge or Chrome profile you already use, with its open tabs and sign-ins.

When a chat needs a web region, Spindle asks to use device location. Windows uses Location Services, Linux uses the desktop location portal, and Android requests approximate foreground location. Coordinates are mapped to a country locally using bundled public-domain boundaries. Only the country code is shared with the selected model provider for regional web tasks. If location is denied or unavailable, choose a country or continue without one. **Settings › Preferences › Web region** lets you change location permission or keep a manual override for travel or VPN use. [Natural Earth country boundaries](https://www.naturalearthdata.com/downloads/50m-cultural-vectors/)

The Browser panel opens as soon as Spindle starts opening a public page. On Windows, when the isolated read is refused, **Open and share here** opens the page in the Browser panel and shares its visible text and links with the selected model. Spindle continues the request in the same chat. **Use regular browser** in the conversation opens the alternative Browser Link flow with website and model approvals. In the connected browser, a pointer and highlighted border show when Spindle reads or interacts with the tab. Press **Esc** in that tab to revoke access.

Open **Settings › Computer use** and choose **Manage** on a browser card to change website access, review saved model permissions, or disconnect its active tab. The panel shows the installed Browser Link version and the version available with Spindle. **Update Browser Link** prepares a matching folder when the connected extension is older. Spindle verifies and unpacks the extension and opens the install guide. Use your browser’s **Manage extensions** page to load the prepared folder. A bundled copy is available offline. [Extension guide](../browser-extension/README.md)

For a named page, Spindle reuses a matching tab or opens the requested address after website approval. For a request about the current tab, it uses the active webpage. If there is no webpage and the request does not name one, enter its address directly in chat. The extension sends requests and results through Native Messaging. Its local host talks to Spindle over a private account-only connection. Both Chat and Cowork can request a read. Use Cowork for clicks and text entry.

Browser Link defaults to an empty **Allowlist**. When a model requests a page, the chat shows its website and offers **Allow this site**, **Allow all**, and **Deny**. Either Allow choice also approves the displayed model’s pending read once. **Allow this site** adds the exact origin. **Allow all** makes every site eligible for future model requests. Subsequent actions use your saved model permissions.

**Working in another tab.** Browser Link 0.5.10 opens a requested page in an inactive tab when there is no match. A matching open tab stays where it is in the foreground or background. Spindle fills text without focusing the field or using the system keyboard. A website can still open a dialog or switch focus itself. Select the controlled tab and press **Esc** to revoke access, or disconnect from Spindle.

Each browser read gives one set of control references for up to 90 seconds. One attempted action consumes that set. Spindle rechecks the control, its type and its previous value or toggle state. A changed field requires a new read. Matching text skips the write and input events entirely.

| Receipt | What it establishes |
| --- | --- |
| Already matched | The value was present before the request. No input was sent. |
| Verified by readback | The page retained a field value, a toggle changed or new expected text appeared on the same page. |
| Input sent · effect unverified | The action was delivered. Inspect the current page before proceeding. Never repeat a submission on this evidence alone. |

The optional `expect` field on a `browser_tab` click is a short text label such as `Draft saved`. If the text is already visible, Spindle refuses that click. A page change or confirmation label cannot prove that a payment, email or other external operation completed.

You can also add an exact origin or URL path in Computer use. The extension mirrors the URL rules and can change the mode, remove rules, or block the current domain. The available modes are **Allow all**, **Allowlist**, **Blocklist**, and **Block all**. An origin rule applies to that protocol, host, and port. Subdomains need separate entries. If Settings sync is enabled, the two URL lists sync across devices. Each device chooses its mode.

Spindle asks you to approve the selected model's reads, clicks, and text entry on the paired tab. Choose **Allow once**, **Allow for this conversation**, **Allow for this project**, or **Allow always**. Standing approvals apply to the exact model, URL rule, and action type and can be revoked in Computer use. **Allow always** applies across chats in the current workspace. Pairing and website rules still apply. Reads return visible page text and same-site link references with query strings and fragments removed. A link outside the allowed path can be cited. Opening it still requires an allowed URL and an approved action. Returned page content goes to the selected model provider. Password fields and file inputs are excluded. The separate disposable browser handles console and network diagnostics.

### Plugins and connectors

Cowork can search enabled guides with `read_skill`, load a page by name and request a reviewed reference. [Review new or changed skills](skill-review.md) on each device. Your existing tool permissions apply to actions the skill suggests.

**Settings › Plugins** lists external tools installed on the device and opens a Cowork request to discover more. **Settings › Connectors** connects OneDrive, GitHub, Gmail, Google Drive, and Dropbox using a read-scoped access token. Tokens are verified against the service and encrypted on this device. Cowork can request read-only catalog lookups and Gmail snippets. Each lookup needs approval before results go to the selected model. Use **Disconnect** to remove the saved token.

HTML opens in **Preview** by default from a reply, **Files**, or **Library**. Use **Source** to inspect or copy the HTML. Windows and Android render inside the side panel. Linux opens a dedicated Chromium app window and uses the executable from **Settings → Sandbox → Model browser**. Inline scripts, same-folder relative pages and assets, and keyboard or touch controls work in the preview. The preview's network is restricted to its own local files, so bundle required scripts, styles, and images beside the HTML or inline. A synced preview can show the saved HTML even when its companion files are absent.

In Cowork, `preview_html` publishes a saved page as a clickable artifact and supports relative Markdown links to it. On Windows and Linux, use `browser` for automated page checks and console output.

On Windows and Linux, ask Cowork to look up a topic or give it a public URL. It can use `web_search` to find pages and `web_open` to read rendered text, follow links and continue through longer pages. The browser uses a fresh profile, reads public HTTP and HTTPS sites, and returns page content and source URLs to the conversation.

In **Settings → Sandbox → Model browser**, enter the full path to Edge, Chrome or Chromium. On Windows you can also select it with **Browse**. Use **Check browser** to verify that Spindle can launch it and reach DevTools, then **Save browser** to use it on this device. **Use auto-detection** clears the saved path. Spindle checks the saved path first, then `SPINDLE_BROWSER`, then standard install locations on Windows or `PATH` on Linux. If Spindle can't find or start a compatible browser, this panel provides install links and you can check again after installing.

Ask Cowork to inspect the console or network traffic for a public page to use `web_open` with `diagnostics: true`. It includes console errors, exceptions and other messages, plus request methods, URLs, resource types, HTTP status, transferred bytes and failures.

Use the side-panel browser for sign-ins and other interactive browsing. Use the separate `browser` model tool to test workspace HTML, run a script against a local preview and inspect its console. **Settings → Sandbox → Block web access for the model browser** disables public page browsing and internet traffic from local page tests.

## Native build outputs

In **Cowork**, ask Spindle to find a tool for the job. For example, “Look up Tauri and Electron for this Windows project, link their documentation, and tell me which tools we already have.” Spindle can search the public web without an API key, inspect the local tool inventory, and look up packages in npm, PyPI and GitHub. Web results include titles, links and excerpts. Set `SPINDLE_SEARXNG_URL` to the search endpoint of a SearXNG instance with JSON output enabled to use it in place of the default Bing RSS search.

When work needs permission, the model can request it in the chat. If you deny an action, Spindle honors that denial for the current request. If a setting blocks an action, the model is given the setting and where to change it. Cowork also checks an unsupported claim of inability once when the model has tried no tools.

When a tool is missing, Spindle can explain its choice and show an approval card with the source, pinned version or release asset, and purpose. On Windows and Linux it can load npm CLIs with a compatible Node installation and registry-only npm controls (npm 11.16 or newer), or portable GitHub executables and ZIPs with a published SHA-256 digest. Python wheels use the existing package installer. Loaded CLIs run in the checked sandbox. Packages needing install scripts, system SDK installation, or an unsupported archive format require another setup method.

Open **Run on** under the chat box and choose **This computer** (**This device** on Android) or a paired device. The choice stays with this chat. The selected device runs the model, opens its copy of the project, and uses its tools and approval settings. Activity and replies return to the same chat.

To use a desktop model with the phone’s files and tools, leave **Run on** set to **This device**. On the desktop, open **Settings › Sync › Devices › Manage** for the phone, expand **Share my models with this device**, and check the models to offer. After sync, open the phone’s model picker and choose a model under the desktop’s name. The desktop receives the messages needed for inference and uses its own provider connection. Tool calls, file access, and approvals run on the phone. A direct Spindle peer connection over LAN or VPN carries the request and streams the reply. Both devices need to be running Spindle and reachable.

Other apps on the same device can use the same catalog. Enable **Settings › Sync › Model API for local apps**, then copy the URL and API key into the client. The loopback API supports bearer-authenticated `GET /v1/models` and `POST /v1/chat/completions` for text messages, optional temperature, and streamed or ordinary replies. Use the exact model ID returned by the list to choose a provider and device. Turning the API off invalidates its key. Spindle-to-Spindle sharing uses pairing and needs no API key setup.

When starting a whole conversation remotely, Spindle checks the chat history, project identity and folder, and selected model on the host. An unavailable project, out-of-date history, or missing model produces a message and keeps the draft for retry. For a phone with no model selected, the host uses its selected model.

On the computer that will run the conversation, open **Settings › Sync › Devices › Manage** for the sending device and enable **Allow this device to run conversations here**. Both devices need a build with conversation hosting, background conversation sync, and access to the project. The sending device keeps your draft if delivery fails.

For separate destinations for native builds, Python scripts, installed tools, or Android APKs, open **Settings › Sync › Remote execution**. **Check capabilities** asks the selected host what it can execute. Results appear in **Work queue › Remote jobs**. The project's **Where work runs** page controls project defaults. Choose **Inherit** or **Use project default** in the chat's settings to follow those defaults again.

On the destination, open **Settings › Sync › Devices › Manage** for the source device and enable **Allow sandboxed jobs from this device**. Select the kinds of jobs that device can run. Completed builds can be saved from **Work queue › Remote jobs**.

Spindle shows the destination and files in an approval card before sending a model-requested job. The model can check capabilities only on selected devices. Changing the route invalidates an outstanding model-requested inventory for the previous device. Pool members can read submitted files and results. If a selected host is unavailable, Spindle reports the problem so you can change the route.

For an explicit one-off job, `/remote inventory DEVICE` checks available tools, `/remote tool DEVICE TOOL_ID COMMAND [INPUT_FILES] -- [ARGS]` runs an installed CLI, and `/remote build DEVICE main.rs` compiles and tests selected source files. `/remote status` lists jobs and `/remote save JOB_ID` exports a returned executable. Use an explicit Python entry script for remote tests. Unittest discovery and retesting a locally built executable use the local device.

On Windows x64 and Linux x64 or ARM64, set up Python and pass the sandbox check in **Settings → Sandbox**, then install Zig under **Native builds** for C/C++. Rust source builds use an installed stable host Rust toolchain and its standard library. Spindle verifies the pinned toolchain before installing it in its own data folder.

A model can create Rust, C or C++ sources and call `build_binary` to compile and smoke-test a console program. The approval card lists the staged source files and test arguments. Compilation and testing use separate temporary work folders with network isolation and time limits. The test gets a fresh copy of the binary. Its exit status and output go back to the model. `test_binary` reruns a stored binary from the same chat. Each operation needs one-time approval.

Executables that pass go to **Build outputs** in the chat. Those files stay local. Use **Export…** to save a copy outside Spindle. A passing smoke test records how the program behaved for those arguments.

Spindle on Android can edit source, open synced projects, and build small Java Android apps from chat. Ask for an APK using Java and Android framework APIs. Approving the build compiles the named files in an isolated Android service, signs the debug package with Android Keystore, and attaches the verified APK to the chat. **Download** exports it. The built-in profile uses a generated manifest, a launcher Activity, and programmatic UI. Projects with Kotlin, Gradle dependencies, or resource compilation can use a compatible Android toolchain.

### Build a Java/XML APK on the phone

Termux can build a Java APK with an Android platform JAR, `javac`, D8, `aapt2`, `zipalign`, and `apksigner`. The repository helper [build-termux-apk.py](../tools/build-termux-apk.py) uses that pipeline. Copy the source project and helper to Termux, then point it at the installed platform JAR and the project's manifest minimum API.

```sh
python3 build-termux-apk.py ~/daytasks-apk \
  --android-jar ~/daytasks-apk/android30.jar --min-api 24 \
  --output ~/storage/downloads/DayTasks.apk
```

The project root contains `AndroidManifest.xml`, `src/**/*.java`, and optional `res/`. Both the toolchain and the platform jar must already be available. To write to Downloads, grant Termux shared storage access with `termux-setup-storage`. The helper verifies the signed APK before publishing it. Open it from Downloads to install. Keep the same debug keystore and increment the manifest version code for updates to an installed app.

Use this helper for dependency-free Java/XML apps that do not reference a generated `R.java`. Gradle, Kotlin, and projects with dependencies use their existing build workflows. Run the helper directly in Termux with sources you trust. Spindle's Android app has no connection to the Termux shell.

The [built-in Java builder prototype](../android/builder/README.md) exercises the Termux-free path in a separate development APK.

Use `/android-apk <task>` or open **Settings → Skills → Built-in → /android-apk** for guidance on the Termux workflow, the built-in diagnostic, and existing Gradle projects. APK requests can also load the reference automatically. Spindle chooses a build route from the tools the session can actually use.

Spindle's file-editing tools write plain text. Models can use the Python sandbox to generate formats such as `.docx`, `.xlsx`, `.pptx`, and `.pdf` when the required packages are available.

A paste of at least 4,096 UTF-8 bytes or 40 lines becomes a removable file chip in the composer. Click it to review the full text. **Send** writes the text to an ordinary file in the project or scratch artifact folder. Project folder access applies to those files. The selected model receives the full text when it fits, or labeled beginning and ending excerpts. A message can contain up to eight pasted files totaling 2 MiB. The thread retains a snapshot and refers to the file by name on subsequent turns.

**Settings → Run limits → Context compaction** sets the workspace default. A model's **Advanced** settings can override it for that model, and **Conversation settings** can override it for a single thread. **Aggressive**, **Normal** and **Generous** compact at 25%, 50% and 75% of the model window. **Dynamic** is generous while a model has plenty of its usage allowance and compacts harder (down to 20%) as it nears a limit set in **Automations → Usage limits**. Without a limit it behaves like Normal. **Fine-tune** sets a custom percentage or a token ceiling. The estimate counts input, including the upcoming prompt. Spindle checks before sending a conversational or planning request and uses a 4,096-token estimate if the model's window is unknown. A local, speaker-attributed summary carries older decisions and file references alongside recent turns. **/compact** runs it manually and **/compact status** shows the active policy. The full transcript remains available.
