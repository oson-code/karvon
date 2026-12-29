#!/usr/bin/env python3
"""Minimal HTTP CONNECT proxy for tests: one user, and a log line per tunnel.

Usage: connect-proxy.py <port> <username> <password> [<certificate> <key>]
"""
import asyncio
import base64
import ssl
import sys

PORT, USER, PASSWORD = int(sys.argv[1]), sys.argv[2], sys.argv[3]
TOKEN = base64.b64encode(f"{USER}:{PASSWORD}".encode()).decode()


def tls_context():
    if len(sys.argv) < 6:
        return None
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(sys.argv[4], sys.argv[5])
    return context


async def copy(reader, writer):
    try:
        while data := await reader.read(65536):
            writer.write(data)
            await writer.drain()
    except ConnectionError:
        pass
    finally:
        writer.close()


async def handle(reader, writer):
    head = (await reader.readuntil(b"\r\n\r\n")).decode()
    method, target, _ = head.split("\r\n", 1)[0].split(" ")
    if f"Proxy-Authorization: Basic {TOKEN}\r\n" not in head:
        writer.write(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n")
        await writer.drain()
        writer.close()
        return
    host, port = target.rsplit(":", 1)
    print(f"{method} {target}", flush=True)
    upstream_reader, upstream_writer = await asyncio.open_connection(host.strip("[]"), int(port))
    writer.write(b"HTTP/1.1 200 Connection established\r\n\r\n")
    await asyncio.gather(copy(reader, upstream_writer), copy(upstream_reader, writer))


async def main():
    server = await asyncio.start_server(handle, "127.0.0.1", PORT, ssl=tls_context())
    async with server:
        await server.serve_forever()


asyncio.run(main())
