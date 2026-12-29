//! User-initiated one-shot imports. Deliberately absent from tool schemas and model context.
use super::*;
use chrono::{DateTime, NaiveDate, Utc};
use reqwest::{Client, Request as HttpRequest, Url};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    #[default]
    Ynab,
    SimpleFin,
}
pub(crate) struct Snapshot {
    pub rows: usize,
    pub csv: Vec<u8>,
}

fn request(
    client: &Client,
    source: Source,
    credential: &str,
    since: NaiveDate,
) -> Result<HttpRequest> {
    let credential = credential.trim();
    ensure!(
        !credential.is_empty() && credential.len() < 4096,
        "Missing or oversized credential"
    );
    let builder = match source {
        Source::Ynab => {
            ensure!(
                credential
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b)),
                "Enter a YNAB personal access token"
            );
            client
                .get("https://api.ynab.com/v1/plans/last-used/transactions")
                .query(&[("since_date", since.to_string())])
                .bearer_auth(credential)
        }
        Source::SimpleFin => {
            let msg = "Enter an existing SimpleFIN Bridge HTTPS access URL, not a setup token";
            let url = Url::parse(credential).map_err(|_| anyhow::anyhow!(msg))?;
            ensure!(
                url.scheme() == "https"
                    && url.host_str() == Some("bridge.simplefin.org")
                    && url.port().is_none()
                    && url.path().trim_end_matches('/') == "/simplefin"
                    && url.query().is_none()
                    && url.fragment().is_none(),
                "{msg}"
            );
            let user = url.username();
            let pass = url.password().unwrap_or_default();
            ensure!(
                !user.is_empty() && !pass.is_empty() && !user.contains('%') && !pass.contains('%'),
                "{msg}"
            );
            client
                .get("https://bridge.simplefin.org/simplefin/accounts")
                .query(&[(
                    "start-date",
                    since.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp(),
                )])
                .basic_auth(user, Some(pass))
        }
    };
    builder
        .build()
        .map_err(|_| anyhow::anyhow!("Could not prepare financial import"))
}
fn field<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str()
        .filter(|s| !s.is_empty())
        .context("Missing required field in provider response")
}

