"""Open the publisher's GitHub form, or check its public registration."""
import argparse
import json
import sys
import webbrowser
from pathlib import Path
from urllib.error import HTTPError, URLError
from urllib.request import Request, urlopen


SLUG = "spindle-connector"
OWNER_ID = 219873036
GENERAL = f"https://github.com/settings/apps/{SLUG}"


class PrivateApp(Exception):
    pass


def registration():
    request = Request(
        f"https://api.github.com/apps/{SLUG}",
        headers={"Accept": "application/vnd.github+json", "User-Agent": "Spindle-publisher", "Cache-Control": "no-cache"},
    )
    try:
        with urlopen(request, timeout=15) as response:
            return json.load(response)
    except HTTPError as error:
        if error.code != 404:
            raise
    page = Request(f"https://github.com/apps/{SLUG}", headers={"Accept-Language": "en", "Cache-Control": "no-cache"})
    try:
        with urlopen(page, timeout=15) as response:
            body = response.read(1024 * 1024 + 1)
            if len(body) <= 1024 * 1024 and b"Spindle Connector is a private GitHub App" in b" ".join(body.split()):
                raise PrivateApp("Spindle Connector is private. Copy the Client ID from General, enable Device Flow, and choose Settings > Connectors > GitHub > Use app in Spindle.")
    except HTTPError as error:
        if error.code == 404:
            return None
        raise
    sys.exit("GitHub lists the app but its API cannot confirm the registration yet. Try again.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="check without opening the browser")
    args = parser.parse_args()
    try:
        app = registration()
    except PrivateApp as error:
        if args.check:
            sys.exit(f"{error} {GENERAL}")
        print(error)
        if not webbrowser.open(GENERAL):
            sys.exit(f"Open {GENERAL}")
        return
    if app:
        if app["owner"]["id"] != OWNER_ID or app["slug"] != SLUG:
            sys.exit("GitHub returned an app owned by another publisher.")
        permissions = app.get("permissions", {})
        if permissions.get("metadata") != "read" or not app.get("client_id") or (
            set(permissions) - {"metadata", "contents", "pull_requests", "repository_creation"}
        ):
            sys.exit("Check the Spindle Connector app's repository permissions on GitHub.")
        print("Verified the public Spindle Connector registration and repository permissions.")
        return
    if args.check:
        sys.exit("GitHub has no public Spindle Connector registration yet.")
    print("On GitHub, use the Crasim account, check Enable Device Flow, and click Create GitHub App.")
    url = (Path(__file__).resolve().parents[1] / "assets/github-app-registration.txt").read_text().strip()
    if not webbrowser.open(url):
        sys.exit(f"Open the GitHub form in your browser: {url}")


if __name__ == "__main__":
    try:
        main()
    except (URLError, TimeoutError, ValueError) as error:
        sys.exit(f"Could not check the public GitHub registration: {error}")
