"""Tiny SOCKS5, SOCKS4a and HTTP CONNECT proxies for integration tests only."""

import asyncio
import base64
import struct
from urllib.parse import urlsplit

USER, PASSWORD = b"proxyuser", b"proxypass"


async def pipe(reader, writer):
    try:
        while data := await reader.read(65536):
            writer.write(data)
            await writer.drain()
    except OSError:
        pass
    finally:
        writer.close()


async def relay(reader, writer, host, port, ok, failed):
    try:
        up_reader, up_writer = await asyncio.wait_for(
            asyncio.open_connection(host, port), 10
        )
    except (OSError, asyncio.TimeoutError):
        writer.write(failed)
        await writer.drain()
        return
    print("relay", host, port, flush=True)
    writer.write(ok)
    await writer.drain()
    await asyncio.gather(pipe(reader, up_writer), pipe(up_reader, writer))


async def read_cstring(reader):
    return (await reader.readuntil(b"\0"))[:-1]


async def socks5(reader, writer):
    _, count = await reader.readexactly(2)
    if 2 not in await reader.readexactly(count):
        writer.write(b"\x05\xff")
        return
    writer.write(b"\x05\x02")
    await reader.readexactly(1)
    user = await reader.readexactly((await reader.readexactly(1))[0])
    password = await reader.readexactly((await reader.readexactly(1))[0])
    if (user, password) != (USER, PASSWORD):
        writer.write(b"\x01\x01")
        return
    writer.write(b"\x01\x00")
    _, _, _, kind = await reader.readexactly(4)
    if kind == 1:
        host = ".".join(map(str, await reader.readexactly(4)))
    elif kind == 3:
        host = (await reader.readexactly((await reader.readexactly(1))[0])).decode()
    else:
        writer.write(b"\x05\x08\x00\x01" + bytes(6))
        return
    (port,) = struct.unpack("!H", await reader.readexactly(2))
    tail = b"\x00\x01" + bytes(6)
    await relay(reader, writer, host, port, b"\x05\x00" + tail, b"\x05\x05" + tail)


async def socks4a(reader, writer):
    _, _, port = struct.unpack("!BBH", await reader.readexactly(4))
    address = await reader.readexactly(4)
    await read_cstring(reader)
    if address[:3] == bytes(3) and address[3]:
        host = (await read_cstring(reader)).decode()
    else:
        host = ".".join(map(str, address))
    await relay(reader, writer, host, port, b"\0\x5a" + bytes(6), b"\0\x5b" + bytes(6))


async def http_forward(reader, writer, head, method, url):
    """Plain http:// requests arrive with a full URL instead of CONNECT."""
    path = (url.path or "/") + (f"?{url.query}" if url.query else "")
    kept = [
        line
        for line in head.split("\r\n")[1:]
        if line and not line.lower().startswith(("proxy-", "connection:"))
    ]
    request = "\r\n".join([f"{method} {path} HTTP/1.1", *kept, "Connection: close", "", ""])
    up_reader, up_writer = await asyncio.open_connection(url.hostname, url.port or 80)
    up_writer.write(request.encode())
    await asyncio.gather(pipe(reader, up_writer), pipe(up_reader, writer))


async def http(reader, writer):
    head = (await reader.readuntil(b"\r\n\r\n")).decode()
    expected = "basic " + base64.b64encode(USER + b":" + PASSWORD).decode()
    auth = [
        line.split(":", 1)[1].strip()
        for line in head.split("\r\n")
        if line.lower().startswith("proxy-authorization:")
    ]
    if not auth or auth[0].replace("Basic", "basic", 1) != expected:
        writer.write(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n")
        return
    method, target, _ = head.split("\r\n")[0].split(" ")
    if method != "CONNECT":
        await http_forward(reader, writer, head, method, urlsplit(target))
        return
    host, port = target.rsplit(":", 1)
    await relay(
        reader, writer, host.strip("[]"), int(port),
        b"HTTP/1.1 200 OK\r\n\r\n", b"HTTP/1.1 502 Bad Gateway\r\n\r\n",
    )


def guarded(handler):
    async def run(reader, writer):
        try:
            await handler(reader, writer)
            await writer.drain()
        except (asyncio.IncompleteReadError, OSError):
            pass
        finally:
            writer.close()

    return run


async def main():
    servers = [
        await asyncio.start_server(guarded(handler), "0.0.0.0", port)
        for handler, port in ((socks5, 1080), (socks4a, 1081), (http, 1082))
    ]
    await asyncio.gather(*(server.serve_forever() for server in servers))


asyncio.run(main())
