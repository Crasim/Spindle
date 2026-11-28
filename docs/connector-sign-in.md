# Register Spindle for connector sign-in

Spindle opens the service's consent page in the system browser. Account credentials stay in the device vault. The release build needs public client identifiers from app registrations owned by the Spindle publisher.

## Configure the build

Set the variables below in the release repository's Actions variables. Use the same environment variable names for local Cargo and Android builds. Publish the client identifiers issued for Spindle. Keep developer console access, signing keys, client secrets, and user credentials outside the repository and binaries.

| Connector | Build variables | App registration |
| --- | --- | --- |
| OneDrive | `SPINDLE_ONEDRIVE_CLIENT_ID` | Microsoft Entra public client for the supported Microsoft account types. Register `http://localhost/spindle/connect` as a mobile and desktop redirect and configure delegated Microsoft Graph `Files.Read`. |
| GitHub | `SPINDLE_GITHUB_CONNECTOR_CLIENT_ID`, `SPINDLE_GITHUB_CONNECTOR_SLUG` | Installable GitHub App with device flow enabled, expiring user tokens, and read-only repository Metadata. The slug gives users a link to choose which repositories to share. |
| Gmail | `SPINDLE_GMAIL_DESKTOP_CLIENT_ID` | Google Desktop app OAuth client with the Gmail API and `gmail.readonly` configured. |
| Google Drive | `SPINDLE_GOOGLE_DRIVE_DESKTOP_CLIENT_ID` | Google Desktop app OAuth client with the Drive API and `drive.metadata.readonly` configured. |
| Dropbox | `SPINDLE_DROPBOX_CLIENT_ID` | Scoped Dropbox app key with `files.metadata.read` and the exact redirect `http://localhost:51487/spindle/connect`. |

Use separate Google Cloud projects for Gmail and Drive so disconnecting one does not revoke the other's grant. Complete Google's review for the requested scopes before making Google sign-in available to the public. The desktop build uses Google's loopback redirect. Google sign-in on Android requires a separate mobile authorization integration.

When a build needs a registration, the connector's Details panel explains the publisher setup and provides the available update controls. Previous connections can still be used or disconnected. After registering accounts, test consent, denial, cancellation, reconnection, and a connector lookup with a dedicated test account before publishing.

[Microsoft desktop client registration](https://learn.microsoft.com/en-us/entra/identity-platform/scenario-desktop-app-registration) · [GitHub App device flow](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-a-user-access-token-for-a-github-app) · [Google installed app OAuth](https://developers.google.com/identity/protocols/oauth2/native-app) · [Dropbox OAuth guide](https://developers.dropbox.com/oauth-guide)
