"""Tests for gen-catalog.py on small synthetic pages (no network).

Run: python3 -B -m unittest discover -s scripts -p 'test_*.py'
"""

import importlib.util
import os
import tempfile
import unittest
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("gen_catalog", os.path.join(HERE, "gen-catalog.py"))
gen = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gen)

DIM_ALL = """<html><body><div>
<h1>List of dimensions and metrics</h1>
<h2 id="dimensions">Dimensions</h2>
<h3 id="ym_ce_eventLabel"><code>ym:ce:eventLabel</code></h3>
<p>Client event name</p>
<p>Operators: <code>==</code>, <code>=@</code></p>
<h2 id="metrics">Metrics</h2>
<h3 id="ym_ce_allEvents"><code>ym:ce:allEvents</code></h3>
<p>Number of events</p>
</div></body></html>"""

ENDPOINTS = """<html><body><div>
<h2>Events</h2>
<pre><code>/logs/v1/export/events.{csv | json}</code></pre>
<p>See <a href="en/mobile-api/logs/ref/events">in the reference</a>.</p>
<pre><code>event_name,cost_model (postback_type),google_aid</code></pre>
<table><tbody>
<tr><td><p>Field</p></td><td><p>Description</p></td></tr>
<tr><td><p><code>event_name</code></p></td><td><p>Name of the event.</p></td></tr>
<tr><td><p><code>device_type</code></p></td><td><p>Device type.</p></td></tr>
</tbody></table>
</div></body></html>"""

REF_EVENTS = """<html><body><h1>Events</h1>
<pre><code>{"data": [{"event_name": "string", "cost_model": "string", "os_name": "string",
"google_aid": "string"}]}</code></pre></body></html>"""


class GeneratorTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.pages = os.path.join(self.tmp.name, "pages")
        root = os.path.join(self.tmp.name, "repo")
        os.makedirs(self.pages)
        os.makedirs(os.path.join(root, "data"))
        self.outputs = [os.path.join(root, "data", n) for n in ("catalog.tsv", "logs-fields.tsv")]
        for path in self.outputs:
            with open(path, "w") as f:
                f.write("previous\n")
        for patch in (
            mock.patch.object(gen, "ROOT", root),
            mock.patch.object(gen, "DEFAULT_FIELDS", {"events": ["event_name", "google_aid"]}),
            mock.patch.multiple(gen, MIN_METRICS=1, MIN_DIMENSIONS=1, MIN_NAMESPACES=1,
                                MIN_LOGS_TABLES=1),
        ):
            patch.start()
            self.addCleanup(patch.stop)

    def write_pages(self, dim_all=DIM_ALL, endpoints=ENDPOINTS, ref=REF_EVENTS):
        for name, body in (("dim_all", dim_all), ("endpoints", endpoints), ("events", ref)):
            with open(os.path.join(self.pages, name + ".html"), "w") as f:
                f.write(body)

    def read(self, i):
        with open(self.outputs[i]) as f:
            return f.read()

    def assert_fails_unchanged(self):
        with self.assertRaises(SystemExit) as cm:
            gen.main(["--from-dir", self.pages])
        self.assertNotIn(cm.exception.code, (None, 0))
        self.assertEqual([self.read(0), self.read(1)], ["previous\n", "previous\n"])

    def test_good_pages_write_both_files(self):
        self.write_pages()
        gen.main(["--from-dir", self.pages])
        self.assertEqual(self.read(0).splitlines()[1:], [
            "dimension\tym:ce:eventLabel\tce\tClient event name\t== =@\t",
            "metric\tym:ce:allEvents\tce\tNumber of events\t\t",
        ])
        # List order first, then description-only and schema-only fields; annotation dropped;
        # advertising ids never in the preset.
        self.assertEqual(self.read(1).splitlines()[1:], [
            "events\tevent_name\tstring\tName of the event.\t1",
            "events\tcost_model\tstring\t\t0",
            "events\tgoogle_aid\tstring\t\t0",
            "events\tdevice_type\t\tDevice type.\t0",
            "events\tos_name\tstring\t\t0",
        ])
        self.assertEqual(sorted(os.listdir(os.path.dirname(self.outputs[0]))),
                         ["catalog.tsv", "logs-fields.tsv"])

    def test_write_uses_a_private_temp_file_and_cleans_up(self):
        path = self.outputs[0]
        staged = []
        real_replace = os.replace

        def spy(src, dst):
            staged.append(src)
            real_replace(src, dst)

        with mock.patch.object(gen.os, "replace", spy):
            gen.write_atomic(path, ["h"], [["a"]])
            gen.write_atomic(path, ["h"], [["b"]])
        self.assertEqual(len(set(staged)), 2)
        self.assertTrue(all(os.path.dirname(t) == os.path.dirname(path) for t in staged))
        with open(path) as f:
            self.assertEqual(f.read(), "h\nb\n")

        def broken_rows():
            yield ["c"]
            raise OSError("disk full")

        with self.assertRaises(OSError):
            gen.write_atomic(path, ["h"], broken_rows())
        with open(path) as f:
            self.assertEqual(f.read(), "h\nb\n")
        self.assertEqual(sorted(os.listdir(os.path.dirname(path))),
                         ["catalog.tsv", "logs-fields.tsv"])

    def test_renamed_metrics_heading_fails(self):
        self.write_pages(dim_all=DIM_ALL.replace(">Metrics<", ">Reporting metrics<"))
        self.assert_fails_unchanged()

    def test_no_headings_fails(self):
        self.write_pages(dim_all="<html><body><p>moved</p></body></html>")
        self.assert_fails_unchanged()

    def test_missing_schema_fails(self):
        self.write_pages(ref="<html><body><p>no example</p></body></html>")
        self.assert_fails_unchanged()

    def test_missing_logs_table_fails(self):
        self.write_pages(endpoints="<html><body><h2>Events</h2><p>gone</p></body></html>")
        self.assert_fails_unchanged()


if __name__ == "__main__":
    unittest.main()
