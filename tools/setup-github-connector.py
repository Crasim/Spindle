"""Open the publisher's GitHub form, or check its public registration."""
import argparse
import json
import sys
import webbrowser
from urllib.error import HTTPError, URLError
from urllib.parse import urlencode
from urllib.request import Request, urlopen


SLUG = "spindle-connector"
OWNER_ID = 219873036


def registration():
    request = Request(
        f"https://api.github.com/apps/{SLUG}",
        headers={"Accept": "application/vnd.github+json", "User-Agent": "Spindle-publisher"},
    )
    try:
        with urlopen(request, timeout=15) as response:
            return json.load(response)
    except HTTPError as error:
        if error.code == 404:
            return None
        raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="check without opening the browser")
    args = parser.parse_args()
    app = registration()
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
    query = urlencode({
        "name": "Spindle Connector",
        "url": "https://github.com/Crasim/Spindle",
        "description": "Build and maintain the repositories you choose in Spindle.",
        "public": "true",
        "webhook_active": "false",
        "metadata": "read",
        "contents": "write",
        "pull_requests": "write",
        "repository_creation": "write",
    })
    print("On GitHub, use the Crasim account, check Enable Device Flow, and click Create GitHub App.")
    url = f"https://github.com/settings/apps/new?{query}"
    if not webbrowser.open(url):
        sys.exit(f"Open the GitHub form in your browser: {url}")


if __name__ == "__main__":
    try:
        main()
    except (URLError, TimeoutError, ValueError) as error:
        sys.exit(f"Could not check the public GitHub registration: {error}")
