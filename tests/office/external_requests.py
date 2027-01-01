"""Observe external resource requests independently of the HTTP upload server."""
from contextlib import contextmanager
from hashlib import sha256
from http.client import HTTPConnection
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
from socket import create_connection
from tempfile import TemporaryDirectory
from threading import Thread
from urllib.parse import urlsplit
from xml.etree import ElementTree as ET
from zipfile import ZipFile

FIXTURES = Path(__file__).resolve().parents[2] / "crates/export/tests/fixtures"
CASES = {
    "docx": ("writer-pictures.docx", "word/document.xml", "imgInline", "External image was not fetched"),
    "xlsx": ("drawing-areas.xlsx", "xl/drawings/drawing1.xml", "corner", "External or missing worksheet image"),
    "pptx": ("external-rich.pptx", "ppt/slides/slide1.xml", "outside", "External media is not fetched"),
}


REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
PACKAGE_REL = "http://schemas.openxmlformats.org/package/2006/relationships"
PATHS = [*(f"/{ext}.png" for ext in CASES), "/template.dotx", "/query.html"]


def manifest(root):
    # Preserve the original default OPC namespace without changing the
    # process-wide ElementTree prefix registry.
    namespace = root.tag[1:].split("}")[0]
    for element in root.iter():
        element.tag = element.tag.removeprefix("{" + namespace + "}")
    root.set("xmlns", namespace)
    return ET.tostring(root, encoding="utf-8", xml_declaration=True)


def add_part(parts, parent, target, kind, content, body):
    folder, name = parent.rsplit("/", 1)
    path = folder + "/" + target
    rels = f"{folder}/_rels/{name}.rels"
    links = ET.fromstring(parts[rels])
    types = ET.fromstring(parts["[Content_Types].xml"])
    assert path not in parts and all(r.get("Id") != "rSource" for r in links)
    ET.SubElement(links, f"{{{PACKAGE_REL}}}Relationship", Id="rSource", Type=f"{REL}/{kind}", Target=target)
    ET.SubElement(types, "{http://schemas.openxmlformats.org/package/2006/content-types}Override",
                  PartName="/" + path, ContentType="application/vnd.openxmlformats-officedocument." + content + "+xml")
    parts[rels] = manifest(links)
    parts["[Content_Types].xml"] = manifest(types)
    parts[path] = body.encode()


def linked_parts(ext, base):
    url = f"{base}/{ext}.png"
    source, main, rid, _ = CASES[ext]
    with ZipFile(FIXTURES/source) as package:
        parts = {name: package.read(name) for name in package.namelist()}
    parent, name = main.rsplit("/", 1)
    rels = parent + "/_rels/" + name + ".rels"
    root = ET.fromstring(parts[rels])
    rel, = root.findall(f"{{*}}Relationship[@Id='{rid}']")
    assert rel.get("Type").endswith("/image")
    rel.set("TargetMode", "External")
    rel.set("Target", url)
    parts[rels] = manifest(root)
    linked = f'r:link="{rid}"'.encode()
    parts[main] = parts[main].replace(f'r:embed="{rid}"'.encode(), linked)
    assert parts[main].count(linked) == 1
    if ext == "docx":
        add_part(parts, main, "settings.xml", "settings", "wordprocessingml.settings",
                 f'<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="{REL}">'
                 '<w:attachedTemplate r:id="rTemplate"/></w:settings>')
        parts["word/_rels/settings.xml.rels"] = (
            f'<Relationships xmlns="{PACKAGE_REL}"><Relationship Id="rTemplate" Type="{REL}/attachedTemplate" '
            f'TargetMode="External" Target="{base}/template.dotx"/></Relationships>').encode()
    if ext == "xlsx":
        add_part(parts, "xl/workbook.xml", "connections.xml", "connections", "spreadsheetml.connections",
                 '<connections xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">'
                 '<connection id="1" name="Local reader" type="4" refreshedVersion="6" refreshOnLoad="1">'
                 f'<webPr url="{base}/query.html"/></connection></connections>')
    return parts


class Observer(ThreadingHTTPServer):
    def get_request(self):
        conn, addr = super().get_request()
        self.connections += 1
        conn.settimeout(3)
        return conn, addr


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        self.server.paths.append(self.path)
        self.send_response(204)
        self.end_headers()

    def log_message(self, *_):
        pass


def probe(address, path):
    client = HTTPConnection(*address, timeout=5)
    try:
        client.request("GET", path)
        assert client.getresponse().status == 204
    finally:
        client.close()


@contextmanager
def observe(folder, *, controls=None):
    report = folder/"external-requests.json"
    report.write_text('{"result":"incomplete"}', encoding="utf8")
    (folder/"external-reader.json").unlink(missing_ok=True)
    with Observer(("127.0.0.1", 0), Handler) as server:
        server.connections = 0
        server.paths = []
        base = f"http://127.0.0.1:{server.server_port}"
        for ext in CASES:
            with ZipFile(folder/f"linked.{ext}", "w") as z:
                for key, data in linked_parts(ext, base).items():
                    z.writestr(key, data)
        thread = Thread(target=server.serve_forever, args=(0.05,), daemon=True)
        thread.start()
        try:
            probe(server.server_address, "/before")
            yield server.server_address
            probe(server.server_address, "/after")
        finally:
            server.shutdown()
            thread.join()
    result = dict(port=server.server_port, connections=server.connections, paths=server.paths, controls=controls,
                  uploads_sha256=sha256((folder/"uploads.json").read_bytes()).hexdigest())
    markers = ["/before", "/reader", "/after"] if controls else ["/before", "/after"]
    passed = server.connections == len(markers) and server.paths == markers
    if passed and controls:
        result["reader_sha256"] = sha256((folder/"external-reader.json").read_bytes()).hexdigest()
        result["lifecycle_sha256"] = sha256((folder.parent/"uno-external.jsonl").read_bytes()).hexdigest()
    result["result"] = "passed" if passed else "failed"
    report.write_text(json.dumps(result, indent=2), encoding="utf8")
    if not passed:
        raise ValueError(f"Unexpected external resource traffic: {result}")


