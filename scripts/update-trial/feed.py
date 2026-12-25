"""feed.py DIR LOG [PORT]: serves DIR as the releases, and notes what is asked for and what a page says (/say?…)."""
import http.server, os, sys, urllib.parse
log = open(sys.argv[2], "a", buffering=1)
os.chdir(sys.argv[1])
class H(http.server.SimpleHTTPRequestHandler):
    def do_GET(s):
        if s.path.startswith("/say"):
            log.write("SAY " + urllib.parse.unquote(s.path[5:]) + "\n")
            s.send_response(200); s.send_header("Access-Control-Allow-Origin", "*"); s.end_headers()
        else:
            super().do_GET()
    def log_message(s, f, *a): log.write("GET " + f % a + "\n")
http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[3]) if len(sys.argv) > 3 else 18765), H).serve_forever()
