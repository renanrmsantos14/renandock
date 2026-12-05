"""Mostra o que o banco de notificações do Windows (wpndatabase.db) guarda: tabelas, colunas e, por notificação, os campos e o XML.

Uso: python wpn_dump.py <rótulo>
Só leitura. Tenta abrir o banco no lugar (modo somente leitura); se o Windows não deixar, lê uma cópia dos três arquivos.
"""
import os
import shutil
import sqlite3
import sys
import tempfile

label = sys.argv[1] if len(sys.argv) > 1 else ""
folder = os.path.join(os.environ["LOCALAPPDATA"], "Microsoft", "Windows", "Notifications")
db = os.path.join(folder, "wpndatabase.db")
print(f"===== {label} =====")
for name in sorted(os.listdir(folder)):
    path = os.path.join(folder, name)
    if os.path.isfile(path):
        print(f"file {name} {os.path.getsize(path)} bytes")


def open_db():
    try:
        con = sqlite3.connect("file:" + db.replace("\\", "/") + "?mode=ro", uri=True, timeout=5)
        con.execute("select count(*) from sqlite_master").fetchone()
        print("aberto: no lugar, somente leitura")
        return con
    except Exception as e:  # noqa: BLE001
        print(f"no lugar falhou: {e!r}")
    tmp = tempfile.mkdtemp()
    for suffix in ("", "-wal", "-shm"):
        try:
            shutil.copy2(db + suffix, os.path.join(tmp, "wpndatabase.db" + suffix))
        except Exception as e:  # noqa: BLE001
            print(f"copiar {suffix or '.db'} falhou: {e!r}")
    con = sqlite3.connect(os.path.join(tmp, "wpndatabase.db"), timeout=5)
    print("aberto: cópia")
    return con


con = open_db()
con.row_factory = sqlite3.Row
if label == "esquema":
    for row in con.execute("select type, name, sql from sqlite_master order by type, name"):
        print(f"-- {row['type']} {row['name']}\n{row['sql']}")
    for table in ("NotificationHandler", "HandlerSettings", "HandlerAssets", "Metadata"):
        try:
            rows = con.execute(f"select * from {table}").fetchall()
        except Exception as e:  # noqa: BLE001
            print(f"{table}: {e!r}")
            continue
        print(f"-- {table}: {len(rows)} linhas")
        for r in rows[:60]:
            print({k: (r[k] if not isinstance(r[k], bytes) else f"<{len(r[k])} bytes>") for k in r.keys()})

rows = con.execute("select * from Notification order by Id").fetchall()
print(f"-- Notification: {len(rows)} linhas")
for r in rows:
    fields = {}
    for k in r.keys():
        v = r[k]
        if k == "Payload":
            continue
        fields[k] = f"<{len(v)} bytes> {v[:48].hex()}" if isinstance(v, bytes) else v
    print(fields)
    payload = r["Payload"] if "Payload" in r.keys() else None
    if isinstance(payload, bytes):
        payload = payload.decode("utf-8", "replace")
    print(f"payload: {payload}")