def check_observer():
    # Connect to the actual URLs from the generated relationships. A request
    # must fail acceptance even if the resource is omitted from the model.
    with TemporaryDirectory() as temp:
        folder = Path(temp)
        (folder/"uploads.json").write_bytes(b"{}")
        try:
            with observe(folder):
                urls = []
                for ext, (_, main, rid, _) in CASES.items():
                    parent, name = main.rsplit("/", 1)
                    with ZipFile(folder/f"linked.{ext}") as z:
                        root = ET.fromstring(z.read(f"{parent}/_rels/{name}.rels"))
                        rel, = root.findall(f"{{*}}Relationship[@Id='{rid}']")
                        urls.append(rel.get("Target"))
                        if ext == "docx":
                            template, = ET.fromstring(z.read("word/_rels/settings.xml.rels"))
                            template_url = template.get("Target")
                        if ext == "xlsx":
                            query, = ET.fromstring(z.read("xl/connections.xml")).findall(".//{*}webPr")
                            query_url = query.get("url")
                for target in [*urls, template_url, query_url]:
                    url = urlsplit(target)
                    assert url.hostname == "127.0.0.1" and url.scheme == "http"
                    probe((url.hostname, url.port), url.path)
        except ValueError:
            result = json.loads((folder/"external-requests.json").read_bytes())
            assert result["result"] == "failed" and result["connections"] == 2 + len(PATHS)
            assert result["paths"] == ["/before", *PATHS, "/after"]
            paths = result["paths"][1:-1]
        else:
            raise AssertionError("Undetected external resource requests")
        try:
            with observe(folder) as address:
                with create_connection(address, timeout=5):
                    pass
        except ValueError:
            result = json.loads((folder/"external-requests.json").read_bytes())
            assert result["result"] == "failed" and result["connections"] == 3
            assert result["paths"] == ["/before", "/after"]
            return dict(resources=paths, tcp_only=result["connections"] - len(result["paths"]))
        else:
            raise AssertionError("Undetected TCP connection")


def check_readback(ext, row, result):
    content = {"docx": ["LeftTextRightText", "AnchorTop"], "xlsx": ["Data", 7], "pptx": ["Rich title"]}
    assert result == dict(sha256=row["sha256"], read_only=True, content=content[ext])
    image = CASES[ext][3]
    required = {
        "docx": [(image, "word/document.xml"), ("Attached template was not loaded", "word/settings.xml")],
        "xlsx": [(image, "xl/workbook.xml"), ("Workbook data connections were not opened", "xl/workbook.xml")],
        "pptx": [(image, "ppt/presentation.xml")],
    }
    required_notices = []
    for message, part in required[ext]:
        matches = [d for d in row["diagnostics"] if message in d["message"]]
        assert len(matches) == 1, (ext, message)
        notice = matches[0]
        required_notices.append((message, notice))
        assert notice["part"] == part
        assert notice["category"] == ("omission" if ext == "docx" else "approximation")
        if part == "word/settings.xml":
            assert notice["location"] == "/settings/attachedTemplate"
    return required_notices


def verify(folder, uploads):
    report = json.loads((folder/"external-requests.json").read_bytes())
    assert report["result"] == "passed" and report["connections"] == 3
    raw = (folder/"external-reader.json").read_bytes()
    assert report["reader_sha256"] == sha256(raw).hexdigest()
    assert report["lifecycle_sha256"] == sha256((folder.parent/"uno-external.jsonl").read_bytes()).hexdigest()
    reader = json.loads(raw)
    assert reader["version"] == json.loads((folder/"sources.json").read_bytes())["version"]
    assert reader["files"].keys() == CASES.keys()
    assert report["controls"] == dict(resources=PATHS, tcp_only=1)
    assert report["paths"] == ["/before", "/reader", "/after"]
    assert report["uploads_sha256"] == sha256((folder/"uploads.json").read_bytes()).hexdigest()
    assert uploads["linked"].keys() == CASES.keys()
    rejected = []
    for ext, row in uploads["linked"].items():
        path = folder/f"linked.{ext}"
        assert sha256(path.read_bytes()).hexdigest() == row["sha256"]
        result = reader["files"][ext]
        required = check_readback(ext, row, result)
        controls = [("content", row, dict(result, content=[]))]
        for message, notice in required:
            filtered = [d for d in row["diagnostics"] if d is not notice]
            controls.append((message, dict(row, diagnostics=filtered), result))
        for field, altered, observed in controls:
            try:
                check_readback(ext, altered, observed)
            except AssertionError:
                rejected.append(f"{ext}/{field}")
            else:
                raise AssertionError(f"Accepted invalid {ext} {field}")
        expected = linked_parts(ext, f"http://127.0.0.1:{report['port']}")
        with ZipFile(path) as package:
            assert len(package.namelist()) == len(expected)
            assert all(package.read(name) == data for name, data in expected.items())
    return dict(report, rejected=rejected)
