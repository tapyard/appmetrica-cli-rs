# API notes

Facts about the AppMetrica API seen in live probes, as they affect this CLI. No app ids, names,
event names or other response values are recorded here.

## Management, `logs status` — probed 2026-12-18

Host `https://api.appmetrica.yandex.ru`, a token with the `appmetrica:read` scope, one request per
endpoint, all through the CLI.

| Endpoint | Status | Body shape | Notes |
|---|---|---|---|
| `GET /management/v1/applications` | 200 | `{"applications":[{…}]}` | see "App objects" |
| `GET /management/v1/application/{id}` | 200 | `{"application":{…}}` | probed through `app --raw`, so only allowlisted fields were kept; their types matched the list items |
| `GET /management/v1/metadata/application/categories` | 200 | `{"data":[{"id","name","type"}]}` | `name` is localized; without `lang` the names were not English (docs: `lang=en`/`ru`) |
| `GET /management/v1/tracking/partners` | 200 | `{"partners":{"total_rows":int,"partners":[{…}]}}` | the whole list in one response (`total_rows` equalled the array length); items carry `antifraud_allowed` and `postback_url`, which the docs do not list; some postback URLs carry credential-like query parameters (`token=`), which the CLI redacts |
| `GET /v1/traffic/sources/events?appId={id}` | 200 | `{"events_info":{"events":[string],"totals":int}}` | **returns at most 20 names by default** while `totals` counts all; an undocumented `limit` parameter (`limit=1000`) returned all of them. The CLI sends `limit` (default 1000) and the footer shows `rows N of M — add --limit` when the list is cut. |
| `GET /management/v1/application/{id}/events_certs_fingerprints/android` | 200 | `{"data":{"fingerprints":[{"id","fingerprint"}]}}` | an app without fingerprints returns an empty array |
| `GET /management/v1/logsapi/status` | 200 | `{"logs_api_availability_status":string}` | no parameters; account-wide, not per app |

### App objects

- The list response carried no write credentials: `api_key128`, `import_token` and `post_api_key`
  were absent from every list item (the single-app docs show `api_key128` and `import_token`; the
  CLI drops them either way).
- Fields seen besides the CLI's allowlist: `team_id` (a string), `uid` (an integer),
  `organization_id` (an integer), `notification_email`, `metrika_counters` (an array),
  `organization_features` (an array of objects), `universal_link`, `use_universal_links`,
  `partial_export_enabled`, `reattribution_enabled`, `vendor_data` and four `*_window_seconds`
  integers. `apps`/`app` never show them.
- `label` and `label_id` (in the docs and the allowlist) were absent.
- `features` is an array of strings; `category` and `time_zone_offset` are integers;
  `gdpr_agreement_accepted` and `hide_address` are booleans; `create_date` and `permission_date`
  are strings.

### Token check

`auth status` (which requests `GET /management/v1/applications`) succeeded; with a token from
`APPMETRICA_TOKEN` it reports scope and expiry as `unknown` (the token string carries neither).
