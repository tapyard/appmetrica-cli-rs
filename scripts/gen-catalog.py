#!/usr/bin/env python3
"""Regenerate data/catalog.tsv and data/logs-fields.tsv from the public AppMetrica docs.

Usage: python3 scripts/gen-catalog.py [--from-dir DIR]

Standard library only. Output is sorted and byte-identical across runs of the same pages.
`--from-dir` reads previously saved pages (named after the last URL path segment + `.html`)
instead of fetching, for offline debugging.
"""

import argparse
import html.parser
import os
import re
import sys
import tempfile
import urllib.request

DOCS = "https://appmetrica.yandex.com/docs/en/"
DIM_ALL = DOCS + "mobile-api/stat/attrandmetr/dim_all"
LOGS_ENDPOINTS = DOCS + "mobile-api/logs/endpoints"
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

# Fields an investigation usually needs, per Logs table (`--fields default`). Includes the ids
# that join tables and trace one device; leaves out advertising ids and IP addresses.
DEFAULT_FIELDS = {
    "ad_revenue_events": [
        "ad_revenue_datetime", "ad_revenue", "ad_revenue_currency", "ad_revenue_type",
        "ad_revenue_network", "ad_revenue_unit_id", "ad_revenue_placement_name", "session_id",
        "appmetrica_device_id", "profile_id", "os_name", "os_version", "app_version_name",
        "app_build_number", "country_iso_code",
    ],
    "clicks": [
        "click_datetime", "click_id", "publisher_name", "tracker_name", "tracking_id",
        "os_name", "country_iso_code",
    ],
    "crashes": [
        "crash_datetime", "crash_name", "crash_group_id", "crash_id", "crash",
        "appmetrica_device_id", "profile_id", "os_name", "os_version",
        "device_manufacturer", "device_model", "app_version_name", "app_build_number",
        "country_iso_code",
    ],
    "deeplinks": [
        "deeplink_url_host", "deeplink_url_path", "deeplink_url_scheme",
        "deeplink_url_parameters", "event_datetime", "is_reengagement", "publisher_name",
        "tracker_name", "session_id", "appmetrica_device_id", "profile_id", "os_name",
        "app_version_name",
    ],
    "ecommerce_events": [
        "ecom_type", "event_datetime", "event_name", "event_json", "session_id", "appmetrica_device_id",
        "profile_id", "os_name", "app_version_name", "country_iso_code",
    ],
    "errors": [
        "error_datetime", "error_name", "error_id", "error", "appmetrica_device_id", "profile_id", "os_name", "os_version", "device_model",
        "app_version_name", "app_build_number", "country_iso_code",
    ],
    "events": [
        "event_datetime", "event_name", "event_json", "event_receive_datetime", "session_id",
        "appmetrica_device_id", "profile_id", "os_name", "os_version", "device_manufacturer",
        "device_model", "app_version_name", "app_build_number", "country_iso_code",
    ],
    "installations": [
        "install_datetime", "is_reinstallation", "is_reattribution", "publisher_name",
        "tracker_name", "click_datetime", "appmetrica_device_id", "profile_id", "os_name",
        "os_version", "device_model", "app_version_name", "country_iso_code",
    ],
    "postbacks": [
        "conversion_datetime", "event_name", "postback_url", "attempt_datetime",
        "response_code", "publisher_name", "tracker_name", "appmetrica_device_id",
        "profile_id", "os_name", "app_version_name",
    ],
    "profiles_v2": [
        "profile_id", "appmetrica_device_id", "appmetrica_first_session_date",
        "appmetrica_last_start_date", "appmetrica_sessions", "appmetrica_crashes",
        "appmetrica_errors", "os_name", "os_version", "device_model", "app_version_name",
        "country_iso_code",
    ],
    "push_tokens": [
        "token_datetime", "token", "appmetrica_device_id", "profile_id", "os_name",
        "app_version_name",
    ],
    "revenue_events": [
        "event_datetime", "event_name", "revenue_order_id", "revenue_price", "revenue_currency",
        "revenue_quantity", "revenue_product_id", "is_revenue_verified", "session_id",
        "appmetrica_device_id", "profile_id", "os_name", "app_version_name",
        "country_iso_code",
    ],
    "sessions_starts": [
        "session_start_datetime", "session_id", "appmetrica_device_id", "profile_id",
        "os_name", "os_version", "device_manufacturer", "device_model", "app_version_name",
        "app_build_number", "country_iso_code",
    ],
}
# Never in a preset, whatever the dict above says.
NEVER_DEFAULT = {"google_aid", "ios_ifa", "ios_ifv", "android_id", "windows_aid", "oaid"}
IP_FIELD = re.compile(r"(^|_)ip(v4|v6)?($|_)")

VOID = {"area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source",
        "track", "wbr"}
SKIP = {"script", "style", "svg", "button"}


