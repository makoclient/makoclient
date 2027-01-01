"""Stands in for the lyrics service and writes down everything it is sent."""
import json
import sys
import time
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib.parse import parse_qs, urlparse

ANSWERS = json.load(open(sys.argv[1], encoding="utf-8"))
START = time.monotonic()


class Service(BaseHTTPRequestHandler):
    def do_GET(self):
        body = self.rfile.read(int(self.headers.get("content-length") or 0))
        print(f"{time.monotonic() - START:8.2f} {self.requestline}")
        for key, value in self.headers.items():
            print(f"         {key}: {value}")
        print(f"         body: {len(body)} bytes", flush=True)
        query = parse_qs(urlparse(self.path).query)
        wanted = " | ".join(query.get(part, [""])[0] for part in ("track_name", "artist_name"))
        data = json.dumps(ANSWERS.get(wanted, [])).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *_):
        pass


HTTPServer(("127.0.0.1", 8099), Service).serve_forever()
