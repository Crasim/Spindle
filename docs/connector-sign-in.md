# Connector sign-in and permissions

For one-time statement imports from YNAB or SimpleFIN Bridge, see [Finance in Spindle](finance.md).

Users connect their own account in **Settings → Connectors**. **Sign in** opens the provider in the system browser. File and email connectors start with read access. **Permissions** lets a user choose access before connecting. After sign-in, **Manage** lets them turn an action off immediately or authorize additional permissions. Spindle stores the grant in the device vault and checks the saved choices again when executing an approved action.

| Connector | User choices |
| --- | --- |
| OneDrive, Google Drive, Dropbox, Box | Browse folders and read files. Separately allow creating and updating files. Chat file transfers accept text and binary content up to 512 KiB. Updates use the item's revision to detect concurrent edits. Google Workspace document formats require a separate editor integration. |
| Gmail, Outlook | Retrieve and read incoming mail, create drafts, send messages, or organize messages in folders or labels. Each permission can be selected independently of the other groups. The send prompt shows the recipient, subject and body. Inbox retrieval happens on request. |
| GitHub | Select repositories on GitHub. Each clone, file read, push, branch, pull request or merge checks the installation's repository selection. Creating a repository or fork needs confirmation for the named destination. If the API declines creation, Spindle can open GitHub's creation form. |

## Publisher registration

When a cloud connector needs registration, **Set up** opens its provider's app creation page. On GitHub, enable **Device Flow**. A private GitHub App can be installed on its owner’s account or organization. In Spindle choose **GitHub → Use app**, enter the **Client ID** from the app’s General page and its name from the app URL, then **Save → Sign in**. This registration stays on the device. For a shared app that anyone can install, its publisher can select **Any account**. Either type can work with selected private or public repositories. Spindle rechecks when you return from setup. **Retry** also checks on demand.

Choose **Sign in** to authorize your own account. If GitHub reports that Device Flow is disabled, **General** opens the app settings where the publisher can enable it and save changes. If GitHub requires a private key before installation, the publisher generates it on GitHub and stores the downloaded file privately. Under **Manage → Choose GitHub repositories**, each user can install the app for selected repositories. Other providers need the public identifiers below in the next build.

Register Spindle once per provider so users can sign in with their own accounts. Set the public identifiers below as repository Actions variables for desktop builds and as environment variables for local releases. Keep private keys, client secrets and user credentials on the systems that issue or store them.

| Connector | Build variables | Provider configuration |
| --- | --- | --- |
| OneDrive, Outlook | `SPINDLE_ONEDRIVE_CLIENT_ID`, optionally a separate `SPINDLE_OUTLOOK_CLIENT_ID` | Microsoft Entra public client for supported account types. Register the mobile/desktop redirect `http://localhost/spindle/connect`. Enable delegated Graph permissions for Files.Read, Files.ReadWrite, Mail.Read, Mail.ReadWrite, Mail.Send and offline_access as appropriate. |
| GitHub | Automatic public discovery. A custom build can specify `SPINDLE_GITHUB_CONNECTOR_CLIENT_ID` and `SPINDLE_GITHUB_CONNECTOR_SLUG`. | Run `python tools/setup-github-connector.py` and approve the public Spindle Connector app on GitHub with **Enable Device Flow**. Configure read access to Metadata and write access to Contents and Pull requests. Use `--check` to verify the public registration. The connector verifies the app owner and allowed permissions before using its client ID. |
| Gmail | `SPINDLE_GMAIL_DESKTOP_CLIENT_ID` | Google Desktop app with the Gmail API and the gmail.readonly, gmail.compose, gmail.send and gmail.modify scopes. |
| Google Drive | `SPINDLE_GOOGLE_DRIVE_DESKTOP_CLIENT_ID` | Google Desktop app with the Drive API and drive.readonly and drive scopes. |
| Dropbox | `SPINDLE_DROPBOX_CLIENT_ID` | Scoped app key with files.metadata.read, files.content.read and files.content.write. Register the exact redirect `http://localhost:51487/spindle/connect`. |
| Box | `SPINDLE_BOX_CLIENT_ID` and `SPINDLE_BOX_BROKER_URL` | Configure a Box OAuth app for reading and writing files. Deploy `deploy/box-oauth.php` on HTTPS with PHP 8.1+, OpenSSL and cURL. Register that endpoint as the Box redirect URI and supply BOX_CLIENT_ID, BOX_CLIENT_SECRET and BOX_CALLBACK_URL in the server environment. The desktop client uses PKCE with the broker. |

Use separate Google Cloud projects for Gmail and Drive so revoking one grant leaves the other intact. Complete Google's verification for public distribution. Google browser sign-in currently supports Windows and Linux. GitHub displays a one-time device code on the connector card and opens its verification page. **Manage → Choose GitHub repositories** opens installation settings.

[Microsoft desktop registration](https://learn.microsoft.com/en-us/entra/identity-platform/scenario-desktop-app-registration) · [GitHub device flow](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-a-user-access-token-for-a-github-app) · [Google installed app OAuth](https://developers.google.com/identity/protocols/oauth2/native-app) · [Dropbox OAuth](https://developers.dropbox.com/oauth-guide) · [Box OAuth](https://developer.box.com/guides/authentication/oauth2/without-sdk/)
