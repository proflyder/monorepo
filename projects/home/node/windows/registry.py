import http.server
import pathlib
import sys

PASS = "one-pull"


class Registry(http.server.BaseHTTPRequestHandler):
    def do_GET(self) -> None:
        self.send_response(200)
        self.end_headers()
        if self.path.startswith("/token?"):
            self.wfile.write(f'{{"token":"{PASS}"}}'.encode())
        elif self.headers["Authorization"] == f"Bearer {PASS}":
            self.wfile.write(pathlib.Path(sys.argv[1]).read_bytes())

    def log_message(self, *_: object) -> None:
        pass


server = http.server.HTTPServer(("127.0.0.1", 0), Registry)
print(server.server_port, flush=True)
server.serve_forever()
