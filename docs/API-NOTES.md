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

## Reporting — probed 2026-12-19

Host `https://api.appmetrica.yandex.ru`, a token with the `appmetrica:read` scope, all GET.

- **Probes 2 and 3 (bounded):** one day (`2026-12-17`); the id checks with `limit=1`
  (`/stat/v1/data`), the `time_intervals` check as two bytime requests with `top_keys=1`
  (`group=day` and `group=hour`).
- **Additional checks, beyond those bounds:** two one-day `limit=20` requests saved as shape
  samples (`/data`, `/drilldown`); two two-day bytime requests with `top_keys` 2 and 3, to see
  what `total_rows` counts; and a seven-day comparison of four queries against a second,
  independent client, plus one helper report and one raw bytime body for a failure it exposed.
- **Count:** the probe runner recorded 182 attempts: 146 calls, plus 3 extra for each of the 12
  calls that failed with HTTP 503 after the CLI's retries. A call whose retries then succeeded
  is counted once, so the real number of HTTP requests can be slightly higher.

### Response shapes

| Endpoint | Top-level fields seen | Rows |
|---|---|---|
| `GET /stat/v1/data` | `query`, `data`, `total_rows`, `total_rows_rounded`, `sampled`, `sample_share`, `sample_size`, `sample_space`, `data_lag`, `totals`, `min`, `max`, `contains_sensitive_data` | `{"dimensions":[{…}],"metrics":[number]}` |
| `GET /stat/v1/data/drilldown` | same as `/data` | `{"dimension":{…},"expand":bool,"metrics":[number]}` |
| `GET /stat/v1/data/bytime` | as `/data` without `min`/`max`, plus `time_intervals` and `totals_collapsed` (bool); `totals` is `number[][]` (metric → interval) | `{"dimensions":[{…}],"metrics":[[number]]}` (metric → interval) |

- **`time_intervals` is present** for `group=day`, `hour`, `week` and `month`: an array of
  `[start, end]` string pairs, one per interval, in the same order as each series' values. Day:
  `["YYYY-MM-DD","YYYY-MM-DD"]`; hour: `["YYYY-MM-DD HH:00:00","YYYY-MM-DD HH:59:59"]`; week
  and month: plain `YYYY-MM-DD` pairs, where a partial last period ends at `date2` (a week pair
  ending mid-week, a month pair ending mid-month). Week and month come from a separate check
  of 2 requests (one app, `top_keys=1`), in which `total_rows` also equalled the number of
  intervals. The CLI labels the time axis from the interval starts only (the
  computed-from-dates path was removed) and accepts only these two start forms; a body without
  `time_intervals`, or with another start form, is an unexpected response (exit 7).
- **bytime `total_rows` counts time intervals, not series:** 1 series over 1 day → 1, 1 series
  over 24 hours → 24, 2 and 3 series over 2 days → 2, and the interval count for week and
  month as well. The number of series left out by
  `top_keys` is therefore not in the body, and `top_keys` is not echoed in `query`. The CLI
  checks an exact (not rounded) `total_rows` against the number of intervals instead, and warns
  `series N — the top N, more may exist` when as many series came back as `--top` asked for
  (default 7; the reference gives no maximum and the CLI takes at most 30, untested live).