fn normalize(source: Source, v: &Value, since: NaiveDate, plan_currency: &str) -> Result<Snapshot> {
    let mut w = csv::Writer::from_writer(vec![]);
    let mut ids = BTreeSet::new();
    let mut accounts = BTreeMap::new();
    w.write_record([
        "id", "account", "date", "amount", "currency", "status", "type",
    ])?;
    let mut append = |account: &str,
                      id: &str,
                      d: NaiveDate,
                      amount: String,
                      currency: &str,
                      status: &str,
                      kind: &str|
     -> Result<()> {
        if d < since {
            return Ok(());
        }
        ensure!(
            currency.bytes().all(|b| b.is_ascii_alphabetic()) && currency.len() == 3,
            "Unsupported currency code"
        );
        number(&amount)?;
        let key = crate::tools::hash(serde_json::to_string(&(account, id))?.as_bytes());
        ensure!(
            ids.insert(key.clone()),
            "Duplicate record in download. Import stopped"
        );
        ensure!(
            ids.len() <= 15000,
            "Too many records. Choose a shorter period"
        );
        let next = accounts.len() + 1;
        let alias = accounts
            .entry(account.to_owned())
            .or_insert_with(|| format!("account-{next}"));
        w.write_record([
            &format!("tx-{key}"),
            alias.as_str(),
            &d.to_string(),
            &amount,
            currency,
            status,
            kind,
        ])?;
        Ok(())
    };
    match source {
        Source::Ynab => {
            let transactions = v["data"]["transactions"]
                .as_array()
                .context("Missing YNAB transactions")?;
            for t in transactions {
                if t["deleted"].as_bool().context("Missing deletion status")? {
                    continue;
                }
                let raw = t["amount"].as_i64().context("Missing YNAB milliunits")?;
                let amount = format!(
                    "{}{}.{:03}",
                    if raw < 0 { "-" } else { "" },
                    raw.unsigned_abs() / 1000,
                    raw.unsigned_abs() % 1000
                );
                let status = match field(t, "cleared")? {
                    "cleared" | "reconciled" => "posted",
                    "uncleared" => "uncleared",
                    _ => bail!("Unknown YNAB status"),
                };
                let kind = if t["transfer_account_id"].is_null() {
                    "transaction"
                } else {
                    "transfer"
                };
                let currency = plan_currency;
                append(
                    field(t, "account_id")?,
                    field(t, "id")?,
                    field(t, "date")?.parse()?,
                    amount,
                    currency,
                    status,
                    kind,
                )?;
            }
        }
        Source::SimpleFin => {
            ensure!(
                v["errors"]
                    .as_array()
                    .is_some_and(|errors| errors.is_empty()),
                "Incomplete SimpleFIN response. Check the linked accounts"
            );
            for acc in v["accounts"]
                .as_array()
                .context("Missing SimpleFIN accounts")?
            {
                let currency = field(acc, "currency")?;
                for t in acc["transactions"]
                    .as_array()
                    .context("Missing account transactions")?
                {
                    let posted = t["posted"].as_i64().context("Missing posting date")?;
                    let pending = match t.get("pending") {
                        Some(value) => value.as_bool().context("Invalid pending status")?,
                        None => posted == 0,
                    };
                    let ts = if pending && posted == 0 {
                        t["transacted_at"]
                            .as_i64()
                            .context("Undated pending transaction")?
                    } else {
                        posted
                    };
                    ensure!(ts > 0, "Invalid transaction date");
                    let d = DateTime::from_timestamp(ts, 0)
                        .context("Invalid transaction date")?
                        .date_naive();
                    let amount = field(t, "amount")?.trim();
                    number(amount)?;
                    let raw = amount.strip_prefix('+').unwrap_or(amount);
                    append(
                        field(acc, "id")?,
                        field(t, "id")?,
                        d,
                        raw.into(),
                        currency,
                        if pending { "pending" } else { "posted" },
                        "transaction",
                    )?;
                }
            }
        }
    }
    Ok(Snapshot {
        rows: ids.len(),
        csv: w.into_inner()?,
    })
}

async fn json_get(client: &Client, req: HttpRequest) -> Result<Value> {
    let response = client
        .execute(req)
        .await
        .map_err(|_| anyhow::anyhow!("Could not reach the financial provider"))?;
    read_response(response).await
}

