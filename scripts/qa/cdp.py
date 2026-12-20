#!/usr/bin/env python3
"""cdp.py <id-da-aba> [js] — roda JavaScript numa aba do Chromium de teste (lbrowser.sh, porta 9333) e imprime o resultado.
Sem js: imprime document.title + URL + texto visível da página (document.body.innerText), até 4000 caracteres.
Só biblioteca padrão (websocket mínimo). Só fala com 127.0.0.1:9333 (o Chromium de teste, nunca o do usuário)."""
import base64, json, os, socket, struct, sys

PORT = 9333


def ws_connect(path):
    s = socket.create_connection(("127.0.0.1", PORT), timeout=15)
    key = base64.b64encode(os.urandom(16)).decode()
    s.sendall((f"GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{PORT}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
               f"Sec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n").encode())
    head = b""
    while b"\r\n\r\n" not in head:
        chunk = s.recv(4096)
        if not chunk:
            sys.exit("CDP: conexão fechada no handshake")
        head += chunk
    if b" 101 " not in head.split(b"\r\n", 1)[0]:
        sys.exit("CDP: handshake recusado: " + head.split(b"\r\n", 1)[0].decode(errors="replace"))
    return s, head.split(b"\r\n\r\n", 1)[1]


def ws_send(s, text):
    data = text.encode()
    mask = os.urandom(4)
    n = len(data)
    hdr = bytes([0x81]) + (bytes([0x80 | n]) if n < 126 else bytes([0x80 | 126]) + struct.pack(">H", n) if n < 65536
                           else bytes([0x80 | 127]) + struct.pack(">Q", n))
    s.sendall(hdr + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(data)))


def ws_recv(s, buf):
    def need(k):
        nonlocal buf
        while len(buf) < k:
            chunk = s.recv(65536)
            if not chunk:
                sys.exit("CDP: conexão fechada")
            buf += chunk
    need(2)
    n = buf[1] & 0x7F
    off = 2
    if n == 126:
        need(4); n = struct.unpack(">H", buf[2:4])[0]; off = 4
    elif n == 127:
        need(10); n = struct.unpack(">Q", buf[2:10])[0]; off = 10
    need(off + n)
    payload, buf = buf[off:off + n], buf[off + n:]
    return payload.decode(errors="replace"), buf


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    tab = sys.argv[1]
    js = sys.argv[2] if len(sys.argv) > 2 else (
        "JSON.stringify({title: document.title, url: location.href, "
        "text: (document.body ? document.body.innerText : '').slice(0, 4000)})")
    s, buf = ws_connect(f"/devtools/page/{tab}")
    ws_send(s, json.dumps({"id": 1, "method": "Runtime.evaluate",
                           "params": {"expression": js, "returnByValue": True, "awaitPromise": True}}))
    while True:
        msg, buf = ws_recv(s, buf)
        obj = json.loads(msg)
        if obj.get("id") == 1:
            res = obj.get("result", {}).get("result", {})
            val = res.get("value", res.get("description", ""))
            if isinstance(val, str):
                try:
                    v = json.loads(val)
                    if isinstance(v, dict) and "text" in v:
                        print(f"TÍTULO: {v['title']}\nURL: {v['url']}\n---\n{v['text']}")
                        return
                except ValueError:
                    pass
                print(val)
            else:
                print(json.dumps(val, ensure_ascii=False))
            return


if __name__ == "__main__":
    main()
