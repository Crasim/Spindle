# Publisher setup: registering Spindle with Microsoft, Google and Dropbox

This is done **once, by whoever publishes Spindle**. It is not part of signing in. Users never see it: they press **Sign in**, the provider's own sign-in page opens, they approve read access, and that's it.

Each provider wants to know which app is asking for access, so Spindle needs one registration per provider. Spindle ships with placeholders (`assets/connector-apps.json`). Until they are replaced, the provider's sign-in page refuses the request, and Spindle says the publisher setup isn't done.

Where to put the values:

- **On one device:** Settings › Connectors › **Publisher setup**.
- **In a build:** edit `assets/connector-apps.json`. Build-time environment variables also work and take priority:
  - `SPINDLE_ONEDRIVE_CLIENT_ID`
  - `SPINDLE_OUTLOOK_CLIENT_ID`
  - `SPINDLE_GOOGLE_DRIVE_DESKTOP_CLIENT_ID`
  - `SPINDLE_GMAIL_DESKTOP_CLIENT_ID`
  - `SPINDLE_GOOGLE_DESKTOP_CLIENT_SECRET`
  - `SPINDLE_DROPBOX_CLIENT_ID`

None of these values are passwords. Desktop apps use PKCE, so the client ID is public by design. Google's desktop "client secret" is also not treated as confidential by Google.

## Microsoft (OneDrive and Outlook)

One registration covers both.

1. **Get a directory.** Since June 2024, Microsoft no longer lets a personal account register apps on its own; every app must live in a directory (tenant). Create one by signing up for a free Azure account, which may ask for a card to verify your identity, or through the Microsoft 365 Developer Program. That is the "ability to create applications outside of a directory has been deprecated" error.
2. **Register the app.** In the Microsoft Entra admin center, go to App registrations › **New registration**.
   - Name: `Spindle`.
   - Supported account types: **Accounts in any organizational directory and personal Microsoft accounts**. This is what lets your personal OneDrive and Outlook.com sign in. It can't easily be changed later.
   - Redirect URI: platform **Public client/native (mobile & desktop)**, URI `http://localhost`. Spindle picks a free port each time, and Microsoft accepts any port on localhost.
3. **Add permissions.** Under API permissions › Microsoft Graph › **Delegated**:
   - `Files.Read` and `Mail.Read`, plus `offline_access`;
   - optionally `Files.ReadWrite`, `Mail.ReadWrite` and `Mail.Send`, if you allow editing or sending in Spindle.

   Users approve these themselves on the sign-in page, so no admin consent is needed for personal accounts.
4. **Copy the ID.** Copy the **Application (client) ID** into Publisher setup › Microsoft.

## Google (Gmail and Google Drive)

One project and one client cover both.

1. **Create a project.** In Google Cloud console, create a project (for example `Spindle`). Under APIs & Services, **enable the Gmail API and the Google Drive API**.
2. **Branding.** Under Google Auth Platform › **Branding**, set app name `Spindle` and your support email.
3. **Audience.** Under **Audience**, choose **External**. Internal only exists for Google Workspace organizations.
   - **Testing** (the starting status) does *not* open Spindle to the internet. Only the **test users you list** can sign in, up to 100. Add your own Google account.
   - In Testing, Google ends each sign-in after **7 days**, so you sign in again weekly.
   - Publishing to production removes that limit. However, Gmail and full Drive read access are restricted scopes, so production needs Google's verification.
   - For one person or a small group, staying in Testing is the simple choice.
4. **Data Access.** Add the scopes Spindle asks for:
   - `.../auth/drive.readonly` and `.../auth/gmail.readonly`;
   - optionally `.../auth/drive`, `gmail.compose`, `gmail.send` and `gmail.modify`, if you allow them.
5. **Clients.** Under **Clients** › Create client › Application type **Desktop app**. Copy the **Client ID** and **Client secret** into Publisher setup › Google. Desktop clients accept Spindle's `http://127.0.0.1:<port>` callback without listing it.

Google sign-in runs on Windows and Linux. Android needs a separate Android client and is not wired up yet.

## Dropbox

1. **Create the app.** In the Dropbox App Console, choose **Create app**.
   1. Choose an API: **Scoped access**.
   2. Type of access: **Full Dropbox**, to read your existing files. App folder would limit Spindle to its own folder.
   3. Name: something unique, such as `Spindle-<yourname>`.
2. **Permissions tab.** Tick:
   - `files.metadata.read` and `files.content.read`;
   - `files.content.write`, only if you allow editing.

   Press **Submit**.
3. **Settings tab.**
   - **Redirect URIs:** add `http://localhost:51487/spindle/connect`.
   - **Allow public clients (Implicit Grant & PKCE):** Allow.
   - **Development users:** "Only you" is enough for yourself. **Enable additional users** lets up to 500 accounts connect. Production approval is only needed beyond that, or two weeks after 50 users.
4. **Copy the key.** Copy the **App key** into Publisher setup › Dropbox. No app secret is needed.

## Afterwards

Press **Sign in** on the connector. The provider's page asks the user to approve what Spindle reads. Nothing else is needed per user.