- **bytime splits by the first dimension only:** with two dimensions requested, every series
  carried one dimension object (the first dimension's value) while `query.dimensions` echoed
  both, in the requested order. The CLI accepts exactly this fallback (first dimension only, echo
  in the requested order) or the full split, renders it and says so in the footer
  (`split by <dim> only: the API returned 1 of 2 dimensions`, kept under `-q`); any other width
  or a different echo is an unexpected response (exit 7).
- Dimension objects: free-text dimensions (`eventLabel`, `paramsLevel1`) came as
  `{"name":string,"comment":null}` with no `id`; enumerations (`operatingSystemInfo`) as
  `{"id":string,"name":string}`. Drilldown accepted the `name` in `parent_id` for a dimension
  without `id`, as the reference says; the CLI's `id` column shows `id`, else `name`.
- `query` echoes `ids`, `dimensions`, `metrics`, `sort`, `date1`, `date2` (resolved dates),
  `limit`/`offset` (not for bytime), `group`, and about twenty settings with their defaults
  (`currency`, `quantile`, `inactivity_window`, `event_attribution`, …; bytime adds
  `auto_group_type`). Unsent `filters`/`timezone` were absent.
- In the four saved sample bodies (`/data`, `/drilldown`, bytime by day and by hour, sent
  without `accuracy`) `total_rows_rounded` was `false`, `sampled` was `false` with
  `sample_share` 1, and `data_lag` was 0; the four comparison queries (with `accuracy=full`)
  were not sampled either. The id-check bodies were not kept, so this says nothing about them.
- Errors: HTTP 400 with the message in Russian when no `lang` is sent, the code inside the text,
  e.g. `Неверно указана метрика, значение: ym:ce:events, код ошибки: 4002`.

### Ids (probe 2)

| Group | Checked | Worked | Notes |
|---|---|---|---|
| Typical ids (`ym:ce:allEvents`, `users`, `devices`; `ym:cr:crashes`, `crashDevices`; `ym:ge:users`; `ce` dimensions `eventLabel`, `appVersionDetails`, `buildNumber`, `paramsLevel1`, `paramsLevel2`, `operatingSystemInfo`) | 12 | 12 | |
| `data/catalog-extras.tsv` (`ym:cr:crashGroupName`, `appVersionAndOS`, `operatingSystemVersion`, `ym:cr:users`) | 4 | 4 | absent from the reference; stamped verified |
| `cr2` metrics | 8 | 8 | crash-free shares (`crashesFreeDevicesPercentage`, `crashesFreeSessionsPercentage`) included |
| `cr2` dimensions | 97 | 94 | the 3 failures are templated ids sent without their parameter: `customCounterAttribute<profile_attribute_id>` and `customNumberAttribute<profile_attribute_id>` → HTTP 503 on every attempt; `profileUrlParameter<url_parameter_key>` → 400 `Parameter url_parameter_key not provided` |
| `ce`, `cr`, `ge`, `u` metrics (rest of the catalog) | 15 | 15 | |
| `ce`, `cr`, `ge`, `u` dimensions (rest of the catalog, templated ids skipped) | 325 | 324 | `ym:u:sessionType` → HTTP 503 on every attempt, alone and in a batch; 21 templated ids (`…<param>`) not checked |

No documented non-templated id was rejected with 4001/4002. Ids were batched (up to 6–10 per
request) and a failing batch was split until each failure was isolated. Templated ids sent
literally behave unevenly: in `cr2`, `customBoolAttribute<profile_attribute_id>` and
`customStringAttribute<profile_attribute_id>` were accepted, the two above failed with HTTP 503
(retried by the CLI), and the URL-parameter one with 400.

## Endpoint inventory (from the docs, 2026-12-19)

Data Stream and Push facts from the reference pages
(`https://appmetrica.yandex.com/docs/en/mobile-api/datastream/…`, `…/push/…`), plus one TLS and
no-token probe per host (no `Authorization` header sent). The full endpoint list is the README's
"API coverage" table.

### Hosts and TLS

Probed with the release TLS stack (ureq 3, rustls 0.23 with ring, webpki roots), no token:

| Host | Handshake | Notes |
|---|---|---|
| `push.api.appmetrica.yandex.net` | OK | the only Push host the docs name; no token → 401 JSON `{"errors":[{"error_type":"unauthorized",…}],"code":401,…}` |
| `push.api.appmetrica.yandex.com`, `push.api.appmetrica.yandex.ru` | fail | certificate valid only for `push.api.appmetrica.yandex.net` |
| `api.appmetrica.yandex.net` | fail | the name printed on the Reporting reference pages; the certificate covers `api.appmetrica.yandex.ru`, `.com`, `.by` (and `appmetrika` spellings), not `.net` |
| `api.appmetrica.yandex.ru`, `.com` | OK | Data Stream paths are served here; the docs print `.com` |

Without a token, the Data Stream paths (`/datastream/v1/application/{id}/status`, `…/data`,
`/management/v1/application/{id}/datastream/settings`) answer **403 with an HTML body**, while
other management paths answer 401 with JSON. An unknown `/datastream/v1/…` path answers 404 JSON
`No endpoint GET …`. With a token, the status for "no Data Stream" or "no rights" was not checked.

### Data Stream (API host)

| Endpoint | Params | Response |
|---|---|---|
| `GET /datastream/v1/application/{id}/status` | — | `{"status":{"streams":[{"data_type":string,"stream_windows":[{"stream_window_timestamp":int,"export_schema_id":int,"payload_bytes":int,"event_count":int,"update_timestamp":int}]}],"export_fields":[{"export_schema_id":int,"field_names":[string]}]}}` |
| `GET /datastream/v1/application/{id}/data` | `data_type` and `stream_window_timestamp` (unix seconds, from `status`), both required | the file of one window, in the format set in the settings (`csv` or `json`) |
| `GET /management/v1/application/{id}/datastream/settings` | — | `{"settings":{"ui_checkbox_enabled":bool,"export_fields":[{"data_type","enabled":bool,"export_format":"csv"\|"json","fields":[…],"include_events":[…],"exclude_events":[…],"event_attribution"}]}}` (`event_attribution` only for `attributed_event`) |

- `data_type`: `event`, `installation`, `session_start`, `session_end`, `push_token`, `crash`,
  `error`, `click`, `revenue`, `ecommerce`, `ad_revenue`, `attributed_event`, `deeplink`.
- `/data` statuses per the docs: 404 = no data for that window (the timestamp is not in the
  `status` response); 400 = the monthly event limit is used up (the limits page); 500 = server
  error, a repeat will not help; 503 = a repeat may help.
- Windows are 5 minutes; files are kept 7 days; the last two windows still grow (the docs advise a
  10-minute delay; `update_timestamp` shows changes). At most 10 parallel downloads and 50,000
  requests per day. `Accept-Encoding: gzip` is recommended.
- Data Stream must be enabled for the organization and configured per app (`ui_checkbox_enabled`
  in the settings); historical data before that is not available.

### Push (`https://push.api.appmetrica.yandex.net`)

| Endpoint | Params | Response |
|---|---|---|
| `GET /push/v1/management/groups` | `app_id` (required; not `application_id`) | `{"groups":[{"id":int,"app_id":int,"name":string,"send_rate":int}]}` |
| `GET /push/v1/management/group/{groupId}` | — | `{"group":{"id","app_id","name","send_rate"}}` |
| `GET /push/v1/status/{transferId}` | — | `{"transfer":{"id":int,"group_id":int,"status":string,"errors":[string],"tag":string,"creation_date":string}}` |
| `GET /push/v1/status/{groupId}/{clientTransferId}` | — | as above plus `"client_transfer_id"` |

- `transfer.status`: `failed` (reason in `errors`, present only then), `in_progress`, `pending`, `sent`.
  `creation_date` is ISO 8601 with an offset.
- The docs ask for a token with the `appmetrica:read` and `appmetrica:write` scopes; the
  2026-12-19 probe below shows the Push reads work with `appmetrica:read` alone.

## Logs, Data Stream, Push — probed 2026-12-19

Release build, token scope `appmetrica:read`, absolute past windows, one export at a time.
Requests: probe 1 — 27, probe 4 — 1, probe 5 — 5, real-shape samples — 20; 53 in total
(Lead checks: 15 requests; phase total 68), counted per HTTP request including polls. The token was found 0 times in every captured
stdout, stderr and export file.

### Logs exports

- 202 bodies are `text/plain`: `Your query is added to the queue.`, `Wait for result. Progress
  is 0%.`, and with a `Cache-Control` that rejects the existing file `Your query is moved to the
  end of the queue due to provided Cache-Control restriction.` A ready file is 200 with
  `Content-Type: text/csv` and `Transfer-Encoding: chunked` (no `Content-Length`).
- `Cache-Control: max-age=600` on a file built a few minutes earlier → 200, the same bytes.
  `max-age=30` on the same file → 202 (rebuild). A request with no `Cache-Control` sent right
  after → 202 as well: while a rebuild runs, identical requests do not get the older file.
  Applied: the CLI keeps `max-age` and computes it from the window end (see `cache_control`).
- `Cache-Control: no-cache` on a window with a ready file → 202 (`…moved to the end of the
  queue…`, a rebuild); a request with no header right after → 202 (`Wait for result…`), not
  the older file. So `--fresh` does force a new file.
- During a rebuild, `max-age` polls wait for it: `max-age=30` → 202 `…moved to the end of the
  queue due to provided Cache-Control restriction.`; 5 s later `max-age=35` → 202 `Wait for
  result. Progress is 53%` (no second re-queue).
- The same request again after exit 6 resumed the server job (the re-run finished in seconds).
- `Shards-Unavailable` was absent on every 200 (without `skip_unavailable_shards`); the summary
  then says `none`.
- Two `--where` filters on one window returned exactly the rows of a local AND filter of the
  unfiltered export of that window. Applied: the "not verified to combine" warning is removed.
- Unknown field → 400 `Undefined parameter: <field> in fields`; the CLI's nearest-field hint
  parses it.
- `push_tokens` without `date_since`/`date_until` → 400 `Query uses too old since_date`; with
  them → 202. The reference page lists no dates. Applied: `--from` is required for every table.
- CSV: a header line, LF line ends, RFC 4180 quoting (quotes doubled inside quoted cells). JSON:
  `{"data":[{…},…]}` with one row object per line.
- `Accept: application/json` on a `.csv` export → 200 `text/csv` as with `Accept: */*`; the
  CLI sends `*/*`.
- `os_name` values are lowercase (`ios`, `android`), in `events` and `crashes`.
- Row counts: the hourly `ym:ce:allEvents` of a window equalled the rows of its `events` export.
- `crashes`: Reporting `ym:cr:crashGroup` rows carry `id` (a 19-digit number as text) and
  `name`; the Logs `crash_group_id` equals that `id` (every probed group found its samples).
  `crash_name` can be empty in Logs, so the id is the join key. A `crash` cell holds every
  thread of the report: a one-day crash export of a few dozen rows was several MB, hence the
  trim to the crashing thread.
- Real samples (default fields, `limit` 200, one day) keep these column kinds: ids and build
  numbers are integers (`app_build_number` too, though the reference leaves its type blank),
  `…_datetime` is `YYYY-MM-DD HH:MM:SS`, `os_version` mixes `17`, `17.4` and `17.4.1`,
  `profile_id` is often empty.
- `logs queue` with no running export → 200 `[]`.
- Unverified: whether the server measures a file's age from the start or the end of its build.
  If from the start, a build longer than 10 minutes under `max-age=600` (rolling windows) would
  be re-queued on the next poll.

### Data Stream and Push (an app without Data Stream or push groups)

- `stream status` → 200 `{"status":{"streams":[],"export_fields":[]}}`; `stream settings` →
  200 with `enabled: false`. So "Data Stream off" is not a 403/404 for this token: the CLI's
  empty-table note ("Data Stream may be off") is the path users see.
- `push groups` (push host) → 200 `{"groups":[]}`: Push reads work with `appmetrica:read`.
  `push status` was not probed (no transfer id exists without sending a push).

## Probe 6 — `auth login` (2026-12-19)

No AppMetrica request; Yandex OAuth only, without signing in.

- An anonymous `GET https://oauth.yandex.ru/authorize?response_type=…&client_id=…` redirects to
  the Yandex Passport sign-in page for any client id. Whether a client id grants
  `appmetrica:read` without a secret can therefore be checked only by signing in and consenting
  on a real account, which was not done.
- So 0.1.0 embeds no OAuth client and has no interactive login. `auth login` sends no request
  and prints the manual steps: create your own OAuth app at `https://oauth.yandex.ru/client/new`
  with the `appmetrica:read` permission and the redirect URI
  `https://oauth.yandex.ru/verification_code`, open
  `https://oauth.yandex.ru/authorize?response_type=token&client_id=<your client id>`, copy the
  token, then `auth set` (stdin) or `APPMETRICA_TOKEN`.
