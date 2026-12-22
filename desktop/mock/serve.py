"""Serve desktop/ui with the mock backend, for scripts/ui-mock.sh.

Files come straight from desktop/ui, so edits show without copying; index.html gets
mock.js added before js/theme.js as it is served. Every response carries X-Mtime (the file's
modification time in ns), which mock.js polls to reload the page when a file changes.
Standard library only. Listens on 127.0.0.1.
"""

import functools
import http.server
import os
import sys

UI, MOCK, PORT = sys.argv[1], sys.argv[2], int(sys.argv[3])
THEME_TAG = '<script src="js/theme.js"></script>'


class Handler(http.server.SimpleHTTPRequestHandler):
    def do_GET(self):
        self.serve(body=True)

    def do_HEAD(self):
        self.serve(body=False)

    def source(self):
        """The file a request maps to: index.html and mock.js are special."""
        path = self.path.split("?", 1)[0]
        if path in ("/", "/index.html"):
            return os.path.join(UI, "index.html")
        if path == "/mock.js":
            return MOCK
        return self.translate_path(path)

    def serve(self, body):
        src = self.source()
        self.mtime = os.stat(src).st_mtime_ns if os.path.isfile(src) else None
        if src == MOCK:
            data, kind = open(src, "rb").read(), "text/javascript"
        elif src.endswith(os.sep + "index.html") and os.path.dirname(src) == UI:
            html = open(src, encoding="utf-8").read()
            if THEME_TAG not in html:
                self.send_error(500, f"can't add mock.js: {THEME_TAG} is not in index.html")
                return
            data = html.replace(THEME_TAG, f'<script src="mock.js"></script>\n    {THEME_TAG}', 1).encode()
            kind = "text/html; charset=utf-8"
        else:
            return super().do_GET() if body else super().do_HEAD()
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        if body:
            self.wfile.write(data)

    def end_headers(self):
        self.send_header("Cache-Control", "no-store")  # a reload always gets the new file
        if getattr(self, "mtime", None) is not None:
            self.send_header("X-Mtime", str(self.mtime))
        super().end_headers()

    def log_message(self, *args):
        pass  # one line per poll would flood the terminal


http.server.ThreadingHTTPServer(
    ("127.0.0.1", PORT), functools.partial(Handler, directory=UI)
).serve_forever()
