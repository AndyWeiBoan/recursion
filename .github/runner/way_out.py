"""111's container sends 0.3 MB/s through podman's own network where the computer sends 2 to 12. A
proxy for one step's uploads (HTTPS_PROXY), by a socket file the two share: nothing listens on the
network, and only https to addresses of the internet is let through.
  way_out.py host /run/way/out.sock      # on the computer (rq-way-out.service)
  way_out.py in /run/way/out.sock 8899   # in the container, for that step"""
import asyncio
import ipaddress
import os
import socket
import sys


async def pipe(r, w):
    try:
        while data := await r.read(1 << 16):
            w.write(data)
            await w.drain()
    except OSError:
        pass
    finally:
        w.close()


async def out(r, w):
    try:
        ask = (await r.readuntil(b"\r\n\r\n")).split()
        host, port = ask[1].decode().rsplit(":", 1)
        if ask[0] != b"CONNECT" or port != "443":
            raise OSError("only https")
        loop = asyncio.get_running_loop()
        ip = (await loop.getaddrinfo(host, 443, family=socket.AF_INET, type=socket.SOCK_STREAM))[0][4][0]
        if not ipaddress.ip_address(ip).is_global:
            raise OSError("only the internet")
        r2, w2 = await asyncio.wait_for(asyncio.open_connection(ip, 443), 15)
    except (OSError, ValueError, IndexError, asyncio.TimeoutError, asyncio.IncompleteReadError):
        w.write(b"HTTP/1.1 502 Bad Gateway\r\n\r\n")
        w.close()
        return
    w.write(b"HTTP/1.1 200 OK\r\n\r\n")
    await asyncio.gather(pipe(r, w2), pipe(r2, w))


async def to_host(r, w):
    try:
        r2, w2 = await asyncio.open_unix_connection(sys.argv[2])
    except OSError:
        w.close()
        return
    await asyncio.gather(pipe(r, w2), pipe(r2, w))


async def main():
    if sys.argv[1] == "host":
        if os.path.exists(sys.argv[2]):
            os.unlink(sys.argv[2])
        s = await asyncio.start_unix_server(out, sys.argv[2])
        os.chmod(sys.argv[2], 0o666)
    else:
        s = await asyncio.start_server(to_host, "127.0.0.1", int(sys.argv[3]))
    async with s:
        await s.serve_forever()


asyncio.run(main())
