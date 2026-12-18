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
