"""The Mac mini's way out goes over the Thunderbolt cable and another computer, which sent
13 KB/s where its own Wi-Fi sends 11 MB/s. A proxy for one step's uploads (HTTPS_PROXY), out by the
interface named: `wifi_proxy.py en1 8899`. For this computer's own programs only."""
import asyncio
import socket
import sys

BY = socket.if_nametoindex(sys.argv[1])
IP_BOUND_IF = 25  # <netinet/in.h>


async def pipe(r, w):
    try:
        while data := await r.read(1 << 16):
            w.write(data)
            await w.drain()
    except OSError:
        pass
    finally:
        w.close()


async def one(r, w):
    try:
        ask = (await r.readuntil(b"\r\n\r\n")).split()
        host, port = ask[1].decode().rsplit(":", 1)
        if ask[0] != b"CONNECT" or port != "443":
            raise OSError("only https")
        loop = asyncio.get_running_loop()
        to = (await loop.getaddrinfo(host, 443, family=socket.AF_INET, type=socket.SOCK_STREAM))[0][4]
        s = socket.socket()
        s.setsockopt(socket.IPPROTO_IP, IP_BOUND_IF, BY)
        s.setblocking(False)
        await asyncio.wait_for(loop.sock_connect(s, to), 15)
        r2, w2 = await asyncio.open_connection(sock=s)
    except (OSError, ValueError, IndexError, asyncio.TimeoutError, asyncio.IncompleteReadError):
        w.write(b"HTTP/1.1 502 Bad Gateway\r\n\r\n")
        w.close()
        return
    w.write(b"HTTP/1.1 200 OK\r\n\r\n")
    await asyncio.gather(pipe(r, w2), pipe(r2, w))


async def main():
    async with await asyncio.start_server(one, "127.0.0.1", int(sys.argv[2])) as s:
        await s.serve_forever()


asyncio.run(main())
