# Finance in Spindle

For a local trial, put a copy of a transaction export in the chat folder and try this request.

> Total the posted amounts in transactions.csv by category. Count each id once. Show the difference from 152.35. Flag conflicting duplicates. Save a detail CSV without totals and check the saved file.

The assistant can call `finance` from ordinary chat or a files-only evaluation. Its calculations run locally and use the existing file-read permission boundary. The assistant still sees tool results and any file content it requests. Use an appropriate provider for sensitive data.

## Bring in a statement

Under **Settings → Connectors → Financial data · read only**, select a provider and **Fetch transactions**. Choose the last 7, 14 or 30 calendar days starting at midnight UTC. Review the transaction count, then **Save CSV** or **Discard**. Select the saved file yourself if you want to share it with a model.

* **YNAB** uses the last-used plan. Enter its three-letter currency code and a personal access token. Spindle preserves milliunits and distinguishes uncleared transactions, transfers and deleted entries. Deleted entries stay out of the CSV. Currency comes from your entry. See the [YNAB API](https://api.ynab.com/) and [transaction schema](https://github.com/ynab/ynab-sdk-python/blob/main/open_api_spec.yaml).
* **SimpleFIN Bridge** requires an existing Bridge access URL. Use the access URL directly, without a setup token. The import covers linked accounts. Account errors stop the import to avoid a misleading partial ledger. See the [SimpleFIN protocol](https://www.simplefin.org/protocol-v1.html).

These imports are initiated by the user. The model has no tool for credentials, transfers, approval, payments or refreshing an account. The importer makes a GET to a fixed HTTPS destination, declines redirects and omits payees, account names, notes and raw identifiers. It uses transaction fingerprints and snapshot-local account labels. A CSV still contains sensitive amounts and dates. Keep it outside synced folders until you choose to share it. Credentials aren't saved in Spindle settings. A personal token may have broader rights at the provider.

## Calculation and validation

| Operation | Input | Behavior |
| --- | --- | --- |
| `sum`, `subtract` | `values` as decimal strings | Accumulate up to 4,096 operands. Subtract takes the first value minus the remaining values. |
| `multiply`, `divide`, `percent` | Two decimal strings | Percent computes the first value as a percentage of the second. Division by zero and overflow return an error. |
| `validate` | Workspace `path`, optional XLSX `sheet` | Checks headers, row structure, repeated IDs and possible spreadsheet errors. |
| `total` | Workspace `path`, `column` | Optional `filter` matches exact column values before deduplication by `unique`. Conflicting duplicate IDs and mixed currencies in a currency column stop the calculation. Use `group_by` for subtotals. |

Numeric tools accept up to 18 digits before the decimal point and six after it. They round once to two places, with half-cent ties away from zero. Group and grand totals round independently. An optional `expected` amount in whole cents returns the signed difference. These calculations assume cent-based units. They don't convert currencies or implement tax rules.

```json
{"name":"finance","args":{"operation":"total","path":"transactions.csv","column":"amount","filter":{"status":"posted","currency":"USD"},"unique":"id","group_by":"account","expected":"152.35"}}
```

Use CSV, TSV or values-only XLSX under 2 MiB, with at most 120,000 cells. For workbooks use a rectangular table starting at A1 on each sheet. Name the worksheet for totals when there is more than one. Export values from a trusted spreadsheet application if the workbook contains formulas. Spindle does not run macros or calculate formulas.

## What gets checked automatically

During a local finance chat, Spindle checks small, complete CSV and TSV tables from ordinary file reads, writes, patches and files saved directly from replies. Paged reads count once all pages of the same revision have been read. Spindle keeps up to 16 tables of up to 96 KiB each for the current run, folder and model. It does not silently open other files. A worksheet read validates workbook structure. Spreadsheet calculations are available through `finance`.

For recognized delimited inputs, Spindle masks simple identifiers found in `account_token` or `bank_token` columns in the saved assistant reply. This is a display safeguard. It does not sanitize tool arguments, files created by tools, live streaming previews, model input or diagnostic logs. It can miss reformatted or partial identifiers. Remove sensitive fields before sharing real exports.

Spindle compares recognized input and output columns independently of model arithmetic.

| Source records | Checks |
| --- | --- |
| Posted ledger with ID, date, type, category and signed amount | Monthly spending, refunds, neutral transfers, duplicate IDs, category budgets and surplus |
| Invoices and posted events with one cutoff date | Open balances, credit notes, reversals, aging, overpayments and unallocated receipts |
| Weekly confirmed cash events and forecasts | Base inflows and outflows, rolling balances, reserve gaps and summary consistency |
| Payment batch and vendor register | Duplicate invoice keys, changed accounts, decision and flag consistency, signed decision totals |

If a discrepancy remains when the assistant tries to finish, Spindle can request one correction within the run's existing limits. Unrecognized layouts get structural checks only. The checks cannot establish that a whole source export is complete, infer every user rule, or authorize payments. Review exceptions before relying on any output.