class Node:
    __slots__ = ("tag", "attrs", "children", "parent")

    def __init__(self, tag, attrs, parent):
        self.tag, self.attrs, self.children, self.parent = tag, dict(attrs), [], parent


class TreeBuilder(html.parser.HTMLParser):
    """A forgiving HTML → tree parser; text is kept as `str` children."""

    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.root = self.cur = Node("#root", [], None)
        self.skip = 0

    def handle_starttag(self, tag, attrs):
        if self.skip or tag in SKIP:
            self.skip += tag not in VOID
            return
        node = Node(tag, attrs, self.cur)
        self.cur.children.append(node)
        if tag not in VOID:
            self.cur = node

    def handle_startendtag(self, tag, attrs):
        if not self.skip and tag not in SKIP:
            self.cur.children.append(Node(tag, attrs, self.cur))

    def handle_endtag(self, tag):
        if self.skip:
            self.skip -= 1
            return
        node = self.cur
        while node is not None and node.tag != tag:
            node = node.parent
        if node is not None and node.parent is not None:
            self.cur = node.parent

    def handle_data(self, data):
        if not self.skip:
            self.cur.children.append(data)


def parse(text):
    builder = TreeBuilder()
    builder.feed(text)
    builder.close()
    return builder.root


def walk(node):
    for child in node.children:
        if isinstance(child, Node):
            yield child
            yield from walk(child)


def text(node):
    if isinstance(node, str):
        return node
    return "".join(text(c) for c in node.children)


def clean(s):
    return re.sub(r"\s+", " ", s).strip()


def codes(node):
    return [clean(text(n)) for n in walk(node) if n.tag == "code"]


def fetch(url, from_dir):
    if from_dir:
        with open(os.path.join(from_dir, url.rstrip("/").rsplit("/", 1)[1] + ".html"),
                  encoding="utf-8") as f:
            return f.read()
    req = urllib.request.Request(url, headers={"User-Agent": "catalog-generator"})
    with urllib.request.urlopen(req, timeout=60) as resp:
        return resp.read().decode("utf-8")


def catalog_rows(page):
    """One row per h3 heading `ym:ns:name` under the Dimensions and Metrics h2 sections."""
    root = parse(page)
    first = next((n for n in walk(root)
                  if n.tag == "h3" and n.attrs.get("id", "").startswith("ym_")), None)
    if first is None:
        sys.exit("reference page: no `ym:` headings found")
    kind, rows, entry = None, [], None
    for child in first.parent.children:
        if isinstance(child, str):
            continue
        if child.tag == "h2":
            heading = clean(text(child)).lower()
            kind = {"dimensions": "dimension", "metrics": "metric"}.get(heading)
            entry = None
        elif child.tag == "h3" and kind:
            ident = re.sub(r"\s+", "", text(child))
            m = re.fullmatch(r"ym:([a-z0-9]+):\S+", ident)
            if not m:
                sys.exit(f"unexpected heading: {ident!r}")
            entry = {"kind": kind, "id": ident, "ns": m.group(1), "ops": [], "text": []}
            rows.append(entry)
        elif entry is not None:
            body = clean(text(child))
            if body.startswith("Operators:"):
                entry["ops"] = codes(child)
            elif body:
                entry["text"].append(body)
    return [
        (r["kind"], r["id"], r["ns"], r["text"][0] if r["text"] else "",
         " ".join(r["ops"]), " ".join(r["text"][1:]))
        for r in rows
    ]


def table_sections(page):
    """Logs endpoint sections: (table, ref_url, ordered fields, {field: description})."""
    root = parse(page)
    sections = []
    for node in walk(root):
        if node.tag == "h2":
            sections.append({"nodes": []})
        elif sections and node.parent is not None and node.parent.tag != "h2":
            sections[-1]["nodes"].append(node)
    out = []
    for sec in sections:
        table, ref, fields, desc = None, None, [], {}
        for node in sec["nodes"]:
            if node.tag == "code" and table is None:
                m = re.match(r"/logs/v1/export/([a-z0-9_]+)\.", clean(text(node)))
                if m:
                    table = m.group(1)
            elif node.tag == "a" and "/logs/ref/" in node.attrs.get("href", "") and ref is None:
                ref = DOCS + node.attrs["href"].split("en/", 1)[1].split("#")[0]
            elif node.tag == "pre" and table and not fields:
                fields = [f.strip() for f in clean(text(node)).split(",") if f.strip()]
            elif node.tag == "tr":
                cells = [c for c in node.children if isinstance(c, Node) and c.tag == "td"]
                if len(cells) == 2:
                    name = clean(text(cells[0]))
                    if name and name != "Field":
                        desc.setdefault(name, clean(text(cells[1])))
        if table:
            out.append((table, ref, fields, desc))
    return out