async fn read_response(mut response: reqwest::Response) -> Result<Value> {
    ensure!(
        response.status() == reqwest::StatusCode::OK,
        "Import failed (HTTP {}). Check credentials and date range",
        response.status().as_u16()
    );
    let mut bytes = vec![];
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| anyhow::anyhow!("Download interrupted"))?
    {
        ensure!(
            bytes.len() + chunk.len() <= MAX_BYTES,
            "Response too large. Choose a shorter period"
        );
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| anyhow::anyhow!("Invalid response from financial provider"))
}
pub(crate) async fn fetch(
    source: Source,
    secret: String,
    days: i64,
    plan_currency: String,
) -> Result<Snapshot> {
    ensure!((1..=30).contains(&days), "Choose a period of 1–30 days");
    let client = Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(20))
        .build()?;
    let since = Utc::now().date_naive() - chrono::Duration::days(days - 1);
    let req = request(&client, source, &secret, since)?;
    drop(secret);
    normalize(
        source,
        &json_get(&client, req).await?,
        since,
        &plan_currency,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn responses_reject_partial_redirected_malformed_and_oversized_bodies() {
        use axum::http::Response;
        for code in [206, 302, 401, 429, 503] {
            let r = Response::builder()
                .status(code)
                .body("private error")
                .unwrap();
            let err = read_response(r.into()).await.unwrap_err().to_string();
            assert!(err.contains(&code.to_string()) && !err.contains("private"));
        }
        for body in [b"invalid json".to_vec(), vec![b'x'; MAX_BYTES + 1]] {
            let r = Response::builder().body(body).unwrap();
            assert!(read_response(r.into()).await.is_err());
        }
        let r = Response::builder()
            .body(r#"{"accounts":[],"errors":[]}"#)
            .unwrap();
        let data = read_response(r.into()).await.unwrap();
        assert_eq!(
            normalize(Source::SimpleFin, &data, day(), "").unwrap().rows,
            0
        );
    }
    fn day() -> NaiveDate {
        "2026-02-01".parse().unwrap()
    }
    #[test]
    fn imports_only_authorize_fixed_get_destinations() {
        let c = Client::builder().no_proxy().build().unwrap();
        for (src, secret, host, path) in [
            (
                Source::Ynab,
                "dummy-access",
                "api.ynab.com",
                "/v1/plans/last-used/transactions",
            ),
            (
                Source::SimpleFin,
                "https://fake:dummy-access@bridge.simplefin.org/simplefin",
                "bridge.simplefin.org",
                "/simplefin/accounts",
            ),
        ] {
            let r = request(&c, src, secret, day()).unwrap();
            assert_eq!(r.method(), reqwest::Method::GET);
            assert_eq!(r.url().scheme(), "https");
            assert_eq!(r.url().host_str(), Some(host));
            assert_eq!(r.url().path(), path);
            assert!(!r.url().as_str().contains("dummy-access"));
            assert!(r.headers().contains_key(reqwest::header::AUTHORIZATION));
            assert!(r.body().is_none());
        }
        for bad in [
            "https://a:x@evil.invalid/simplefin",
            "http://a:x@bridge.simplefin.org/simplefin",
            "https://a:x@bridge.simplefin.org/simplefin?next=1",
            "https://a:x@bridge.simplefin.org:8123/simplefin",
            "setup-code",
        ] {
            assert!(request(&c, Source::SimpleFin, bad, day()).is_err());
        }
    }
    #[test]
    fn ynab_converts_milliunits_and_excludes_identifiers_and_deleted_entries() {
        let data = json!({"data":{"transactions":[{"deleted":true},{"deleted":false,"date":"2026-02-03","cleared":"cleared","amount":-12345,"account_id":"private","id":"real-id","memo":"sensitive","payee_name":"=A1"}]}});
        let s = normalize(Source::Ynab, &data, day(), "USD").unwrap();
        assert_eq!(s.rows, 1);
        let csv = String::from_utf8(s.csv).unwrap();
        assert!(csv.contains("-12.345,USD,posted"));
        for forbidden in ["real-id", "=A1", "sensitive", "private"] {
            assert!(!csv.contains(forbidden));
        }
    }
    #[test]
    fn simplefin_keeps_currency_and_rejects_partial_and_duplicate_records() {
        let tx = json!({"id":"item1","posted":day().and_hms_opt(12,0,0).unwrap().and_utc().timestamp(),"amount":"-0.50","description":"=BAD()"});
        let mut data =
            json!({"errors":[],"accounts":[{"id":"mine","currency":"CAD","transactions":[tx]}]});
        let s = normalize(Source::SimpleFin, &data, day(), "").unwrap();
        let csv = String::from_utf8(s.csv).unwrap();
        assert!(csv.contains("-0.50,CAD,posted") && !csv.contains("BAD"));
        data["errors"] = json!(["private error"]);
        let Err(err) = normalize(Source::SimpleFin, &data, day(), "") else {
            panic!()
        };
        assert!(!err.to_string().contains("private"));
        data["errors"] = json!([]);
        data["accounts"][0]["transactions"] = json!([tx, tx]);
        assert!(normalize(Source::SimpleFin, &data, day(), "").is_err());
    }
}