def field_types(page):
    """`"field": "type"` pairs from the first JSON response example of a reference page."""
    root = parse(page)
    for node in walk(root):
        if node.tag == "pre":
            pairs = re.findall(r'"([A-Za-z0-9_<> ]+)"\s*:\s*"([a-z]+)"', text(node))
            if pairs:
                return dict(pairs)
    return {}


def in_default(table, field):
    if field in NEVER_DEFAULT or IP_FIELD.search(field):
        return False
    return field in DEFAULT_FIELDS.get(table, ())


def field_name(raw):
    """`cost_model (postback_type)` → `cost_model`: the docs annotate some names."""
    return re.sub(r"\s*\(.*\)$", "", raw)


def tsv(cols):
    return "\t".join(clean(c) for c in cols) + "\n"


# Sanity floors: a docs layout change that drops sections must fail, not shrink the data.
MIN_METRICS, MIN_DIMENSIONS, MIN_NAMESPACES, MIN_LOGS_TABLES = 100, 1000, 15, 10


def build_catalog(page):
    rows = catalog_rows(page)
    ids = [r[1] for r in rows]
    if len(ids) != len(set(ids)):
        sys.exit("duplicate ids in the reference page")
    metrics = sum(r[0] == "metric" for r in rows)
    namespaces = len({r[2] for r in rows})
    if (metrics < MIN_METRICS or len(rows) - metrics < MIN_DIMENSIONS
            or namespaces < MIN_NAMESPACES):
        sys.exit(f"reference page parsed to {metrics} metrics, {len(rows) - metrics} "
                 f"dimensions, {namespaces} namespaces: layout changed?")
    rows.sort(key=lambda r: (r[0], r[2], r[1]))
    return rows


def build_logs(fetch_page):
    out = []
    for table, ref, listed, desc in table_sections(fetch_page(LOGS_ENDPOINTS)):
        # Not every section links its reference page; the page is then named after the table.
        types = {field_name(k): v for k, v in
                 field_types(fetch_page(ref or f"{DOCS}mobile-api/logs/ref/{table}")).items()}
        if not listed or not types:
            sys.exit(f"logs table {table}: field list or reference schema not found")
        desc = {field_name(k): v for k, v in desc.items()}
        fields = []
        # The comma list first, then fields only the description tables or the schema name.
        for field in [field_name(f) for f in listed] + list(desc) + list(types):
            if field not in fields:
                fields.append(field)
        unknown = set(DEFAULT_FIELDS.get(table, ())) - set(fields)
        if unknown:
            sys.exit(f"preset fields not in {table}: {sorted(unknown)}")
        out.extend((table, field, types.get(field, ""), desc.get(field, ""),
                    "1" if in_default(table, field) else "0") for field in fields)
    tables = {r[0] for r in out}
    if set(DEFAULT_FIELDS) - tables:
        sys.exit(f"preset tables missing from the docs: {sorted(set(DEFAULT_FIELDS) - tables)}")
    if len(tables) < MIN_LOGS_TABLES:
        sys.exit(f"logs endpoints page parsed to {len(tables)} tables: layout changed?")
    out.sort(key=lambda r: r[0])  # stable: fields keep their order within a table
    return out


def write_atomic(path, header, rows):
    """Writes a private temp file next to `path`, then renames it over `path`; concurrent runs
    never share a temp file, and a failed write leaves `path` untouched and no temp file."""
    fd, tmp = tempfile.mkstemp(dir=os.path.dirname(path),
                               prefix="." + os.path.basename(path) + ".", suffix=".tmp")
    try:
        with os.fdopen(fd, "w", encoding="utf-8", newline="\n") as f:
            f.write(tsv(header))
            f.writelines(tsv(r) for r in rows)
        os.chmod(tmp, os.stat(path).st_mode & 0o777 if os.path.exists(path) else 0o644)
        os.replace(tmp, path)
    except BaseException:
        if os.path.exists(tmp):
            os.unlink(tmp)
        raise


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--from-dir", help="read saved pages from this directory")
    args = ap.parse_args(argv)

    def fetch_page(url):
        return fetch(url, args.from_dir)

    # Everything is parsed and validated before either file is touched.
    rows = build_catalog(fetch_page(DIM_ALL))
    out = build_logs(fetch_page)
    data = os.path.join(ROOT, "data")
    write_atomic(os.path.join(data, "catalog.tsv"),
                 ["kind", "id", "namespace", "title", "filter_ops", "description"], rows)
    write_atomic(os.path.join(data, "logs-fields.tsv"),
                 ["table", "field", "type", "description", "in_default"], out)

    metrics = sum(r[0] == "metric" for r in rows)
    print(f"catalog: {metrics} metrics, {len(rows) - metrics} dimensions, "
          f"{len({r[2] for r in rows})} namespaces; logs: {len({r[0] for r in out})} tables, "
          f"{len(out)} fields", file=sys.stderr)


if __name__ == "__main__":
    main()
